//! Run with `cargo run --features motion --example structural`.
use kexedit_authoring::{
    FileRevision, Lane, LaneDocument, SavedRide, Shape, Transition,
    candidate::{self, PoseError},
    fit, open_saved_ride, save_lane_document,
    structural::{self, EditError},
};
use kexedit_trajectory_kernel::publication::{Publication, Verdict};

const JOIN: u64 = 125;
const SUFFIX: usize = 170;
const HOLD: std::ops::Range<u64> = 25..80;

fn reopen(doc: &LaneDocument) -> SavedRide {
    open_saved_ride(&save_lane_document(doc, FileRevision::Stamped)).unwrap()
}

fn capture(ride: &SavedRide) -> Publication {
    let replay = ride.solve().unwrap().prefix.trajectory;
    match &replay.verdict {
        Verdict::Complete => (),
        Verdict::Stalled(r) => panic!("stalled: {r:?}"),
        Verdict::Unsatisfiable(r) => panic!("unsatisfiable: {r:?}"),
    }
    replay
}

fn original() -> LaneDocument {
    let SavedRide::Shaped(mut prefix) = open_saved_ride(include_str!("pullout.kex")).unwrap()
    else {
        unreachable!()
    };
    let mut appended = prefix.transitions.split_off(4);
    appended[0].shape = Shape::Preset("linear");
    let excursion = prefix
        .transitions
        .iter_mut()
        .find(|t| t.lane == Lane::Yaw)
        .unwrap();
    excursion.end = 45.0;
    excursion.to = 0.03;
    let return_to_zero = Transition {
        start: 45.0,
        end: 60.0,
        to: 0.0,
        ..excursion.clone()
    };
    prefix.transitions.push(return_to_zero);
    prefix.transitions.extend([
        Transition {
            lane: Lane::Roll,
            quantity: "rollRadPerSecond",
            start: 25.0,
            end: 60.0,
            to: 0.0,
            shape: Shape::Preset("linear"),
        },
        Transition {
            lane: Lane::Roll,
            quantity: "rollRadPerSecond",
            start: 60.0,
            end: 85.0,
            to: 0.0,
            shape: Shape::Preset("linear"),
        },
    ]);
    prefix.transitions.extend(appended);
    let SavedRide::Shaped(original) = reopen(&prefix) else {
        unreachable!()
    };
    original
}

fn neighbors(proposal: &LaneDocument, values: &[f64]) -> LaneDocument {
    let mut doc = proposal.clone();
    for t in &mut doc.transitions {
        match (t.lane, t.start as u32) {
            (Lane::Pitch, 34) => t.to = values[0],
            (Lane::Roll, 25) => t.to = values[1],
            _ => {}
        }
    }
    doc
}

fn compare(reference: &Publication, replay: &Publication, tick: usize) -> PoseError {
    candidate::pose_error(
        candidate::pose_at(reference, tick).unwrap(),
        candidate::pose_at(replay, tick).unwrap(),
    )
}

fn score(e: PoseError) -> f64 {
    (e.meters / 0.1).powi(2) + (e.radians / 0.02).powi(2) + (e.meters_per_second / 0.03).powi(2)
}

fn main() {
    let original = original();
    let original_ride = reopen(&original);
    let reference = capture(&original_ride);
    let split = structural::split_transition(&original, Lane::Pitch, 34).unwrap();
    let smoothed = structural::smooth_join(&split, Lane::Pitch, JOIN).unwrap();
    let proposal = structural::zero_lateral_hold(&smoothed, HOLD.start, HOLD.end).unwrap();
    let proposed_ride = reopen(&proposal);
    let proposed = capture(&proposed_ride);
    let fit = fit::search(&[(1.65, 1.9), (-0.2, 0.2)], &[1.775, 0.0], 1e-4, 48, |x| {
        let trial = candidate::evaluate(
            &x,
            |x| Ok::<_, EditError>(neighbors(&proposal, x)),
            |_, replay| compare(&reference, &replay.prefix.trajectory, SUFFIX),
        )?;
        Ok::<_, candidate::Rejection<EditError>>((score(trial.1), trial))
    })
    .unwrap();
    let (values, _, (fitted, measured)) = fit.best.unwrap();
    assert_ne!(values[0], 1.775, "Normal must participate in the refit");
    assert_ne!(values[1], 0.0, "Roll must participate in the refit");
    let fitted_ride = reopen(&fitted);
    let replay = capture(&fitted_ride);
    let before = compare(&reference, &proposed, SUFFIX);
    let after = compare(&reference, &replay, SUFFIX);
    println!(
        "exit: proposal {before:?}; refit {after:?} ({:?}, {} refusals)",
        fit.stop, fit.rejected
    );
    let proposed_end = compare(&reference, &proposed, replay.end_tick());
    let fitted_end = compare(&reference, &replay, replay.end_tick());
    println!("end: proposal {proposed_end:?}; refit {fitted_end:?}");
    assert!(score(fitted_end) < score(proposed_end));
    assert_eq!(
        (after.meters, after.radians, after.meters_per_second),
        (
            measured.meters,
            measured.radians,
            measured.meters_per_second
        )
    );
    assert!(score(after) < 0.75 * score(before));
    assert!(after.within(PoseError {
        meters: 0.12,
        radians: 0.04,
        meters_per_second: 0.04
    }));
    assert_eq!(reference.end_tick(), proposed.end_tick());
    assert_eq!(reference.end_tick(), replay.end_tick());
    for ride in [&proposed_ride, &fitted_ride] {
        let SavedRide::Shaped(doc) = ride else {
            unreachable!()
        };
        assert!(!doc.transitions.iter().any(|t| t.lane == Lane::Yaw
            && t.start < HOLD.end as f64
            && t.end > HOLD.start as f64));
    }
    for tick in 0..replay.end_tick() {
        let old = original_ride.sample(tick as i64).unwrap();
        let hand = proposed_ride.sample(tick as i64).unwrap();
        let new = fitted_ride.sample(tick as i64).unwrap();
        // Changing a target also changes the next transition's incoming value.
        // Normal inherits through [50, 85); Roll inherits through [60, 85).
        for (lane, affected) in [
            (Lane::Pitch, 34..85),
            (Lane::Roll, 25..85),
            (Lane::Yaw, 0..0),
            (Lane::Speed, 0..0),
        ] {
            if !affected.contains(&tick) {
                assert_eq!(
                    hand[lane as usize], new[lane as usize],
                    "refit scope: {lane:?} at {tick}"
                );
            }
        }
        if HOLD.contains(&(tick as u64)) {
            assert_eq!(
                new[1],
                kexedit_authoring::SampledPrescription::Angular {
                    quantity: "lateralG",
                    value: 0.0
                },
                "hold at {tick}"
            );
        } else {
            assert_eq!(old[1], new[1], "unselected yaw at {tick}");
        }
        if tick >= SUFFIX {
            assert_eq!(old, hand, "proposal suffix at {tick}");
            assert_eq!(old, new, "refit suffix at {tick}");
        }
    }
    assert_ne!(
        original_ride.sample(40).unwrap()[1],
        proposed_ride.sample(40).unwrap()[1]
    );
    for (lane, tick) in [(Lane::Pitch, 50), (Lane::Roll, 60)] {
        assert_ne!(
            proposed_ride.sample(tick).unwrap()[lane as usize],
            fitted_ride.sample(tick).unwrap()[lane as usize],
            "{lane:?} refit must change the next transition's inherited entry"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_structural_replay() {
        main();
    }
}
