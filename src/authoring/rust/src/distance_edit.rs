use crate::{
    DrivenArcError, Energy, Lane, LaneDocument, bake_driven_yaw_smoothstep,
    driven_arc::bake_driven_level_pitch, read_shaped_prescriptions, ride::source,
};
use kexedit_trajectory_kernel::{motion, policy, publication::Verdict};
use std::ops::Range;

/// Replace yaw transitions wholly inside the selected ticks with a driven
/// smoothstep and its destination hold. No other lane or ride length changes.
/// A suffix that would inherit a different yaw boundary is a scope conflict.
/// Returns the arrival tick of the ramp (not the end of the hold).
pub fn bake_scoped_yaw(
    document: LaneDocument,
    scope: Range<usize>,
    length_m: f64,
    end_curvature: f64,
) -> Result<(LaneDocument, usize), String> {
    bake_scoped(document, scope, length_m, Profile::Yaw(end_curvature))
}

/// Replace Normal inside the scope with a constant-curvature turn to level
/// and a 1 g hold. Requires an upright, unbanked, laterally straight approach.
pub fn bake_scoped_level_pitch(
    document: LaneDocument,
    scope: Range<usize>,
    length_m: f64,
) -> Result<(LaneDocument, usize), String> {
    bake_scoped(document, scope, length_m, Profile::LevelPitch)
}

#[derive(Clone, Copy)]
enum Profile {
    Yaw(f64),
    LevelPitch,
}

fn bake_scoped(
    mut document: LaneDocument,
    scope: Range<usize>,
    length_m: f64,
    profile: Profile,
) -> Result<(LaneDocument, usize), String> {
    let (lane, name, quantity) = match profile {
        Profile::Yaw(_) => (Lane::Yaw, "yaw", "lateralG"),
        Profile::LevelPitch => (Lane::Pitch, "pitch", "normalG"),
    };
    let Range { start, end } = scope;
    if start >= end || end as f64 > document.length {
        return Err("expected a nonempty tick scope within the ride".into());
    }
    let Energy::Driven { target, accel } = document.energy else {
        return Err("requires driven energy".into());
    };
    let mut incoming_force = document.initial_lanes[lane as usize]
        .as_ref()
        .filter(|seed| seed.quantity == quantity)
        .ok_or_else(|| format!("requires a {quantity} {name} lane"))?
        .value;
    let mut outgoing_force = incoming_force;
    for span in document.transitions.iter().filter(|s| s.lane == lane) {
        let (a, b) = (span.start as usize, span.end as usize);
        if (a < start && start < b) || (a < end && end < b) {
            return Err(format!(
                "scope cuts a {name} transition; select whole transitions"
            ));
        }
        if b <= start {
            incoming_force = span.to;
        }
        if b <= end {
            outgoing_force = span.to;
        }
    }
    if matches!(profile, Profile::Yaw(_)) && incoming_force != 0.0 {
        return Err("requires zero incoming lateralG at the scope start".into());
    }

    let intents = read_shaped_prescriptions(&document)?
        .resolve()
        .map_err(|e| e.to_string())?;
    let original = source(&document.state, document.length, &intents);
    let mut incoming = original.initial;
    for (tick, intent) in intents[..start].iter().enumerate() {
        incoming = policy::advance(
            &incoming,
            intent.shape,
            intent.energy,
            original.rate,
            original.constants,
            tick,
        )
        .map_err(|stop| format!("cannot reach scope start: {}", describe_stop(stop, 0)))?
        .1;
    }
    let [x, y, z, w] = incoming.rotation;
    let mut bake = match profile {
        Profile::Yaw(end_curvature) => {
            if x != 0.0 || z != 0.0 || (y.hypot(w) - 1.0).abs() > 1e-12 {
                return Err("requires a level, unbanked frame at the scope start".into());
            }
            for (tick, intent) in (start..end).zip(&intents[start..end]) {
                if !matches!(
                    intent.shape,
                    policy::Shape::Forces {
                        normal: 1.0,
                        roll: 0.0,
                        ..
                    }
                ) {
                    return Err(format!(
                        "step {tick}: requires normalG 1 and rollRadPerSecond 0 within scope"
                    ));
                }
            }
            bake_driven_yaw_smoothstep(
                length_m,
                end_curvature,
                incoming.speed,
                (target, accel),
                end - start,
                original.constants,
            )
        }
        Profile::LevelPitch => {
            let up = 1.0 - 2.0 * (x * x + z * z);
            let across = 2.0 * (x * y + w * z);
            let forward = 2.0 * (w * x - y * z);
            if up <= 0.0 || across.abs() > 1e-12 {
                return Err("requires an upright, unbanked frame at the scope start".into());
            }
            if (incoming_force - up).abs() > 1e-12 {
                return Err("requires straight-running normalG at the scope start".into());
            }
            for (tick, intent) in (start..end).zip(&intents[start..end]) {
                if !matches!(
                    intent.shape,
                    policy::Shape::Forces {
                        lateral: 0.0,
                        roll: 0.0,
                        ..
                    }
                ) {
                    return Err(format!(
                        "step {tick}: requires lateralG 0 and rollRadPerSecond 0 within scope"
                    ));
                }
            }
            bake_driven_level_pitch(
                length_m,
                forward.atan2(up),
                incoming,
                incoming_force,
                (target, accel),
                end - start,
                original.constants,
            )
        }
    }
    .map_err(|error| match error {
        DrivenArcError::InvalidInput => {
            "expected a positive finite distance and finite curvature".into()
        }
        DrivenArcError::InsufficientScope { remaining_m } => {
            format!("insufficient scope: {remaining_m} m remains at tick {end}")
        }
        DrivenArcError::NonFinite { tick } => format!("step {}: nonfinite bake", start + tick),
        DrivenArcError::NonForward { tick } => format!(
            "step {}: bake requires forward motion and a moving arrival",
            start + tick
        ),
        DrivenArcError::PitchBranch { tick } => format!(
            "step {}: normalG cannot resolve the requested pitch rate",
            start + tick
        ),
        DrivenArcError::Motion(stop) => describe_stop(stop, start),
    })?;
    if end as f64 != document.length
        && bake.last().unwrap().to.to_bits() != outgoing_force.to_bits()
    {
        return Err(format!(
            "bake would change unselected {name} after the scope"
        ));
    }
    let crossing = start + bake.len();
    for span in &mut bake {
        span.start += start as f64;
        span.end += start as f64;
    }

    document
        .transitions
        .retain(|span| span.lane != lane || span.end <= start as f64 || span.start >= end as f64);
    document.transitions.extend(bake);
    document.transitions.sort_by(|a, b| {
        a.start
            .partial_cmp(&b.start)
            .unwrap()
            .then(a.lane.cmp(&b.lane))
    });
    // Validate the actual timed representation, not just the probe.
    validate_scope(&document, end)?;
    Ok((document, crossing))
}

fn validate_scope(document: &LaneDocument, end: usize) -> Result<(), String> {
    let intents = read_shaped_prescriptions(document)?
        .resolve()
        .map_err(|e| e.to_string())?;
    let solved = motion::evaluate_prefix(source(&document.state, end as f64, &intents[..end]))
        .map_err(|e| e.diagnostic().to_owned())?;
    match solved.trajectory.verdict {
        Verdict::Complete => Ok(()),
        Verdict::Stalled(refusal) | Verdict::Unsatisfiable(refusal) => {
            Err(describe_stop(policy::Stop::Refused(refusal), 0))
        }
    }
}

fn describe_stop(stop: policy::Stop, offset: usize) -> String {
    match stop {
        policy::Stop::Evaluation(e) => e.diagnostic().into(),
        policy::Stop::Refused(r) => {
            let lane = match r.lane {
                policy::Lane::Energy => "energy",
                policy::Lane::Forces(quantity) => quantity.label(),
            };
            format!(
                "step {}: {lane} requires {}, found {}",
                r.tick + offset,
                r.need,
                r.have
            )
        }
    }
}
