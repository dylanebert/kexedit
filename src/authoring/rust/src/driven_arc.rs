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
    resolve_driven(
        incoming_speed,
        target,
        accel,
        ticks,
        rate,
        constants,
        |travel| {
            (
                per_meter.map(|curvature| curvature * (travel * rate)),
                false,
            )
        },
    )
}

/// Bake a planar yaw curvature ramp from zero to `end_curvature` (rad/m)
/// over `length_m` meters of heartline travel. The crossing tick integrates
/// curvature only through the spatial endpoint: its remaining travel adds
/// no angle. The resulting angular increment is spread over the full tick
/// by the ordinary timed rate. The caller owns any following prescription.
/// `drive` is (target speed in m/s, acceleration limit in m/s²).
/// Returns the shortest whole-tick prefix that covers the requested extent.
pub fn bake_driven_yaw_smoothstep(
    length_m: f64,
    end_curvature: f64,
    incoming_speed: f64,
    drive: (f64, f64),
    scope_ticks: usize,
    rate: f64,
    constants: Constants,
) -> Result<Vec<Intent>, DrivenArcError> {
    if !(length_m > 0.0 && length_m.is_finite() && end_curvature.is_finite()) {
        return Err(DrivenArcError::InvalidInput);
    }
    let (target, accel) = drive;
    let mut remaining_m = length_m;
    let intents = resolve_driven(
        incoming_speed,
        target,
        accel,
        scope_ticks,
        rate,
        constants,
        |travel| {
            let covered = travel.min(remaining_m);
            let from = (length_m - remaining_m) / length_m;
            remaining_m -= covered;
            let to = (length_m - remaining_m) / length_m;
            let smoothstep = |u: f64| u * u * (3.0 - 2.0 * u);
            // Simpson is exact for the cubic curvature on this interval.
            let mean =
                (smoothstep(from) + 4.0 * smoothstep((from + to) / 2.0) + smoothstep(to)) / 6.0;
            (
                [0.0, mean * end_curvature * covered * rate, 0.0],
                remaining_m == 0.0,
            )
        },
    )?;
    if remaining_m > 0.0 {
        return Err(DrivenArcError::InsufficientScope { remaining_m });
    }
    Ok(intents)
}

fn resolve_driven(
    incoming_speed: f64,
    target: f64,
    accel: f64,
    ticks: usize,
    rate: f64,
    constants: Constants,
    mut rates: impl FnMut(f64) -> ([f64; 3], bool),
) -> Result<Vec<Intent>, DrivenArcError> {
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
    let mut intents = Vec::new();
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
        let (omega, done) = rates(next.distance);
        if !omega.into_iter().all(f64::is_finite) {
            return Err(DrivenArcError::NonFinite { tick });
        }
        intents.push(Intent {
            shape: Shape::Rates(omega),
            energy,
        });
        if done {
            break;
        }
        probe.speed = next.speed;
    }
    Ok(intents)
}
