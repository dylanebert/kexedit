//! Direct, single-axis angular edits on validated driven v5 rate documents.
//! Distance selects integer ticks from native replay; it is not a saved parameter.
//! `driven_yaw`, `level`, and `tapered_arc` fit a single time-cubic rate to a
//! total angle. `angular_over_distance` instead fits tick angle increments to a
//! caller's distance function, including with varying driven speed.
//!
//! Both the original and proposal must solve completely. Replay must achieve
//! each authored segment's angle within 1e-10 rad plus 1e-12 relative error. The edited window
//! must be forward or stationary and have no rotation on the other axes.
//! Selected-lane transitions may be replaced only whole. If another transition
//! follows on that lane, the edit must restore its original incoming value;
//! otherwise the new value holds to ride end. Holding rad/s is only holding
//! curvature at constant forward speed, and holding g is not a curvature law.
//! For a caller's preview/apply flow, retain the original separately, inspect the
//! crossing and authored transitions, and save only the accepted proposal.

use std::ops::Range;

use kexedit_trajectory_kernel::{
    policy::Refusal,
    publication::{Publication, Row, Verdict},
};

use crate::{
    Energy, Lane, LaneDocument, Shape, StateError, Transition, ride::SAVED_RIDE_RATE,
    solve_shaped_ride, structural::validate_proposal,
};

#[derive(Debug)]
pub enum Error {
    InvalidScope,
    InvalidDistance,
    InvalidProfile,
    UnsupportedMotion,
    NoCrossing,
    CoupledRotation,
    NotUpright,
    StraddlingTransition,
    WouldChangeFollowingTransition,
    NonFiniteControl,
    AngleMismatch {
        end_tick: usize,
        requested_radians: f64,
        actual_radians: f64,
    },
    InvalidDocument(StateError),
    Solve(String),
    Stalled(Refusal),
    Unsatisfiable(Refusal),
}

#[derive(Clone, Copy, Debug)]
pub struct Crossing {
    pub end_tick: usize,
    pub requested_meters: f64,
    pub before_meters: f64,
    pub end_meters: f64,
}

impl Crossing {
    pub fn overshoot_meters(self) -> f64 {
        self.end_meters - self.requested_meters
    }
}

/// Find the first retained row reaching `meters` from `scope.start`, allowing
/// the arrival at `scope.end`. Travel is signed distance relative to the
/// start row, using packed native distances (f32).
/// The bracket is a whole step, not an interpolated pose or an exact endpoint.
/// Callers inspecting a refused replay must bound the scope to its retained rows.
pub fn crossing(replay: &Publication, scope: Range<usize>, meters: f64) -> Result<Crossing, Error> {
    if scope.start >= scope.end || scope.end >= replay.rows.len() {
        return Err(Error::InvalidScope);
    }
    if !meters.is_finite() || meters <= 0.0 {
        return Err(Error::InvalidDistance);
    }
    let origin = f64::from(replay.rows[scope.start].distance);
    let mut before_meters = 0.0;
    for end_tick in scope.start + 1..=scope.end {
        let end_meters = f64::from(replay.rows[end_tick].distance) - origin;
        if end_meters >= meters {
            return Ok(Crossing {
                end_tick,
                requested_meters: meters,
                before_meters,
                end_meters,
            });
        }
        before_meters = end_meters;
    }
    Err(Error::NoCrossing)
}

pub struct Edit {
    pub document: LaneDocument,
    pub transitions: Vec<Transition>,
    pub crossing: Crossing,
}

/// Ramp yaw from its incoming rate to the rate that gives `radians` over the
/// crossing window. The profile ordinates are in `[0, 1]` between incoming and
/// final rates, sampled in time. Use `[0.0, 1.0]` for smoothstep.
/// The final rate holds until another yaw transition (or ride end).
pub fn driven_yaw(
    original: &LaneDocument,
    scope: Range<usize>,
    meters: f64,
    radians: f64,
    profile: [f64; 2],
) -> Result<Edit, Error> {
    cubic_edit(original, Lane::Yaw, scope, meters, |_, from, ticks| {
        check_profile(profile, false)?;
        let [p, q] = profile;
        controls([from; 4], [0.0, p, q, 1.0], radians, ticks).map(|c| (radians, c))
    })
}

/// Cancel the native entry pitch, ending with zero pitch rate. Requires an
/// upright, unbanked, nonvertical entry. Profile semantics are those of `tapered_arc`.
pub fn level(
    original: &LaneDocument,
    scope: Range<usize>,
    meters: f64,
    profile: [f64; 2],
) -> Result<Edit, Error> {
    cubic_edit(
        original,
        Lane::Pitch,
        scope,
        meters,
        |rotation, from, ticks| {
            let [x, y, z, w] = rotation.map(f64::from);
            let right_y = 2.0 * (x * y + z * w);
            let up_y = w * w + y * y - x * x - z * z;
            let forward_x = -2.0 * (x * z + y * w);
            let forward_z = x * x + y * y - z * z - w * w;
            let horizontal = forward_x.hypot(forward_z);
            if horizontal <= 1e-6 || up_y <= 0.0 || right_y.abs() > 1e-6 * horizontal {
                return Err(Error::NotUpright);
            }
            let pitch = (2.0 * (x * w - y * z)).atan2(horizontal);
            taper(from, -pitch, ticks, profile).map(|c| (-pitch, c))
        },
    )
}

/// Author a single-axis arc ending at zero rate. The two profile ordinates
/// scale a cubic correction to a smoothstep from the incoming rate to zero.
/// With zero incoming rate, `[1.0, 1.0]` gives a symmetric rise and taper;
/// unequal ordinates bias the turn toward one end. Ordinates are in `[0, 1]`,
/// and at least one must be positive. The taper is sampled in time.
/// Angles are signed radians about local +X (pitch) or +Y (yaw).
pub fn tapered_arc(
    original: &LaneDocument,
    lane: Lane,
    scope: Range<usize>,
    meters: f64,
    radians: f64,
    profile: [f64; 2],
) -> Result<Edit, Error> {
    cubic_edit(original, lane, scope, meters, |_, from, ticks| {
        taper(from, radians, ticks, profile).map(|c| (radians, c))
    })
}

/// Set a pure pitch or yaw angle by sampling caller-supplied accumulated
/// radians against native distance from the start. Each tick integrates the
/// difference between the two boundary samples, including the whole crossing
/// step: the callback may receive distances beyond `meters`. An additive
/// constant in `angle_at` does not affect the edit.
///
/// Writes one editable cubic per tick, not a saved distance lane. Between-tick
/// shape is not prescribed by the callback. `exit_rate` is a time rate in
/// rad/s; it holds on an unowned lane tail, not the profile's curvature.
pub fn angular_over_distance(
    original: &LaneDocument,
    lane: Lane,
    scope: Range<usize>,
    meters: f64,
    angle_at: impl Fn(f64) -> f64,
    exit_rate: f64,
) -> Result<Edit, Error> {
    edit(original, lane, scope, meters, |rows, mut from| {
        let origin = f64::from(rows[0].distance);
        let mut angle = angle_at(0.0);
        let mut segments = Vec::with_capacity(rows.len() - 1);
        for (i, row) in rows.iter().enumerate().skip(1) {
            let next = angle_at(f64::from(row.distance) - origin);
            let radians = next - angle;
            let to = if i + 1 == rows.len() {
                exit_rate
            } else {
                radians * SAVED_RIDE_RATE
            };
            let [_, p, q, to] = controls([from, 0.0, 0.0, to], [0.0, 1.0, 1.0, 0.0], radians, 1)?;
            segments.push(Segment {
                ticks: 1,
                radians,
                to,
                interior: [p, q],
            });
            from = to;
            angle = next;
        }
        Ok(segments)
    })
}

struct Segment {
    ticks: usize,
    radians: f64,
    to: f64,
    interior: [f64; 2],
}

fn cubic_edit(
    original: &LaneDocument,
    lane: Lane,
    scope: Range<usize>,
    meters: f64,
    make: impl FnOnce([f32; 4], f64, usize) -> Result<(f64, [f64; 4]), Error>,
) -> Result<Edit, Error> {
    edit(original, lane, scope, meters, |rows, from| {
        let ticks = rows.len() - 1;
        let (radians, [_, p, q, to]) = make(rows[0].rotation, from, ticks)?;
        Ok(vec![Segment {
            ticks,
            radians,
            to,
            interior: [p, q],
        }])
    })
}

fn check_profile(profile: [f64; 2], taper: bool) -> Result<(), Error> {
    if profile.iter().all(|p| (0.0..=1.0).contains(p)) && (!taper || profile != [0.0; 2]) {
        Ok(())
    } else {
        Err(Error::InvalidProfile)
    }
}

fn taper(from: f64, radians: f64, ticks: usize, profile: [f64; 2]) -> Result<[f64; 4], Error> {
    check_profile(profile, true)?;
    let [p, q] = profile;
    controls([from, from, 0.0, 0.0], [0.0, p, q, 0.0], radians, ticks)
}

// Native v5 samples each cubic at tick midpoints. These are the discrete
// means of the four Bernstein basis functions, not their continuous integrals.
fn controls(
    base: [f64; 4],
    basis: [f64; 4],
    radians: f64,
    ticks: usize,
) -> Result<[f64; 4], Error> {
    let n = ticks as f64;
    let edge = 0.25 - 0.125 / (n * n);
    let middle = 0.5 - edge;
    let mean = |c: [f64; 4]| edge * c[0] + middle * c[1] + middle * c[2] + edge * c[3];
    let scale = (radians / (n / SAVED_RIDE_RATE) - mean(base)) / mean(basis);
    let c = std::array::from_fn(|i| base[i] + scale * basis[i]);
    if c.iter().all(|v| v.is_finite()) {
        Ok(c)
    } else {
        Err(Error::NonFiniteControl)
    }
}

fn replay(document: &LaneDocument) -> Result<Publication, Error> {
    let trajectory = solve_shaped_ride(document)
        .map_err(Error::Solve)?
        .prefix
        .trajectory;
    match trajectory.verdict {
        Verdict::Complete => Ok(trajectory),
        Verdict::Stalled(reason) => Err(Error::Stalled(reason)),
        Verdict::Unsatisfiable(reason) => Err(Error::Unsatisfiable(reason)),
    }
}

// Only driven rates: changing angles does not change the speed prescription.
// Other axes must be still during the replacement so their rotations cannot
// invalidate the scalar angle sum. Neither the seed nor other lanes are edited.
fn edit(
    original: &LaneDocument,
    lane: Lane,
    scope: Range<usize>,
    meters: f64,
    make: impl FnOnce(&[Row], f64) -> Result<Vec<Segment>, Error>,
) -> Result<Edit, Error> {
    let quantities = ["pitchRadPerSecond", "yawRadPerSecond", "rollRadPerSecond"];
    if !matches!(lane, Lane::Pitch | Lane::Yaw)
        || !matches!(original.energy, Energy::Driven { .. })
        || !original
            .initial_lanes
            .iter()
            .zip(quantities)
            .all(|(s, q)| s.as_ref().is_some_and(|s| s.quantity == q))
    {
        return Err(Error::UnsupportedMotion);
    }
    if scope.start >= scope.end || scope.end as f64 > original.length {
        return Err(Error::InvalidScope);
    }
    let reference = replay(original)?;
    let end_tick = crossing(&reference, scope.clone(), meters)?.end_tick;
    if reference.rows[scope.start..=end_tick]
        .iter()
        .any(|row| row.speed < 0.0)
    {
        return Err(Error::UnsupportedMotion);
    }
    let axis = lane as usize;
    if reference.inputs[scope.start..end_tick].iter().any(|input| {
        input
            .omega
            .iter()
            .enumerate()
            .any(|(i, &rate)| i != axis && rate != 0.0)
    }) {
        return Err(Error::CoupledRotation);
    }
    let (start, end) = (scope.start as f64, end_tick as f64);
    let seed = original.initial_lanes[axis].as_ref().unwrap();
    let (mut from, mut old_end, mut following) = (seed.value, seed.value, false);
    for t in original.transitions.iter().filter(|t| t.lane == lane) {
        if t.end <= start {
            from = t.to;
        }
        if t.end <= end {
            old_end = t.to;
        }
        following |= t.start >= end;
        if (t.start < start && start < t.end) || (t.start < end && end < t.end) {
            return Err(Error::StraddlingTransition);
        }
    }
    let segments = make(&reference.rows[scope.start..=end_tick], from)?;
    let to = segments.last().unwrap().to;
    // A different endpoint would change the hold and the next transition's
    // implicit incoming value. Only an unowned lane tail can take a new hold.
    if following && to != old_end {
        return Err(Error::WouldChangeFollowingTransition);
    }
    let mut cursor = start;
    let transitions: Vec<_> = segments
        .iter()
        .map(|s| {
            let start = cursor;
            cursor += s.ticks as f64;
            Transition {
                lane,
                quantity: seed.quantity,
                start,
                end: cursor,
                to: s.to,
                shape: Shape::Bezier(s.interior),
            }
        })
        .collect();
    debug_assert_eq!(cursor, end);
    let mut document = original.clone();
    document
        .transitions
        .retain(|t| t.lane != lane || t.end <= start || t.start >= end);
    document.transitions.extend_from_slice(&transitions);
    let document = validate_proposal(&document).map_err(Error::InvalidDocument)?;
    let replay = replay(&document)?;
    for (t, segment) in transitions.iter().zip(segments) {
        let actual_radians = replay.inputs[t.start as usize..t.end as usize]
            .iter()
            .map(|input| input.omega[axis] / SAVED_RIDE_RATE)
            .sum::<f64>();
        let requested_radians = segment.radians;
        if !actual_radians.is_finite()
            || (actual_radians - requested_radians).abs() > 1e-10 + 1e-12 * requested_radians.abs()
        {
            return Err(Error::AngleMismatch {
                end_tick: t.end as usize,
                requested_radians,
                actual_radians,
            });
        }
    }
    let actual = crossing(&replay, scope, meters)?;
    debug_assert_eq!(
        actual.end_tick, end_tick,
        "driven travel is independent of angular rates"
    );
    Ok(Edit {
        document,
        transitions,
        crossing: actual,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analytic_angle_at_tick_midpoints() {
        // A smoothstep ramp from 0 to 2 rad/s averages 1 rad/s over 50 ticks.
        assert_eq!(
            controls([0.0; 4], [0.0, 0.0, 1.0, 1.0], 0.5, 50).unwrap(),
            [0.0, 0.0, 2.0, 2.0]
        );
        // One tick of a symmetric taper samples its apex: 3/4 of either control.
        assert_eq!(
            taper(0.0, 0.03, 1, [1.0, 1.0]).unwrap(),
            [0.0, 4.0, 4.0, 0.0]
        );
        // Linear incoming contribution of the two equal start ordinates is 1/2.
        assert_eq!(
            taper(2.0, 0.5, 50, [1.0, 1.0]).unwrap(),
            [2.0, 2.0, 0.0, 0.0]
        );
    }
}
