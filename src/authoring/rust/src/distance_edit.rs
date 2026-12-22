use crate::{
    DrivenArcError, Energy, Lane, LaneDocument, bake_driven_yaw_smoothstep,
    read_shaped_prescriptions, ride::source,
};
use kexedit_trajectory_kernel::{motion, policy, publication::Verdict};
use std::ops::Range;

/// Replace yaw transitions wholly inside the selected ticks with a driven
/// smoothstep and its destination hold. No other lane or ride length changes.
/// A suffix that would inherit a different yaw boundary is a scope conflict.
/// Returns the arrival tick of the ramp (not the end of the hold).
pub fn bake_scoped_yaw(
    mut document: LaneDocument,
    scope: Range<usize>,
    length_m: f64,
    end_curvature: f64,
) -> Result<(LaneDocument, usize), String> {
    let Range { start, end } = scope;
    if start >= end || end as f64 > document.length {
        return Err("expected a nonempty tick scope within the ride".into());
    }
    let Energy::Driven { target, accel } = document.energy else {
        return Err("requires driven energy".into());
    };
    let mut incoming_yaw = document.initial_lanes[Lane::Yaw as usize]
        .as_ref()
        .filter(|seed| seed.quantity == "lateralG")
        .ok_or("requires a lateralG yaw lane")?
        .value;
    let mut outgoing_yaw = incoming_yaw;
    for span in document.transitions.iter().filter(|s| s.lane == Lane::Yaw) {
        let (a, b) = (span.start as usize, span.end as usize);
        if (a < start && start < b) || (a < end && end < b) {
            return Err("scope cuts a yaw transition; select whole transitions".into());
        }
        if b <= start {
            incoming_yaw = span.to;
        }
        if b <= end {
            outgoing_yaw = span.to;
        }
    }
    if incoming_yaw != 0.0 {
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
    let mut bake = bake_driven_yaw_smoothstep(
        length_m,
        end_curvature,
        incoming.speed,
        (target, accel),
        end - start,
        original.constants,
    )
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
        DrivenArcError::Motion(stop) => describe_stop(stop, start),
    })?;
    if end as f64 != document.length && bake.last().unwrap().to.to_bits() != outgoing_yaw.to_bits()
    {
        return Err("bake would change unselected yaw after the scope".into());
    }
    let crossing = start + bake.len();
    for span in &mut bake {
        span.start += start as f64;
        span.end += start as f64;
    }

    document.transitions.retain(|span| {
        span.lane != Lane::Yaw || span.end <= start as f64 || span.start >= end as f64
    });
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
