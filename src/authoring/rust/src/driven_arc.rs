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
    if ticks == 0
        || !(rate > 0.0 && rate.is_finite())
        || !(accel >= 0.0 && accel.is_finite())
        || ![incoming_speed, target]
            .into_iter()
            .chain(per_meter)
            .all(f64::is_finite)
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
        let omega = per_meter.map(|curvature| curvature * (next.distance * rate));
        if !next.speed.is_finite()
            || !next.distance.is_finite()
            || !omega.into_iter().all(f64::is_finite)
        {
            return Err(DrivenArcError::NonFinite { tick });
        }
        if probe.speed < 0.0 || next.speed < 0.0 || next.distance <= 0.0 {
            return Err(DrivenArcError::NonForward { tick });
        }
        intents.push(Intent {
            shape: Shape::Rates(omega),
            energy,
        });
        probe.speed = next.speed;
    }
    Ok(intents)
}
