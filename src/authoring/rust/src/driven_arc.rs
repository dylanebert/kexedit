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
        target,
        accel,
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
    let mut station = 0.0;
    let mut correction = 0.0;
    let mut from_force = 0.0;
    let mut transitions = Vec::new();
    let rate = SAVED_RIDE_RATE;
    probe_driven(
        incoming_speed,
        target,
        accel,
        scope_ticks,
        rate,
        constants,
        |incoming, next, tick| {
            let travel = next.distance;
            let remaining = length_m - station;
            let from = station / length_m;
            // Compensated addition keeps an aligned endpoint from acquiring a
            // spurious extra tick through repeatedly subtracting travel.
            let corrected = travel - correction;
            let end = station + corrected;
            correction = (end - station) - corrected;
            station = end;
            let done = station >= length_m;
            if done && next.speed == 0.0 {
                // The crossing tick can still travel, but there is no
                // incoming speed for the following held force to resolve.
                return Err(DrivenArcError::NonForward { tick });
            }
            let covered = if done { remaining.min(travel) } else { travel };
            let to = station.min(length_m) / length_m;
            let smoothstep = |u: f64| u * u * (3.0 - 2.0 * u);
            // Simpson is exact for the cubic curvature on the ramp portion.
            let mean =
                (smoothstep(from) + 4.0 * smoothstep((from + to) / 2.0) + smoothstep(to)) / 6.0;
            let yaw = end_curvature * (mean * covered + (travel - covered)) * rate;
            // On a level planar path gravity is all normal, pitch is zero,
            // and the force policy resolves yaw as -g * lateral / incoming speed.
            let lateral = -yaw * incoming.speed / constants.g;
            let (to, shape) = if done {
                let to = -end_curvature * next.speed * next.speed / constants.g;
                // Pin both ends and the center sample. Equal cubic controls
                // each contribute 3/8 at the center; the ends contribute 1/8.
                let control = (lateral - (from_force + to) / 8.0) * (4.0 / 3.0);
                (to, LaneShape::Bezier([control; 2]))
            } else {
                // One linear destination puts the requested force at the tick center.
                (2.0 * lateral - from_force, LaneShape::Preset("linear"))
            };
            if ![lateral, to].into_iter().all(f64::is_finite)
                || matches!(shape, LaneShape::Bezier([control, _]) if !control.is_finite())
            {
                return Err(DrivenArcError::NonFinite { tick });
            }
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
            transitions.push(Transition {
                lane: Lane::Yaw,
                quantity: "lateralG",
                start: tick as f64,
                end: (tick + 1) as f64,
                to,
                shape,
            });
            from_force = to;
            Ok(done)
        },
    )?;
    if station < length_m {
        return Err(DrivenArcError::InsufficientScope {
            remaining_m: length_m - station,
        });
    }
    Ok(transitions)
}

fn probe_driven(
    incoming_speed: f64,
    target: f64,
    accel: f64,
    ticks: usize,
    rate: f64,
    constants: Constants,
    mut visit: impl FnMut(&State, &State, usize) -> Result<bool, DrivenArcError>,
) -> Result<(), DrivenArcError> {
    if ticks == 0
        || !(rate > 0.0 && rate.is_finite())
        || !(accel >= 0.0 && accel.is_finite())
        || ![incoming_speed, target].into_iter().all(f64::is_finite)
    {
        return Err(DrivenArcError::InvalidInput);
    }
    let energy = Energy::Driven { target, accel };
    let mut probe = State {
        position: [0.0; 3],
        rotation: [0.0, 0.0, 0.0, 1.0],
        speed: incoming_speed,
        distance: 0.0,
    };
    for tick in 0..ticks {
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
