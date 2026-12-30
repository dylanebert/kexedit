//! Replace two Normal rises with one. An optional output path saves the fitted ride.
use kexedit_authoring::{
    Energy, FileRevision, LaneDocument, SavedRide,
    candidate::{self, Pose, PoseError, Rejection},
    fit::{self, Search},
    open_saved_ride,
    pullout::{PulloutError, merge_normal_rises},
    save_lane_document,
};
use kexedit_trajectory_kernel::publication::{Publication, Verdict};

const ORIGINAL: &str = include_str!("pullout.kex");
// Measure after the fixed-target unload: its entry depends on the fitted peak,
// but from EXIT onward the Normal samples must be identical.
const EXIT: usize = 125;
const LIMITS: PoseError = PoseError {
    meters: 0.03,
    radians: 0.004,
    meters_per_second: 0.015,
};
const HAND: Pullout = Pullout {
    peak_g: 3.04,
    peak_tick: 95,
};

#[derive(Clone, Copy, Debug)]
struct Pullout {
    peak_g: f64,
    peak_tick: u32,
}

type Trial = Result<(LaneDocument, PoseError), Rejection<PulloutError>>;
type Fit = Search<(LaneDocument, PoseError), Rejection<PulloutError>>;

fn open(text: &str) -> SavedRide {
    open_saved_ride(text).unwrap()
}

fn capture(ride: &SavedRide) -> Publication {
    let result = ride.solve().unwrap().prefix.trajectory;
    assert!(matches!(result.verdict, Verdict::Complete));
    result
}

fn measure(original: &LaneDocument, target: Pose, p: Pullout) -> Trial {
    candidate::evaluate(
        &p,
        |p| merge_normal_rises(original, 15, p.peak_tick, p.peak_g),
        |_, replay| {
            candidate::pose_error(
                target,
                candidate::pose_at(&replay.prefix.trajectory, EXIT).unwrap(),
            )
        },
    )
}

// Keep the discrete alternatives and their independent runs in the recipe.
fn fit(
    original: &LaneDocument,
    target: Pose,
    timing: impl IntoIterator<Item = u32>,
) -> Vec<(u32, Fit)> {
    timing
        .into_iter()
        .map(|peak_tick| {
            let search = fit::search(&[(2.5, 3.5)], &[HAND.peak_g], 1e-5, 32, |values| {
                let value = measure(
                    original,
                    target,
                    Pullout {
                        peak_g: values[0],
                        peak_tick,
                    },
                )?;
                let e = value.1;
                let cost = (e.meters / LIMITS.meters).powi(2)
                    + (e.radians / LIMITS.radians).powi(2)
                    + (e.meters_per_second / LIMITS.meters_per_second).powi(2);
                Ok((cost, value))
            })
            .unwrap();
            (peak_tick, search)
        })
        .collect()
}

fn report<'a>(label: &str, runs: &'a [(u32, Fit)]) -> Option<(&'a LaneDocument, PoseError)> {
    let evaluations: usize = runs.iter().map(|(_, run)| run.evaluations).sum();
    let rejected: usize = runs.iter().map(|(_, run)| run.rejected).sum();
    let limited = runs
        .iter()
        .filter(|(_, run)| run.stop == fit::Stop::PollLimit)
        .count();
    println!(
        "{label}: {} timings, {evaluations} evaluations, {rejected} rejected, {limited} poll limits",
        runs.len()
    );
    if let Some((tick, (values, error))) = runs
        .iter()
        .find_map(|(tick, run)| run.first_rejection.as_ref().map(|error| (tick, error)))
    {
        println!("  first rejected: {} g at tick {tick}", values[0]);
        show_refusal(error);
    }
    let (tick, (values, _, (document, error))) = runs
        .iter()
        .filter_map(|(tick, run)| Some((tick, run.best.as_ref()?)))
        .min_by(|a, b| a.1.1.total_cmp(&b.1.1))?;
    println!(
        "  peak {:.6} g at tick {tick}; {error:?}; within limits: {}",
        values[0],
        error.within(LIMITS)
    );
    Some((document, *error))
}

fn show_refusal(error: &Rejection<PulloutError>) {
    match error {
        Rejection::Build(PulloutError::InvalidDocument(error)) => {
            println!("  {}", String::from_utf16_lossy(error.diagnostic()))
        }
        Rejection::Build(error) => println!("  {error:?}"),
        Rejection::Solve(error) => println!("  {error}"),
        Rejection::Refused(prefix) => match &prefix.trajectory.verdict {
            Verdict::Stalled(r) => println!("  stalled: {r:?}"),
            Verdict::Unsatisfiable(r) => println!("  unsatisfiable: {r:?}"),
            Verdict::Complete => unreachable!(),
        },
    }
}

fn off_plane(mut target: Pose) -> Pose {
    // Before EXIT, Lateral and Roll are zero and the initial frame is planar.
    target.position[0] += 1.0;
    target
}

fn stopped(original: &LaneDocument) -> LaneDocument {
    let mut stopped = original.clone();
    stopped.state.initial.speed = 0.0;
    stopped.energy = Energy::Driven {
        target: 5.0,
        accel: 0.0,
    };
    stopped
}

fn main() {
    let ride = open(ORIGINAL);
    let target = candidate::pose_at(&capture(&ride), EXIT).unwrap();
    let SavedRide::Shaped(original) = ride else {
        unreachable!()
    };
    let proposal = measure(&original, target, HAND).ok().unwrap();
    println!("proposal: {:?}", proposal.1);
    report("fixed timing", &fit(&original, target, [HAND.peak_tick]));
    let fitted = fit(&original, target, 80..=95);
    let (document, error) = report("moving timing", &fitted).unwrap();
    report(
        "off-plane target",
        &fit(&original, off_plane(target), 80..=95),
    );
    report("overlapping transition", &fit(&original, target, [106]));
    report(
        "native refusal",
        &fit(&stopped(&original), target, [HAND.peak_tick]),
    );
    if let Some(path) = std::env::args_os().nth(1) {
        assert!(error.within(LIMITS));
        std::fs::write(path, save_lane_document(document, FileRevision::Stamped)).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_and_unmet_tolerances() {
        let ride = open(ORIGINAL);
        let target = candidate::pose_at(&capture(&ride), EXIT).unwrap();
        let SavedRide::Shaped(original) = ride else {
            unreachable!()
        };
        let fitted = fit(&original, target, 80..=95);
        let (document, error) = report("moving timing", &fitted).unwrap();
        assert!(error.within(LIMITS), "moving timing: {error:?}");
        assert_ne!(document.transitions[0].end, f64::from(HAND.peak_tick));
        for (label, target, ticks) in [
            ("fixed timing", target, 95..=95),
            ("off-plane target", off_plane(target), 80..=95),
        ] {
            let runs = fit(&original, target, ticks);
            let (_, error) = report(label, &runs).unwrap();
            assert!(
                runs.iter()
                    .all(|(_, run)| run.stop == fit::Stop::Resolution && run.rejected == 0),
                "{label}"
            );
            assert!(!error.within(LIMITS), "{label}: {error:?}");
            if label == "off-plane target" {
                assert!(error.meters >= 1.0, "{error:?}");
            }
        }
    }

    #[test]
    fn shared_parameters_and_interleaved_lane() {
        let SavedRide::Shaped(original) = open(ORIGINAL) else {
            unreachable!()
        };
        let parameters = (HAND, 0.4); // second value belongs only to the observation
        let (doc, residual) = candidate::evaluate(
            &parameters,
            |(p, _)| merge_normal_rises(&original, 15, p.peak_tick, p.peak_g),
            |(_, offset), replay| {
                candidate::pose_at(&replay.prefix.trajectory, EXIT)
                    .unwrap()
                    .position[0]
                    + offset
            },
        )
        .ok()
        .unwrap();
        assert_eq!(residual, parameters.1); // planar through the measurement tick
        assert_eq!(doc.transitions.len(), original.transitions.len() - 1);
        assert_eq!(doc.transitions[0].to, HAND.peak_g);
        assert_eq!(doc.transitions[1].lane, kexedit_authoring::Lane::Yaw);
        assert_eq!(doc.transitions[1].start, 25.0);
    }

    #[test]
    fn refusals_keep_native_details() {
        let ride = open(ORIGINAL);
        let target = candidate::pose_at(&capture(&ride), EXIT).unwrap();
        let SavedRide::Shaped(original) = ride else {
            unreachable!()
        };
        assert!(matches!(
            merge_normal_rises(&original, 50, 95, 3.0),
            Err(PulloutError::NotTwoNormalRises)
        ));
        let Err(Rejection::Build(PulloutError::InvalidDocument(error))) = measure(
            &original,
            target,
            Pullout {
                peak_tick: 106,
                ..HAND
            },
        ) else {
            panic!("expected overlapping Normal transition to refuse");
        };
        assert!(String::from_utf16_lossy(error.diagnostic()).contains("overlap"));
        let Err(Rejection::Refused(prefix)) = measure(&stopped(&original), target, HAND) else {
            panic!("expected native physical refusal");
        };
        let Verdict::Unsatisfiable(refusal) = &prefix.trajectory.verdict else {
            panic!("expected unsatisfiable")
        };
        assert_eq!((refusal.tick, refusal.need, refusal.have), (0, 5.0, 0.0));
        assert_eq!(prefix.trajectory.end_tick(), 0);
        assert_eq!(prefix.length, 220);
    }

    #[test]
    fn saved_suffix_replay() {
        let ride = open(ORIGINAL);
        let reference = capture(&ride);
        let target = candidate::pose_at(&reference, EXIT).unwrap();
        let SavedRide::Shaped(original) = &ride else {
            unreachable!()
        };
        let runs = fit(original, target, 80..=95);
        let (fitted, _) = report("moving timing", &runs).unwrap();
        let reopened = open(&save_lane_document(fitted, FileRevision::Stamped));
        let replay = capture(&reopened);
        assert_eq!(replay.end_tick(), reference.end_tick());
        for tick in 0..replay.end_tick() {
            let old = ride.sample(tick as i64).unwrap();
            let new = reopened.sample(tick as i64).unwrap();
            assert_eq!(old[1], new[1], "Lateral at {tick}");
            if tick < 15 || tick >= EXIT {
                assert_eq!(old, new, "fixed prescriptions at {tick}");
            }
        }
        for tick in EXIT..=replay.end_tick() {
            let expected = candidate::pose_at(&reference, tick).unwrap();
            let actual = candidate::pose_at(&replay, tick).unwrap();
            let error = candidate::pose_error(expected, actual);
            assert!(error.within(LIMITS), "reopened suffix at {tick}: {error:?}");
        }
    }
}
