#![cfg(feature = "motion")]

use kexedit_authoring::{
    Energy, FileRevision, InitialState, Lane, LaneDocument, LaneSeed, RideConstants, RideState,
    SavedRide, Shape, Transition,
    geometry_to_force::{Exit, Limits, Outcome, Pose, PoseError, Sample, derive_seed, fit},
    open_saved_ride, save_lane_document, solve_shaped_ride,
};
use kexedit_trajectory_kernel::{State, march, publication::Verdict};

const GROUPS: &[&[usize]] = &[&[0], &[1, 5], &[2], &[4], &[7]];
const LIMITS: Limits = Limits {
    path: PoseError {
        position_m: 0.001,
        orientation_rad: 0.0002,
    },
    exit: PoseError {
        position_m: 0.0002,
        orientation_rad: 0.00005,
    },
    exit_speed_mps: 0.0001,
    iterations: 25,
};

fn fixture() -> LaneDocument {
    use Lane::*;
    let quantities = ["normalG", "lateralG", "rollRadPerSecond"];
    LaneDocument {
        state: RideState {
            initial: InitialState {
                position: [2.0, 4.0, -1.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                speed: 13.0,
            },
            constants: RideConstants {
                g: 9.81,
                heart_to_com: 0.3,
                mass: 500.0,
                friction: 0.01,
                drag: 0.1,
                heart_to_rail: None,
            },
        },
        length: 170.0,
        initial_lanes: [
            Some(LaneSeed {
                quantity: quantities[0],
                value: 0.7,
            }),
            Some(LaneSeed {
                quantity: quantities[1],
                value: 0.0,
            }),
            Some(LaneSeed {
                quantity: quantities[2],
                value: 0.0,
            }),
            None,
        ],
        transitions: [
            (Pitch, 0, 28, 1.65),
            (Yaw, 4, 27, 0.29),
            (Roll, 9, 32, 1.18),
            (Yaw, 36, 55, 0.0),
            (Roll, 59, 95, -1.42),
            (Yaw, 88, 101, 0.29),
            (Roll, 115, 142, 0.0),
            (Pitch, 126, 155, 0.95),
            (Yaw, 145, 159, 0.0),
        ]
        .into_iter()
        .map(|(lane, start, end, to)| Transition {
            lane,
            quantity: quantities[lane as usize],
            start: start as f64,
            end: end as f64,
            to,
            shape: Shape::Preset("smoothstep"),
        })
        .collect(),
        energy: Energy::Free,
    }
}

fn text(doc: &LaneDocument) -> String {
    save_lane_document(doc, FileRevision::Stamped)
}

// Exercise the ordinary saved controls through a fresh native solve, then
// replay its resolved inputs at full precision from the saved entry.
fn replay(doc: &LaneDocument) -> Vec<State> {
    let SavedRide::Shaped(saved) = open_saved_ride(&text(doc)).unwrap() else {
        panic!("expected v5");
    };
    let solved = solve_shaped_ride(&saved).unwrap();
    let trace = solved.prefix.trajectory;
    assert!(matches!(trace.verdict, Verdict::Complete));
    assert_eq!(trace.end_tick(), saved.length as usize);
    let entry = saved.state.initial;
    let initial = State {
        position: entry.position,
        rotation: entry.rotation,
        speed: entry.speed,
        distance: 0.0,
    };
    march(initial, &trace.inputs, 0.01).collect()
}

fn pose(state: State) -> Pose {
    Pose {
        position: state.position,
        rotation: state.rotation,
    }
}

fn targets() -> (Vec<Sample>, Exit, Vec<State>) {
    let reference = replay(&fixture());
    let last = *reference.last().unwrap();
    let samples = reference
        .iter()
        .enumerate()
        .skip(1)
        .map(|(tick, &state)| Sample {
            tick,
            pose: pose(state),
        })
        .collect();
    (
        samples,
        Exit {
            pose: pose(last),
            speed_mps: last.speed,
        },
        reference,
    )
}

fn warm_start() -> LaneDocument {
    let mut seed = fixture();
    for (group, value) in GROUPS.iter().zip([1.18, -0.06, 0.65, -0.83, 1.28]) {
        for &i in *group {
            seed.transitions[i].to = value;
        }
    }
    seed
}

fn measure(actual: &[State], expected: &[State]) -> PoseError {
    assert_eq!(actual.len(), expected.len());
    let mut errors = PoseError {
        position_m: 0.0,
        orientation_rad: 0.0,
    };
    for (a, b) in actual.iter().zip(expected) {
        let p = a
            .position
            .iter()
            .zip(b.position)
            .map(|(a, b)| (a - b).powi(2))
            .sum::<f64>()
            .sqrt();
        let cosine = a
            .rotation
            .iter()
            .zip(b.rotation)
            .map(|(a, b)| a * b)
            .sum::<f64>()
            .abs();
        let angle = 2.0 * cosine.min(1.0).acos();
        errors.position_m = errors.position_m.max(p);
        errors.orientation_rad = errors.orientation_rad.max(angle);
    }
    errors
}

#[test]
fn geometry_to_force_recovers_bank_reversal_on_saved_remarch() {
    let (mut samples, exit, reference) = targets();
    flip_alternate_quaternions(&mut samples);
    let seed = warm_start();
    let before = measure(&replay(&seed), &reference);
    assert!(
        before.position_m > LIMITS.path.position_m
            && before.orientation_rad > LIMITS.path.orientation_rad,
        "seed unexpectedly fits: {before:?}"
    );
    check_saved_fit("warm", &seed, &samples, &exit, &reference);
}

#[test]
fn geometry_to_force_seed_from_poses_recovers_on_saved_remarch() {
    let (mut samples, exit, reference) = targets();
    let mut layout = fixture();
    for &i in GROUPS.iter().flat_map(|g| g.iter()) {
        layout.transitions[i].to = 0.0;
    }
    let derived = derive_seed(&layout, GROUPS, &samples).unwrap();
    assert_only_groups_changed(&derived, &layout);

    let mut different_placeholders = layout.clone();
    for &i in GROUPS.iter().flat_map(|g| g.iter()) {
        different_placeholders.transitions[i].to = 10.0 - i as f64;
    }
    assert_eq!(
        text(&derived),
        text(&derive_seed(&different_placeholders, GROUPS, &samples).unwrap()),
        "derivation must not read free placeholders, even within a tie"
    );
    flip_alternate_quaternions(&mut samples);
    assert_eq!(
        text(&derived),
        text(&derive_seed(&layout, GROUPS, &samples).unwrap()),
        "quaternion representatives changed the seed"
    );
    let changed: Vec<_> = replay(&warm_start())
        .into_iter()
        .enumerate()
        .skip(1)
        .map(|(tick, state)| Sample {
            tick,
            pose: pose(state),
        })
        .collect();
    let changed_seed = derive_seed(&layout, GROUPS, &changed).unwrap();
    for group in GROUPS {
        let i = group[0];
        assert!(
            (derived.transitions[i].to - changed_seed.transitions[i].to).abs() > 0.01,
            "changed motion did not influence group {group:?}"
        );
    }
    check_saved_fit("derived", &derived, &samples, &exit, &reference);

    // Keep orientation fixed but change timed travel. A rotation-only seed
    // would miss the change to the forces (roll rate should stay the same).
    let entry = layout.state.initial.position;
    for sample in &mut samples {
        for (p, origin) in sample.pose.position.iter_mut().zip(entry) {
            *p = origin + 1.1 * (*p - origin);
        }
    }
    let faster = derive_seed(&layout, GROUPS, &samples).unwrap();
    for i in [0, 1, 7] {
        assert!((faster.transitions[i].to - derived.transitions[i].to).abs() > 0.01);
    }
    for i in [2, 4] {
        assert_eq!(faster.transitions[i].to, derived.transitions[i].to);
    }
}

fn flip_alternate_quaternions(samples: &mut [Sample]) {
    for sample in samples.iter_mut().step_by(2) {
        sample.pose.rotation = sample.pose.rotation.map(|v| -v);
    }
}

fn assert_only_groups_changed(actual: &LaneDocument, layout: &LaneDocument) {
    let mut unchanged = actual.clone();
    for group in GROUPS {
        for &i in *group {
            assert_eq!(actual.transitions[i].to, actual.transitions[group[0]].to);
            unchanged.transitions[i].to = layout.transitions[i].to;
        }
    }
    assert_eq!(
        text(&unchanged),
        text(layout),
        "only grouped destinations may change"
    );
}

fn check_saved_fit(
    label: &str,
    seed: &LaneDocument,
    samples: &[Sample],
    exit: &Exit,
    reference: &[State],
) {
    let result = fit(seed, GROUPS, samples, exit, &LIMITS).unwrap();
    assert!(
        matches!(result.outcome, Outcome::Recovered),
        "{:?}: {:?}",
        result.outcome,
        result.errors
    );
    assert_eq!(result.end_tick, 170);
    assert_only_groups_changed(&result.controls, seed);
    let actual = replay(&result.controls);
    let after = measure(&actual, reference);
    let at_exit = measure(&actual[170..], &reference[170..]);
    let speed = (actual[170].speed - exit.speed_mps).abs();
    eprintln!(
        "{label} seed: {:?}; remarch: {after:?}, exit: {at_exit:?}, exit speed error {speed:e} m/s, iterations {}",
        result.seed_errors, result.iterations
    );
    assert!(
        after.position_m <= LIMITS.path.position_m
            && after.orientation_rad <= LIMITS.path.orientation_rad,
        "path: {after:?}"
    );
    assert!(
        at_exit.position_m <= LIMITS.exit.position_m
            && at_exit.orientation_rad <= LIMITS.exit.orientation_rad
            && speed <= LIMITS.exit_speed_mps,
        "exit: {at_exit:?}, speed error {speed}"
    );
}

#[test]
fn geometry_to_force_rejects_exit_contradicting_final_sample() {
    let (samples, mut exit, _) = targets();
    // The final sample and exit now demand disjoint position balls at tick 170.
    exit.pose.position[0] += 1.0;
    let result = fit(&warm_start(), GROUPS, &samples, &exit, &LIMITS).unwrap();
    assert!(
        matches!(result.outcome, Outcome::OutsideTolerance),
        "{:?}: {:?}",
        result.outcome,
        result.errors
    );
    assert_eq!(result.end_tick, 170);
    let errors = result.errors.unwrap();
    assert!(errors.path.position_m + errors.exit.position_m >= 1.0 - 1e-12);
}

#[test]
fn geometry_to_force_requires_each_exit_bound_even_when_the_path_fits() {
    let (samples, exit, _) = targets();
    let exact = fixture();
    let mut position = exit.pose;
    position.position[0] += 1.0;
    let mut rotation = exit.pose;
    rotation.rotation.rotate_left(1); // different unit quaternion, not a sign flip
    for exit in [
        Exit {
            pose: position,
            ..exit
        },
        Exit {
            pose: rotation,
            ..exit
        },
        Exit {
            speed_mps: exit.speed_mps + 1.0,
            ..exit
        },
    ] {
        // No fit variables: only the selected exit bound can fail.
        let result = fit(&exact, &[], &samples, &exit, &LIMITS).unwrap();
        assert!(
            matches!(result.outcome, Outcome::OutsideTolerance),
            "{:?}: {:?}",
            result.outcome,
            result.errors
        );
        let path = result.errors.unwrap().path;
        assert!(
            path.position_m <= LIMITS.path.position_m
                && path.orientation_rad <= LIMITS.path.orientation_rad
        );
    }
}

#[test]
fn geometry_to_force_does_not_qualify_stalled_prefix() {
    let (samples, exit, _) = targets();
    let mut seed = warm_start();
    // Cross zero in one energy step before the force resolver sees a speed
    // below its 5 m/s floor on a later tick.
    seed.state.constants.friction = 100.0;
    let result = fit(&seed, GROUPS, &samples, &exit, &LIMITS).unwrap();
    assert!(
        matches!(result.outcome, Outcome::Stalled(_)),
        "{:?}",
        result.outcome
    );
    assert!(
        (1..170).contains(&result.end_tick),
        "end tick {}",
        result.end_tick
    );
    assert!(result.errors.is_none() && result.seed_errors.is_none());
    assert_eq!(text(&result.controls), text(&seed));
}
