use crate::{
    DrivenArcError, Energy, Lane, LaneDocument, bake_driven_yaw_smoothstep,
    driven_arc::{bake_driven_level_pitch, bake_driven_rate_arc},
    read_shaped_prescriptions,
    ride::source,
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

/// Replace one driven rate lane with a zero–arc–zero interval. Offset and
/// length are measured along the heartline from the start of the tick scope.
pub fn bake_scoped_rate_arc(
    document: LaneDocument,
    scope: Range<usize>,
    lane: Lane,
    offset_m: f64,
    length_m: f64,
    curvature: f64,
    taper_m: f64,
) -> Result<(LaneDocument, usize), String> {
    bake_scoped(
        document,
        scope,
        length_m,
        Profile::RateArc {
            lane,
            offset_m,
            curvature,
            taper_m,
        },
    )
}

#[derive(Clone, Copy)]
enum Profile {
    Yaw(f64),
    LevelPitch,
    RateArc {
        lane: Lane,
        offset_m: f64,
        curvature: f64,
        taper_m: f64,
    },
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
        Profile::RateArc {
            lane: Lane::Pitch, ..
        } => (Lane::Pitch, "pitch", "pitchRadPerSecond"),
        Profile::RateArc {
            lane: Lane::Yaw, ..
        } => (Lane::Yaw, "yaw", "yawRadPerSecond"),
        Profile::RateArc { .. } => return Err("rate arc requires pitch or yaw".into()),
    };
    let Range { start, end } = scope;
    if start >= end || end as f64 > document.length {
        return Err("expected a nonempty tick scope within the ride".into());
    }
    let Energy::Driven { target, accel } = document.energy else {
        return Err("requires driven energy".into());
    };
    let mut incoming_value = document.initial_lanes[lane as usize]
        .as_ref()
        .filter(|seed| seed.quantity == quantity)
        .ok_or_else(|| format!("requires a {quantity} {name} lane"))?
        .value;
    let mut outgoing_value = incoming_value;
    for span in document.transitions.iter().filter(|s| s.lane == lane) {
        let (a, b) = (span.start as usize, span.end as usize);
        if (a < start && start < b) || (a < end && end < b) {
            return Err(format!(
                "scope cuts a {name} transition; select whole transitions"
            ));
        }
        if b <= start {
            incoming_value = span.to;
        }
        if b <= end {
            outgoing_value = span.to;
        }
    }
    if matches!(profile, Profile::Yaw(_) | Profile::RateArc { .. }) && incoming_value != 0.0 {
        return Err(format!(
            "requires zero incoming {quantity} at the scope start"
        ));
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
    let with_crossing = |bake: Vec<crate::Transition>| {
        let crossing = bake.len();
        (bake, crossing)
    };
    let (mut bake, crossing) = match profile {
        Profile::Yaw(end_curvature) => {
            // For a unit quaternion the chord between local and world up is
            // independent of yaw. A preceding level-pitch bake can leave roundoff.
            let tilt = 2.0 * x.hypot(z);
            if !(tilt <= 1e-12 && (y.hypot(w) - 1.0).abs() <= 1e-12) {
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
            ).map(with_crossing)
        }
        Profile::LevelPitch => {
            let up = 1.0 - 2.0 * (x * x + z * z);
            let across = 2.0 * (x * y + w * z);
            let forward = 2.0 * (w * x - y * z);
            if up <= 0.0 || across.abs() > 1e-12 {
                return Err("requires an upright, unbanked frame at the scope start".into());
            }
            if (incoming_value - up).abs() > 1e-12 {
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
                incoming_value,
                (target, accel),
                end - start,
                original.constants,
            ).map(with_crossing)
        }
        Profile::RateArc { offset_m, curvature, taper_m, .. } => {
            for (tick, intent) in (start..end).zip(&intents[start..end]) {
                let policy::Shape::Rates(rates) = intent.shape else {
                    return Err("requires pitch, yaw and roll rate lanes".into());
                };
                if rates.iter().enumerate().any(|(axis, value)| axis != lane as usize && *value != 0.0) {
                    return Err(format!("step {tick}: requires zero rates on the other lanes within scope"));
                }
            }
            bake_driven_rate_arc((lane, quantity), (offset_m, length_m, curvature, taper_m), incoming.speed,
                &intents[start..end], original.constants)
        }
    }
    .map_err(|error| match error {
        DrivenArcError::InvalidInput => {
            if matches!(profile, Profile::RateArc { .. }) {
                "expected a finite distance interval with nonnegative offset, positive length, finite curvature and taper at most half the length".into()
            } else {
                "expected a positive finite distance and finite curvature".into()
            }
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
        && bake.last().map_or(0.0, |span| span.to).to_bits() != outgoing_value.to_bits()
    {
        return Err(format!(
            "bake would change unselected {name} after the scope"
        ));
    }
    let crossing = start + crossing;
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
