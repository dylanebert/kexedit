use crate::{Lane, Shape as LaneShape, Transition, ride::SAVED_RIDE_RATE};
use kexedit_trajectory_kernel::{
    State,
    policy::{self, Constants, Energy, Intent, Shape, Stop},
};

#[derive(Debug)]
pub enum DrivenArcError {
    InvalidInput,
    Motion(Stop),
    NonFinite { tick: usize },
    NonForward { tick: usize },
    PitchBranch { tick: usize },
    InsufficientScope { remaining_m: f64 },
}

/// Convert constant body angular change per meter of heartline travel to
/// ordinary timed rates over a fixed tick scope. The drive target and limit
/// are preserved on every tick. Angles follow the pitch, yaw and roll lane
/// signs. Re-resolve after changing the incoming speed or drive.
///
/// This does not choose a duration for a requested distance. It refuses a
/// stationary or reversing interval instead of emitting a partial edit.
pub fn resolve_driven_arc(
    per_meter: [f64; 3],
    incoming_speed: f64,
    target: f64,
    accel: f64,
    ticks: usize,
    rate: f64,
    constants: Constants,
) -> Result<Vec<Intent>, DrivenArcError> {
    if !per_meter.into_iter().all(f64::is_finite) {
        return Err(DrivenArcError::InvalidInput);
    }
    let energy = Energy::Driven { target, accel };
    let mut intents = Vec::new();
    probe_driven(
        incoming_speed,
        |_| energy,
        ticks,
        rate,
        constants,
        |_, next, tick| {
            let omega = per_meter.map(|curvature| curvature * (next.distance * rate));
            if !omega.into_iter().all(f64::is_finite) {
                return Err(DrivenArcError::NonFinite { tick });
            }
            intents.push(Intent {
                shape: Shape::Rates(omega),
                energy,
            });
            Ok(false)
        },
    )?;
    Ok(intents)
}

/// Bake a level, zero-bank yaw curvature ramp from zero to `end_curvature`
/// (rad/m) over `length_m` meters of heartline travel into v5 lateral force
/// transitions. The crossing tick uses destination curvature after the
/// spatial endpoint. The returned transitions start at local tick zero,
/// take incoming lateral force zero, and require normal 1 g and roll rate
/// zero throughout. The final destination is the force for destination
/// curvature at the final tick's arrival speed; v5 holds that force, not
/// curvature, after the bake. `drive` is (target m/s, acceleration limit m/s²).
/// Uses the v5 ride clock. Returns the shortest whole-tick prefix covering
/// the ramp, or refuses if it does not fit `scope_ticks` or arrives stopped.
pub fn bake_driven_yaw_smoothstep(
    length_m: f64,
    end_curvature: f64,
    incoming_speed: f64,
    drive: (f64, f64),
    scope_ticks: usize,
    constants: Constants,
) -> Result<Vec<Transition>, DrivenArcError> {
    if !(length_m > 0.0 && length_m.is_finite() && end_curvature.is_finite()) {
        return Err(DrivenArcError::InvalidInput);
    }
    let (target, accel) = drive;
    let energy = Energy::Driven { target, accel };
    let mut station = Station::default();
    let mut from_force = 0.0;
    let mut transitions = Vec::new();
    let rate = SAVED_RIDE_RATE;
    probe_driven(
        incoming_speed,
        |_| energy,
        scope_ticks,
        rate,
        constants,
        |incoming, next, tick| {
            let travel = next.distance;
            let from = station.travel / length_m;
            let (covered, done) = station.cover(travel, 0.0, length_m);
            if done && next.speed == 0.0 {
                // The crossing tick can still travel, but there is no
                // incoming speed for the following held force to resolve.
                return Err(DrivenArcError::NonForward { tick });
            }
            let to = station.travel.min(length_m) / length_m;
            let smoothstep = |u: f64| u * u * (3.0 - 2.0 * u);
            // Simpson is exact for the cubic curvature on the ramp portion.
            let mean =
                (smoothstep(from) + 4.0 * smoothstep((from + to) / 2.0) + smoothstep(to)) / 6.0;
            let yaw = end_curvature * (mean * covered + (travel - covered)) * rate;
            // On a level planar path gravity is all normal, pitch is zero,
            // and the force policy resolves yaw as -g * lateral / incoming speed.
            let lateral = -yaw * incoming.speed / constants.g;
            let hold = done.then(|| -end_curvature * next.speed * next.speed / constants.g);
            let span = centered_tick(Lane::Yaw, "lateralG", tick, from_force, lateral, hold)?;
            // Enforce the ordinary force policy's domain without duplicating
            // its incoming-speed floor or other refusal thresholds.
            policy::advance(
                incoming,
                Shape::Forces {
                    normal: 1.0,
                    lateral,
                    roll: 0.0,
                },
                energy,
                rate,
                constants,
                tick,
            )
            .map_err(DrivenArcError::Motion)?;
            from_force = span.to;
            transitions.push(span);
            Ok(done)
        },
    )?;
    station.finish(length_m)?;
    Ok(transitions)
}

/// Turn a planar grade to level at constant pitch curvature per heartline
/// meter, then hold 1 g. The seam tick covers only part of the arc and uses
/// one equivalent held rate; its translation is not split into two chords.
#[cfg(feature = "cli")]
pub(crate) fn bake_driven_level_pitch(
    length_m: f64,
    pitch: f64,
    mut state: State,
    mut from_force: f64,
    drive: (f64, f64),
    scope_ticks: usize,
    constants: Constants,
) -> Result<Vec<Transition>, DrivenArcError> {
    let curvature = -pitch / length_m;
    if !(length_m > 0.0 && length_m.is_finite() && curvature.is_finite()) {
        return Err(DrivenArcError::InvalidInput);
    }
    let (target, accel) = drive;
    let energy = Energy::Driven { target, accel };
    let rate = SAVED_RIDE_RATE;
    let mut station = Station::default();
    let mut transitions = Vec::new();
    probe_driven(
        state.speed,
        |_| energy,
        scope_ticks,
        rate,
        constants,
        |incoming, next, tick| {
            let (covered, done) = station.cover(next.distance, 0.0, length_m);
            if done && next.speed == 0.0 {
                return Err(DrivenArcError::NonForward { tick });
            }
            let omega = curvature * covered * rate;
            let [x, _, z, _] = state.rotation;
            let up = 1.0 - 2.0 * (x * x + z * z);
            let normal =
                up + omega * (incoming.speed - constants.heart_to_com * omega) / constants.g;
            let span = centered_tick(
                Lane::Pitch,
                "normalG",
                tick,
                from_force,
                normal,
                done.then_some(1.0),
            )?;
            let (resolved, arrived) = policy::advance(
                &state,
                Shape::Forces {
                    normal,
                    lateral: 0.0,
                    roll: 0.0,
                },
                energy,
                rate,
                constants,
                tick,
            )
            .map_err(DrivenArcError::Motion)?;
            if (resolved.omega[0] - omega).abs() > 1e-10 * omega.abs().max(1.0) {
                return Err(DrivenArcError::PitchBranch { tick });
            }
            state = arrived;
            from_force = span.to;
            transitions.push(span);
            Ok(done)
        },
    )?;
    station.finish(length_m)?;
    Ok(transitions)
}

/// Bake an arc bracketed by zero rate. Full-speed interior ticks with equal
/// rates share an implicit hold; only changing samples need transitions.
#[cfg(feature = "cli")]
pub(crate) fn bake_driven_rate_arc(
    lane: (Lane, &'static str),
    interval: (f64, f64, f64, f64),
    incoming_speed: f64,
    intents: &[Intent],
    constants: Constants,
) -> Result<(Vec<Transition>, usize), DrivenArcError> {
    let (offset, length, curvature, taper) = interval;
    let extent = offset + length;
    if !(offset >= 0.0
        && extent > offset
        && extent.is_finite()
        && curvature.is_finite()
        && taper >= 0.0
        && taper <= length / 2.0)
    {
        return Err(DrivenArcError::InvalidInput);
    }
    let rate = SAVED_RIDE_RATE;
    let mut station = Station::default();
    let mut samples = Vec::new();
    let mut first = 0;
    let mut crossing = 0;
    probe_driven(
        incoming_speed,
        |tick| intents[tick].energy,
        intents.len(),
        rate,
        constants,
        |_, next, tick| {
            let from = station.travel;
            let (in_scope, done) = station.cover(next.distance, offset, extent);
            if done && next.speed == 0.0 {
                return Err(DrivenArcError::NonForward { tick });
            }
            if station.travel > offset {
                if samples.is_empty() {
                    first = tick;
                }
                let lead = (offset - from).max(0.0);
                let covered = (in_scope - lead).max(0.0);
                let begin = (from - offset).max(0.0);
                let finish = (begin + covered).min(length);
                let weighted = if taper == 0.0 || (begin >= taper && finish <= length - taper) {
                    covered
                } else {
                    let integral = |s: f64| {
                        let edge = |u: f64| taper * u * u * u * (1.0 - 0.5 * u);
                        if s < taper {
                            edge(s / taper)
                        } else if s > length - taper {
                            length - taper - edge((length - s) / taper)
                        } else {
                            s - taper / 2.0
                        }
                    };
                    integral(finish) - integral(begin)
                };
                let omega = curvature * (weighted * rate);
                if !omega.is_finite() {
                    return Err(DrivenArcError::NonFinite { tick });
                }
                samples.push(omega);
                crossing = tick + 1;
            }
            Ok(done)
        },
    )?;
    station.finish(extent)?;
    let mut spans = Vec::new();
    let mut from = 0.0;
    for (i, &sample) in samples.iter().enumerate() {
        let to = samples.get(i + 1).copied().unwrap_or(0.0);
        if from != sample || sample != to {
            spans.push(centered_tick(
                lane.0,
                lane.1,
                first + i,
                from,
                sample,
                Some(to),
            )?);
        }
        from = to;
    }
    Ok((spans, crossing))
}

#[derive(Default)]
struct Station {
    travel: f64,
    correction: f64,
}

impl Station {
    fn cover(&mut self, travel: f64, offset: f64, length: f64) -> (f64, bool) {
        let remaining = length - self.travel;
        // Compensated addition avoids an extra tick at an aligned endpoint.
        let corrected = travel - self.correction;
        let end = self.travel + corrected;
        self.correction = (end - self.travel) - corrected;
        // Even a compensated sum of rounded steps can land one ULP short.
        // Count that as arrival only after entering the arc.
        self.travel = if end > offset && end.next_up() == length {
            length
        } else {
            end
        };
        let done = self.travel >= length;
        (if done { remaining.min(travel) } else { travel }, done)
    }

    fn finish(&self, length: f64) -> Result<(), DrivenArcError> {
        if !self.travel.is_finite() {
            return Err(DrivenArcError::InvalidInput);
        }
        if self.travel < length {
            return Err(DrivenArcError::InsufficientScope {
                remaining_m: length - self.travel,
            });
        }
        Ok(())
    }
}

fn centered_tick(
    lane: Lane,
    quantity: &'static str,
    tick: usize,
    from: f64,
    sample: f64,
    hold: Option<f64>,
) -> Result<Transition, DrivenArcError> {
    let (to, shape) = if let Some(to) = hold {
        // Pin both ends and the center sample. Each cubic control contributes
        // 3/8 at the center; each endpoint contributes 1/8.
        let control = (sample - (from + to) / 8.0) * (4.0 / 3.0);
        (to, LaneShape::Bezier([control; 2]))
    } else {
        (2.0 * sample - from, LaneShape::Preset("linear"))
    };
    if ![sample, to].into_iter().all(f64::is_finite)
        || matches!(shape, LaneShape::Bezier([control, _]) if !control.is_finite())
    {
        return Err(DrivenArcError::NonFinite { tick });
    }
    Ok(Transition {
        lane,
        quantity,
        start: tick as f64,
        end: (tick + 1) as f64,
        to,
        shape,
    })
}

fn probe_driven(
    incoming_speed: f64,
    mut drive: impl FnMut(usize) -> Energy,
    ticks: usize,
    rate: f64,
    constants: Constants,
    mut visit: impl FnMut(&State, &State, usize) -> Result<bool, DrivenArcError>,
) -> Result<(), DrivenArcError> {
    if ticks == 0 || !(rate > 0.0 && rate.is_finite()) || !incoming_speed.is_finite() {
        return Err(DrivenArcError::InvalidInput);
    }
    let mut probe = State {
        position: [0.0; 3],
        rotation: [0.0, 0.0, 0.0, 1.0],
        speed: incoming_speed,
        distance: 0.0,
    };
    for tick in 0..ticks {
        let energy = drive(tick);
        if !matches!(energy, Energy::Driven { target, accel } if target.is_finite() && accel.is_finite() && accel >= 0.0)
        {
            return Err(DrivenArcError::InvalidInput);
        }
        // For driven timed rates, longitudinal motion is independent of pose
        // and rates. Probe one straight tick from distance zero to read the
        // full-precision increment without subtracting cumulative stations.
        let (_, next) = policy::advance(
            &probe,
            Shape::Rates([0.0; 3]),
            energy,
            rate,
            constants,
            tick,
        )
        .map_err(DrivenArcError::Motion)?;
        if !next.speed.is_finite() || !next.distance.is_finite() {
            return Err(DrivenArcError::NonFinite { tick });
        }
        if probe.speed < 0.0 || next.speed < 0.0 || next.distance <= 0.0 {
            return Err(DrivenArcError::NonForward { tick });
        }
        if visit(&probe, &next, tick)? {
            break;
        }
        probe.speed = next.speed;
    }
    Ok(())
}
