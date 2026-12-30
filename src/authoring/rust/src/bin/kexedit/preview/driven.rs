use std::{fmt::Write as _, ops::Range};

use kexedit_authoring::{
    Lane, LaneDocument, SavedRide,
    distance::{self, Error},
};
use kexedit_trajectory_kernel::publication::Verdict;

use super::{Failure, Window, input_error, inspect, report};
use crate::{offset, tick};

#[derive(Debug, PartialEq)]
pub(super) struct Request {
    scope: Range<usize>,
    meters: f64,
    recipe: Recipe,
}

#[derive(Debug, PartialEq)]
enum Recipe {
    YawRamp(f64),
    Level,
    TaperedArc(Lane, f64),
}

pub(super) fn parse(args: &[&str]) -> Option<Request> {
    let (start, end, meters, recipe) = match args {
        ["yaw-ramp", start, end, meters, radians] => {
            (start, end, meters, Recipe::YawRamp(offset::parse(radians)?))
        }
        ["level", start, end, meters] => (start, end, meters, Recipe::Level),
        ["tapered-arc", axis, start, end, meters, radians] => {
            let lane = match *axis {
                "pitch" => Lane::Pitch,
                "yaw" => Lane::Yaw,
                _ => return None,
            };
            (
                start,
                end,
                meters,
                Recipe::TaperedArc(lane, offset::parse(radians)?),
            )
        }
        _ => return None,
    };
    let at = |s| usize::try_from(tick("preview", Some(s)).ok()?).ok();
    Some(Request {
        scope: at(start)?..at(end)?,
        meters: offset::parse(meters)?,
        recipe,
    })
}

pub(super) fn run(
    original: &SavedRide,
    doc: &LaneDocument,
    request: Request,
    ops_out: Option<&str>,
) -> Result<String, Failure> {
    let Request {
        scope,
        meters,
        recipe,
    } = request;
    let start = scope.start;
    let result = match recipe {
        Recipe::YawRamp(radians) => distance::driven_yaw(doc, scope, meters, radians, [0.0, 1.0]),
        Recipe::Level => distance::level(doc, scope, meters, [1.0, 1.0]),
        Recipe::TaperedArc(lane, radians) => {
            distance::tapered_arc(doc, lane, scope, meters, radians, [1.0, 1.0])
        }
    };
    let length = doc.length as usize;
    let edit = match result {
        Ok(edit) => edit,
        Err(Error::Stalled(reason)) => {
            return refused(length, reason.tick, Verdict::Stalled(reason));
        }
        Err(Error::Unsatisfiable(reason)) => {
            return refused(length, reason.tick, Verdict::Unsatisfiable(reason));
        }
        Err(Error::Solve(err)) => return Err((2, format!("Native evaluation error: {err}"))),
        Err(err) => return Err(input_error(format!("preview refused: {}", diagnostic(err)))),
    };
    let crossing = edit.crossing;
    let exit = crossing.end_tick;
    let transition = &edit.transitions[0];
    let lane = transition.lane;
    let (mut old_rate, mut hold_end) = (
        doc.initial_lanes[lane as usize].as_ref().unwrap().value,
        length,
    );
    for t in doc.transitions.iter().filter(|t| t.lane == lane) {
        if t.start as usize >= exit {
            hold_end = t.start as usize;
            break;
        }
        old_rate = t.to;
    }
    let mut out = format!(
        "Stations relative to tick {start}\nRequested station [m]: {}\nCrossing step: {} -> {exit}\nBefore crossing [m]: {}\nCrossing station [m]: {}\nOvershoot [m]: {}\n",
        crossing.requested_meters,
        exit - 1,
        crossing.before_meters,
        crossing.end_meters,
        crossing.overshoot_meters()
    );
    if exit < hold_end {
        writeln!(
            out,
            "Post-crossing {} rate [rad/s]: {} on steps [{exit}, {hold_end})",
            lane.name(),
            transition.to
        )
        .unwrap();
    } else {
        out.push_str("Post-crossing hold: none\n");
    }
    let end = if old_rate != transition.to {
        hold_end
    } else {
        exit
    };
    report(
        original,
        doc,
        edit.document,
        Window { lane, start, end },
        exit,
        out,
        ops_out,
    )
}

fn refused(length: usize, tick: usize, verdict: Verdict) -> Result<String, Failure> {
    let native = inspect::publication_verdict(&verdict, tick, length)?;
    Ok(format!(
        "Native replay refused:\n{native}No operations exported.\n"
    ))
}

fn diagnostic(err: Error) -> String {
    match err {
        Error::InvalidScope => "expected start < limit <= ride length".into(),
        Error::InvalidDistance => "distance must be positive".into(),
        Error::InvalidProfile => "invalid cubic profile".into(),
        Error::UnsupportedMotion => {
            "requires driven body-rate lanes and no reverse travel through the crossing".into()
        }
        Error::NoCrossing => "requested distance not reached by the limit tick".into(),
        Error::CoupledRotation => "other angular axes must be still during the edit".into(),
        Error::NotUpright => "level requires an upright, unbanked, nonvertical entry".into(),
        Error::StraddlingTransition => {
            "a selected-lane transition straddles the start or crossing".into()
        }
        Error::WouldChangeFollowingTransition => {
            "exit rate would change a following transition's incoming rate".into()
        }
        Error::NonFiniteControl => "proposal has nonfinite controls".into(),
        Error::AngleMismatch {
            end_tick,
            requested_radians,
            actual_radians,
        } => format!(
            "angle mismatch at tick {end_tick}: requested {requested_radians} rad, realized {actual_radians} rad"
        ),
        Error::InvalidDocument(err) => String::from_utf16_lossy(err.diagnostic()),
        Error::Solve(_) | Error::Stalled(_) | Error::Unsatisfiable(_) => unreachable!(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kexedit_trajectory_kernel::policy::{Lane as NativeLane, Refusal};

    #[test]
    fn driven_preview_crossing_and_refusals() {
        let original = kexedit_authoring::open_saved_ride(include_str!(
            "../../../../../../../docs/driven-preview.kex"
        ))
        .unwrap();
        let SavedRide::Shaped(doc) = &original else {
            panic!("expected v5")
        };
        let preview = |args: &[&str]| run(&original, doc, parse(args).unwrap(), None);
        let yaw = preview(&["yaw-ramp", "20", "100", "4.95", "0.5"]).unwrap();
        assert!(yaw.contains("Crossing step: 69 -> 70\n"));
        let station = |label: &str| -> f64 {
            yaw.lines()
                .find_map(|line| line.strip_prefix(label))
                .unwrap_or_else(|| panic!("missing {label} in {yaw}"))
                .parse()
                .unwrap()
        };
        let requested = station("Requested station [m]: ");
        let before = station("Before crossing [m]: ");
        let arrival = station("Crossing station [m]: ");
        let overshoot = station("Overshoot [m]: ");
        // 10 m/s for 49 and 50 steps at 100 Hz, with packed f32 distances.
        assert_eq!(requested, 4.95);
        assert!(before < requested && requested < arrival, "{yaw}");
        assert!((before - 4.9).abs() < 1e-6, "{yaw}");
        assert!((arrival - 5.0).abs() < 1e-6, "{yaw}");
        assert!((overshoot - 0.05).abs() < 1e-6, "{yaw}");
        assert!(yaw.contains("Post-crossing yaw rate [rad/s]: 2 on steps [70, 140)\n"));
        assert!(yaw.contains("Affected steps: [20, 140)\n"));
        let arc = preview(&["tapered-arc", "pitch", "139", "140", ".05", "-.01"]).unwrap();
        assert!(arc.contains("Post-crossing hold: none\n"));
        let (_, err) = preview(&["level", "20", "69", "4.95"]).unwrap_err();
        assert!(err.contains("not reached by the limit tick"));
        assert!(parse(&["tapered-arc", "roll", "0", "100", "5", "1"]).is_none());
        assert!(parse(&["yaw-ramp", "0", "100", "5", "NaN"]).is_none());
        assert!(parse(&["level", "-1", "100", "5"]).is_none());
        assert!(parse(&["level", "0", "100", "5", "1"]).is_none());

        let mut following = doc.clone();
        following.transitions.push(kexedit_authoring::Transition {
            lane: Lane::Yaw,
            quantity: "yawRadPerSecond",
            start: 93.0,
            end: 110.0,
            to: 0.2,
            shape: kexedit_authoring::Shape::Preset("linear"),
        });
        let following = SavedRide::Shaped(following);
        let SavedRide::Shaped(next_doc) = &following else {
            unreachable!()
        };
        let taper = parse(&["tapered-arc", "yaw", "20", "100", "4.95", "-.4"]).unwrap();
        let report = run(&following, next_doc, taper, None).unwrap();
        assert!(report.contains("Post-crossing yaw rate [rad/s]: 0 on steps [70, 93)\n"));
        assert!(report.contains("Affected steps: [20, 70)\n"));
        let ramp = parse(&["yaw-ramp", "20", "100", "4.95", "0.5"]).unwrap();
        let (code, err) = run(&following, next_doc, ramp, None).unwrap_err();
        assert_eq!(code, 1);
        assert!(err.contains("would change a following transition's incoming rate"));

        let mut oversized = doc.clone();
        oversized.length = f64::from(u32::MAX);
        let oversized = SavedRide::Shaped(oversized);
        let SavedRide::Shaped(oversized_doc) = &oversized else {
            unreachable!()
        };
        let ramp = parse(&["yaw-ramp", "20", "100", "4.95", "0.5"]).unwrap();
        let (code, err) = run(&oversized, oversized_doc, ramp, None).unwrap_err();
        assert_eq!(code, 2);
        assert!(err.starts_with("Native evaluation error:"));

        // Driven rate lanes normally cannot stall. Exercise how the CLI
        // preserves a native refusal if the API returns one.
        let reason = Refusal {
            tick: 7,
            lane: NativeLane::Energy,
            need: 0.0,
            have: -0.5,
        };
        let text = refused(140, reason.tick, Verdict::Stalled(reason)).unwrap();
        assert!(text.contains("Verdict: stalled\nTicks: 7 of 140\nRefusal tick: 7\n"));
        assert!(text.contains("Have [m/s]: -0.5\nNo operations exported.\n"));
    }
}
