#![cfg(feature = "motion")]

use kexedit_authoring::{
    Energy, FileRevision, InitialState, Lane, LaneDocument, LaneSeed, RideConstants, RideState,
    SavedRide, Shape, Transition,
    geometry_to_force::{
        Exit, Handoff, Limits, Outcome, Pose, PoseError, RailError, RailFitSpec, RailPair,
        RailWeights, RateCosts, Sample, derive_seed, fit, fit_rails, fit_rails_joint, fit_timing,
        infer_spans, project_rail_pairs,
    },
    open_saved_ride, save_lane_document, solve_shaped_ride,
};
use kexedit_trajectory_kernel::{State, march, publication::Verdict};

mod defect {
    use kexedit_authoring::geometry_to_force::{
        defect::{Components, linearize},
        guide::SpeedTarget,
    };
    use kexedit_trajectory_kernel::{
        State, march,
        motion::{Source, evaluate_prefix},
        policy::{Constants, Energy, ForceQuantity, Intent, Lane, Refusal, Shape, Stop},
        publication::Verdict,
    };

    const CONSTANTS: Constants = Constants {
        g: 10.0,
        heart_to_com: 0.25,
        heart_to_rail: Some(-1.4),
        friction: 0.02,
        drag: 0.15,
        mass: 500.0,
    };
    const ENTRY: State = State {
        position: [2.0, 4.0, -1.0],
        rotation: [0.0, 0.0, 0.0, 1.0],
        speed: 10.0,
        distance: 0.0,
    };
    const DRIVE: Energy = Energy::Driven {
        target: 12.0,
        accel: 3.0,
    };
    const POLICY: [Energy; 8] = [
        DRIVE,
        DRIVE,
        DRIVE,
        Energy::Free,
        Energy::Free,
        Energy::Free,
        Energy::Free,
        Energy::Free,
    ];

    fn row(s: State) -> Components {
        let [x, y, z] = s.position;
        let [a, b, c, d] = s.rotation;
        [x, y, z, a, b, c, d, s.speed]
    }

    fn remarch(initial: State, controls: [[f64; 3]; 8]) -> Vec<State> {
        let intents = std::array::from_fn::<_, 8, _>(|i| {
            let [normal, lateral, roll] = controls[i];
            Intent {
                shape: Shape::Forces {
                    normal,
                    lateral,
                    roll,
                },
                energy: POLICY[i],
            }
        });
        let trace = evaluate_prefix(Source {
            length: 8.0,
            intents: &intents,
            initial,
            rate: 100.0,
            constants: CONSTANTS,
        })
        .unwrap()
        .trajectory;
        assert!(matches!(trace.verdict, Verdict::Complete));
        march(initial, &trace.inputs, 0.01).collect()
    }

    #[test]
    fn guide_speed_is_not_the_saved_replay_speed() {
        use kexedit_authoring::geometry_to_force::guide::{
            self, Key, Parameter, Problem, Variable, Weights,
        };
        let n = 100;
        let energy: Vec<_> = (0..n)
            .map(|i| if i < 20 { DRIVE } else { Energy::Free })
            .collect();
        let lane = |a, b, c| {
            vec![
                Key {
                    tick: 0.,
                    value: a,
                    skew: 1.,
                },
                Key {
                    tick: 35.,
                    value: b,
                    skew: 1.,
                },
                Key {
                    tick: 120.,
                    value: c,
                    skew: 1.,
                },
            ]
        };
        let known = [lane(1., 2., 1.4), lane(0., 0.15, 0.), lane(-0.3, 0.6, -0.1)];
        let saved = |controls| {
            let samples = guide::force_samples(controls, n).unwrap();
            let lanes = ["pitch", "yaw", "roll"]
                .into_iter()
                .zip(["normalG", "lateralG", "rollRadPerSecond"])
                .enumerate();
            let mut lanes: serde_json::Map<_,_> = lanes.map(|(i,(lane,quantity))| (lane.into(), serde_json::json!([{ "start":0,"end":n,"quantity":quantity,"values":samples.iter().map(|a|a[i]).collect::<Vec<_>>() }]))).collect();
            lanes.insert("speed".into(), serde_json::json!([
                {"start":0,"end":20,"quantity":"speedMps","values":vec![12.;20],"accelerationLimit":3.},
                {"start":20,"end":n,"quantity":"free"}
            ]));
            let doc = serde_json::json!({"kex":1,"version":6,"length":n,
                "initial":{"position":ENTRY.position,"rotation":ENTRY.rotation,"speed":ENTRY.speed},
                "constants":{"g":10.,"heartToCom":0.25,"heartToRail":-1.4,"friction":0.02,"drag":0.15,"mass":500.},
                "lanes":lanes
            });
            let solved = super::open_saved_ride(&doc.to_string())
                .unwrap()
                .solve()
                .unwrap();
            assert!(matches!(
                solved.prefix.trajectory.verdict,
                Verdict::Complete
            ));
            march(ENTRY, &solved.prefix.trajectory.inputs, 0.01).collect::<Vec<_>>()
        };
        let guide = saved(&known);
        let target = guide[n].speed;
        let rails: Vec<_> = (5..n)
            .step_by(5)
            .map(|i| {
                let s = guide[i];
                let [x, y, z, w] = s.rotation;
                let up = [
                    2. * (x * y - z * w),
                    1. - 2. * (x * x + z * z),
                    2. * (y * z + x * w),
                ];
                let right = [
                    1. - 2. * (y * y + z * z),
                    2. * (x * y + z * w),
                    2. * (x * z - y * w),
                ];
                super::RailPair {
                    left: std::array::from_fn(|k| s.position[k] - 1.4 * up[k] - 0.425 * right[k]),
                    right: std::array::from_fn(|k| s.position[k] - 1.4 * up[k] + 0.425 * right[k]),
                    tick_hint: i as f64,
                }
            })
            .collect();
        let problem = Problem {
            guide: &guide,
            energy: &energy,
            constants: CONSTANTS,
            rails: &rails,
            rail_offset: -1.4,
            radius_ticks: 4,
            launch_speed: None,
            exit_speed: SpeedTarget {
                mps: target,
                limit_mps: 1e-6,
            },
            exit_pose: None,
            weights: Weights {
                midpoint: 20.,
                axis: 20.,
                guide_position: 1.,
                guide_orientation: 12.,
                guide_speed: 2.,
            },
            guide_stride_ticks: 25,
            rate_costs: None,
        };
        let mut seed = known.clone();
        seed[0][1].value -= 0.3;
        let wrong = saved(&seed);
        assert!(
            (wrong[n].speed - target).abs() > 0.01,
            "an accurate guide must not qualify its seed"
        );
        let vars = [
            Variable {
                lane: 0,
                first: 1,
                last: 1,
                parameter: Parameter::Time,
                scale: 12.,
            },
            Variable {
                lane: 0,
                first: 1,
                last: 1,
                parameter: Parameter::Value,
                scale: 0.25,
            },
        ];
        let first = guide::correction(&problem, &guide, &seed, &vars, 10.).unwrap();
        assert!(first.max_defect > 1e-4);
        assert!(
            first.arrivals[n][7].abs() < 1e-10,
            "linear exit equality was not enforced"
        );
        for (term, changed) in [
            (
                "midpoint",
                Problem {
                    weights: Weights {
                        midpoint: 300.,
                        ..problem.weights
                    },
                    ..problem
                },
            ),
            (
                "axis",
                Problem {
                    weights: Weights {
                        axis: 300.,
                        ..problem.weights
                    },
                    ..problem
                },
            ),
            (
                "guide speed",
                Problem {
                    weights: Weights {
                        guide_speed: 300.,
                        ..problem.weights
                    },
                    ..problem
                },
            ),
            (
                "guide stride",
                Problem {
                    guide_stride_ticks: 4,
                    ..problem
                },
            ),
            (
                "rate",
                Problem {
                    rate_costs: Some(super::RateCosts {
                        scales: [1.; 3],
                        excess_weight: 10.,
                        change_weight: 50.,
                    }),
                    ..problem
                },
            ),
        ] {
            let other = guide::correction(&changed, &guide, &seed, &vars, 10.).unwrap();
            assert!(
                other
                    .variables
                    .iter()
                    .zip(&first.variables)
                    .any(|(a, b)| (a - b).abs() > 1e-4),
                "{term} did not change the correction"
            );
            assert!(
                other.arrivals[n][7].abs() < 1e-10,
                "{term} changed the equality"
            );
        }
        let result = guide::fit(&problem, &seed, &vars).unwrap();
        assert_eq!(result.controls[0][2].tick, 120.);
        assert_eq!(result.controls[0][2].value, known[0][2].value);
        let reopened = saved(&result.controls);
        assert!((reopened[n].speed - target).abs() < 1e-6);
        assert_eq!(row(result.arrivals[n]), row(reopened[n]));
        let full = Problem {
            launch_speed: Some((
                55,
                SpeedTarget {
                    mps: guide[55].speed,
                    limit_mps: 1e-6,
                },
            )),
            exit_pose: Some((
                super::Pose {
                    position: guide[n].position,
                    rotation: guide[n].rotation,
                },
                1e-5,
            )),
            ..problem
        };
        assert!((wrong[55].speed - guide[55].speed).abs() > 1e-6);
        let fitted = guide::fit(&full, &seed, &vars).unwrap();
        let replay = saved(&fitted.controls);
        assert!((replay[55].speed - guide[55].speed).abs() < 1e-6);
        for (actual, target) in row(replay[n]).into_iter().zip(row(guide[n])) {
            assert!((actual - target).abs() <= 1e-5);
        }
        for (changed, expected) in [
            (
                Problem {
                    exit_speed: SpeedTarget {
                        mps: target + 5e-6,
                        ..full.exit_speed
                    },
                    ..full
                },
                "speed",
            ),
            (
                Problem {
                    exit_pose: full.exit_pose.map(|(mut pose, limit)| {
                        pose.position[1] += 0.01;
                        (pose, limit)
                    }),
                    ..full
                },
                "pose",
            ),
        ] {
            let error = guide::fit(&changed, &seed, &vars).err().unwrap();
            assert!(
                matches!(
                    (&error, expected),
                    (guide::Failure::ExitSpeed { .. }, "speed")
                        | (guide::Failure::ExitPose { .. }, "pose")
                ),
                "expected terminal {expected} miss, got {error:?}"
            );
        }
        let launch_miss = Problem {
            launch_speed: Some((
                55,
                SpeedTarget {
                    mps: guide[55].speed + 0.01,
                    limit_mps: 1e-6,
                },
            )),
            ..full
        };
        let limited = vars.map(|v| Variable { scale: 1e-5, ..v });
        assert!(matches!(
            guide::fit(&launch_miss, &known, &limited),
            Err(guide::Failure::LaunchSpeed { tick: 55, .. })
        ));
        let drive_only = vec![DRIVE; n];
        let impossible = Problem {
            energy: &drive_only,
            exit_speed: SpeedTarget {
                mps: 30.0,
                ..problem.exit_speed
            },
            ..problem
        };
        assert!(
            matches!(
                guide::fit(&impossible, &seed, &vars),
                Err(guide::Failure::Singular)
            ),
            "shape controls cannot change a driven speed equality"
        );
        let free_only = vec![Energy::Free; n];
        let loss = Constants {
            friction: 1000.0,
            heart_to_rail: None,
            ..CONSTANTS
        };
        let stalls = Problem {
            energy: &free_only,
            constants: loss,
            ..problem
        };
        assert!(
            matches!(
                guide::replay(&stalls, &seed),
                Err(guide::Failure::Replay(Stop::Refused(Refusal {
                    tick: 0,
                    lane: Lane::Energy,
                    ..
                })))
            ),
            "a refused native replay must not qualify a guide"
        );
        for (actual, expected) in reopened.iter().zip(&guide) {
            assert!(
                actual
                    .position
                    .iter()
                    .zip(expected.position)
                    .all(|(a, b)| (a - b).abs() < 0.02)
            );
            assert!(
                actual
                    .rotation
                    .iter()
                    .zip(expected.rotation)
                    .all(|(a, b)| (a - b).abs() < 0.003)
            );
        }
    }

    #[test]
    fn guide_fixed_rows_respect_speed_and_pose_limits() {
        use kexedit_authoring::geometry_to_force::guide::{
            self, Key, Parameter, Problem, Variable, Weights,
        };
        let entry = State {
            position: [0.; 3],
            ..ENTRY
        };
        let energy = [DRIVE; 4];
        let keys = [1., 0., 0.].map(|value| {
            [0., 2., 4.]
                .map(|tick| Key {
                    tick,
                    value,
                    skew: 1.,
                })
                .to_vec()
        });
        let vars = [Variable {
            lane: 0,
            first: 1,
            last: 1,
            parameter: Parameter::Value,
            scale: 1.,
        }];
        let template = Problem {
            guide: &[entry],
            energy: &energy,
            constants: CONSTANTS,
            rails: &[],
            rail_offset: -1.4,
            radius_ticks: 4,
            launch_speed: None,
            exit_speed: SpeedTarget {
                mps: entry.speed,
                limit_mps: 1e-6,
            },
            exit_pose: None,
            weights: Weights {
                midpoint: 0.,
                axis: 0.,
                guide_position: 0.,
                guide_orientation: 0.,
                guide_speed: 0.,
            },
            guide_stride_ticks: 1,
            rate_costs: None,
        };
        let path = guide::replay(&template, &keys).unwrap();
        let end = path[4];
        assert_eq!(end.position[0], 0.);
        let pose = super::Pose {
            position: end.position,
            rotation: end.rotation,
        };
        let problem = Problem {
            guide: &path,
            exit_speed: SpeedTarget {
                mps: end.speed,
                ..template.exit_speed
            },
            ..template
        };
        let speed_miss = Problem {
            exit_speed: SpeedTarget {
                mps: end.speed + 5e-6,
                ..problem.exit_speed
            },
            ..problem
        };
        let with_pose = Problem {
            exit_pose: Some((pose, 1e-5)),
            ..speed_miss
        };
        let mut boundary = pose;
        boundary.position[0] = 1e-5;
        let at_boundary = Problem {
            exit_pose: Some((boundary, 1e-5)),
            ..problem
        };
        assert_eq!(
            (
                guide::fit(&speed_miss, &keys, &vars).is_ok(),
                guide::fit(&with_pose, &keys, &vars).is_ok(),
                guide::fit(&at_boundary, &keys, &vars).is_ok(),
            ),
            (false, false, true),
            "a 5e-6 fixed speed miss must fail with or without pose; an exact 1e-5 fixed pose miss must pass",
        );
    }

    #[test]
    fn defect_prediction_is_first_order_against_remarch() {
        let base = std::array::from_fn(|i| [1.4 - 0.08 * i as f64, 0.3, 0.6]);
        let guide = remarch(ENTRY, base);
        let mismatch = |scale: f64| {
            let force_delta = [0.9 * scale, -0.7 * scale, 0.5 * scale];
            let perturbed =
                std::array::from_fn(|i| std::array::from_fn(|j| base[i][j] + force_delta[j]));
            let mut correction = [
                0.2 * scale,
                -0.4 * scale,
                0.7 * scale,
                0.8 * scale,
                -0.3 * scale,
                0.5 * scale,
                0.0,
                1.5 * scale,
            ];
            let mut homogeneous = correction;
            let mut initial = ENTRY;
            initial.position = std::array::from_fn(|i| ENTRY.position[i] + correction[i]);
            let q = [correction[3], correction[4], correction[5], 1.0];
            let norm = q.iter().map(|v| v * v).sum::<f64>().sqrt();
            initial.rotation = q.map(|v| v / norm);
            initial.speed += correction[7];
            let actual = remarch(initial, perturbed);
            let mut max = [0.0_f64; 8];
            for i in 0..8 {
                // Half the control change lives in the nominal step defect,
                // the other half enters via its homogeneous force columns.
                let force = std::array::from_fn(|j| base[i][j] + 0.5 * force_delta[j]);
                let step = linearize(
                    guide[i],
                    guide[i + 1],
                    force,
                    POLICY[i],
                    100.0,
                    CONSTANTS,
                    i,
                )
                .unwrap();
                assert!(
                    step.defect[3].abs() > scale * 1e-4,
                    "missing guide defect at {i}"
                );
                let delta = force_delta.map(|d| 0.5 * d);
                correction = step.correct(correction, delta);
                homogeneous = step.propagate(homogeneous, delta);
                if i == 0 {
                    let radial = step.propagate([0., 0., 0., 0., 0., 0., 1., 0.], [0.; 3]);
                    assert_eq!(radial, [0.; 8], "incoming quaternion must be normalized");
                }
                for (j, (a, g)) in row(actual[i + 1])
                    .into_iter()
                    .zip(row(guide[i + 1]))
                    .enumerate()
                {
                    max[j] = max[j].max((correction[j] - (a - g)).abs());
                }
            }
            assert!(
                (correction[3] - homogeneous[3]).abs() > scale * 0.003,
                "defect must affect the accumulated result"
            );
            max
        };
        let coarse = mismatch(0.002);
        let fine = mismatch(0.001);
        eprintln!("coarse {coarse:?}; fine {fine:?}");
        let bounds = [8e-7, 6e-7, 1.5e-6, 6e-8, 3e-9, 8e-8, 7e-7, 2e-7];
        for (j, bound) in bounds.into_iter().enumerate() {
            assert!(
                fine[j] < bound && fine[j] < 0.30 * coarse[j],
                "component {j}: coarse {}, fine {}, bound {bound}",
                coarse[j],
                fine[j]
            );
        }
    }

    #[test]
    fn defect_preserves_native_base_and_probe_refusals() {
        let mut slow = ENTRY;
        slow.speed = 4.9;
        assert!(matches!(
            linearize(slow, ENTRY, [1., 0., 0.], DRIVE, 100.0, CONSTANTS, 7),
            Err(Stop::Refused(Refusal {
                tick: 7,
                lane: Lane::Forces(ForceQuantity::SpeedMagnitude),
                need: 5.,
                have: 4.9
            }))
        ));
        // The base sits at zero discriminant, so the positive Normal probe
        // cannot resolve even though the base and earlier probes can.
        assert!(
            matches!(linearize(ENTRY, ENTRY, [11., 0., 0.], DRIVE, 100.0, CONSTANTS, 8),
            Err(Stop::Refused(Refusal { tick: 8, lane: Lane::Forces(ForceQuantity::NormalDiscriminant), need: 0., have })) if have < 0.0)
        );
    }
}

#[test]
fn rail_projection_uses_offset_chord_and_raw_residuals() {
    let quarter = std::f64::consts::FRAC_1_SQRT_2;
    let path = [
        Pose {
            position: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
        },
        Pose {
            position: [0.0, 0.0, -4.0],
            rotation: [0.0, 0.0, quarter, quarter],
        },
    ];
    let pairs = [RailPair {
        left: [1.0, 0.0, -0.5],
        right: [1.0, 0.0, -2.5],
        tick_hint: 0.5,
    }];
    let result = project_rail_pairs(&path, -2.0, &pairs, 0).unwrap();
    let p = &result[0];
    assert_eq!(p.segment, 0);
    assert!((p.fraction - 0.5).abs() < 1e-14, "{p:?}");
    let d = 6.0_f64.sqrt();
    for (actual, expected) in [
        (p.tangent, [1.0 / d, 1.0 / d, -2.0 / d]),
        (p.midpoint_residual, [0.0, -1.0, -0.5]),
        (p.axis_residual, [0.5, 0.5, 1.0]),
    ] {
        for (a, e) in actual.into_iter().zip(expected) {
            assert!((a - e).abs() < 1e-14, "{actual:?} != {expected:?}");
        }
    }
}

#[test]
fn rail_projection_truncates_hints_and_clips_segment_and_fraction() {
    let path = [0.0, 2.0, 1.0, 0.0].map(|z| Pose {
        position: [0.0, 0.0, z],
        rotation: [0.0, 0.0, 0.0, 1.0],
    });
    let pair = |z, tick_hint| RailPair {
        left: [-1.0, 0.0, z],
        right: [1.0, 0.0, z],
        tick_hint,
    };
    let pairs = [
        pair(1.5, 2.75),
        pair(-1.0, -5.5),
        pair(-1.0, 9.0),
        pair(1.5, 0.9),
    ];
    let hits = |radius| {
        project_rail_pairs(&path, 0.0, &pairs, radius)
            .unwrap()
            .into_iter()
            .map(|p| (p.segment, p.fraction))
            .collect::<Vec<_>>()
    };
    assert_eq!(hits(0), [(2, 0.0), (0, 0.0), (2, 1.0), (0, 0.75)]);
    assert_eq!(hits(1)[0], (1, 0.5));
    assert_eq!(hits(9)[0], (0, 0.75)); // Tied global matches prefer the earlier chord.
    assert!(project_rail_pairs(&[path[0]; 2], 0.0, &pairs, 0).is_none());
}

fn rail_pair(state: State, tick: usize) -> RailPair {
    let [x, y, z, w] = state.rotation;
    let right = [
        1.0 - 2.0 * (y * y + z * z),
        2.0 * (x * y + z * w),
        2.0 * (x * z - y * w),
    ];
    let up = [
        2.0 * (x * y - z * w),
        1.0 - 2.0 * (x * x + z * z),
        2.0 * (y * z + x * w),
    ];
    let rail = |side: f64| {
        std::array::from_fn(|i| state.position[i] - 1.4 * up[i] + side * 0.425 * right[i])
    };
    RailPair {
        left: rail(-1.0),
        right: rail(1.0),
        tick_hint: (tick + 3) as f64,
    }
}

#[test]
fn rail_fit_follows_changed_measurements_without_qualifying_a_missed_exit() {
    let seed = fixture();
    let controls = |a: &[f64]| {
        let mut doc = seed.clone();
        doc.transitions[4].to = a[0];
        doc
    };
    let (guide, exit, _) = targets_from(&seed);
    let amplitude = seed.transitions[4].to;
    for (value, recovered) in [(amplitude, true), (amplitude + 0.5, false)] {
        let expected = replay(&controls(&[value]));
        let pairs: Vec<_> = (45..160)
            .step_by(8)
            .map(|t| rail_pair(expected[t], t))
            .collect();
        let result = fit_rails(
            &[amplitude],
            controls,
            &RailFitSpec {
                pairs: &pairs,
                heart_to_rail_m: -1.4,
                radius_ticks: 10,
                guide: &guide,
                exit: &exit,
                handoff: None,
                weights: RailWeights {
                    midpoint: 20.0,
                    axis: 20.0,
                    guide_position: 0.001,
                    guide_orientation: 0.001,
                    exit_position: 0.0,
                    exit_orientation: 0.0,
                    exit_speed: 0.0,
                },
                rate_costs: None,
                rail_limit: RailError {
                    midpoint_m: 1e-6,
                    axis: 1e-6,
                },
                exit_limit: LIMITS.exit,
                exit_speed_limit_mps: LIMITS.exit_speed_mps,
                iterations: 25,
            },
        )
        .unwrap();
        let actual = replay(&result.controls);
        let error = measure(&actual, &expected);
        assert!(
            error.position_m < 1e-6 && error.orientation_rad < 1e-6,
            "{error:?}"
        );
        let errors = result.errors.unwrap();
        assert!(
            errors.rails.midpoint_m < 1e-6 && errors.rails.axis < 1e-6,
            "{errors:?}"
        );
        if recovered {
            assert!(matches!(result.outcome, Outcome::Recovered));
        } else {
            assert!(result.seed_errors.unwrap().rails.midpoint_m > 0.01);
            assert!(errors.exit.position_m > LIMITS.exit.position_m);
            assert!(matches!(result.outcome, Outcome::OutsideTolerance));
        }
    }
}

#[test]
fn rail_joint_recovers_displaced_shared_boundaries_on_saved_remarch() {
    let mut expected = fixture();
    expected.transitions[2].end = expected.transitions[4].start;
    expected.transitions[6].start = expected.transitions[4].end;
    expected.transitions[3].start = expected.transitions[1].end;
    expected.transitions[5].start = expected.transitions[3].end;
    let (_, exit, reference) = targets_from(&expected);
    let pairs: Vec<_> = (5..166)
        .step_by(4)
        .map(|t| rail_pair(reference[t], t))
        .collect();
    let spec = RailFitSpec {
        pairs: &pairs,
        heart_to_rail_m: -1.4,
        radius_ticks: 10,
        guide: &[],
        exit: &exit,
        handoff: None,
        weights: RailWeights {
            midpoint: 20.0,
            axis: 20.0,
            guide_position: 0.0,
            guide_orientation: 0.0,
            exit_position: 10.0,
            exit_orientation: 10.0,
            exit_speed: 2.0,
        },
        rate_costs: None,
        rail_limit: RailError {
            midpoint_m: 0.0001,
            axis: 0.00002,
        },
        exit_limit: LIMITS.exit,
        exit_speed_limit_mps: LIMITS.exit_speed_mps,
        iterations: 80,
    };
    let controls = |a: &[f64]| {
        let mut doc = expected.clone();
        for ((left, right), tick) in [((2, 4), 67.0), ((4, 6), 85.0), ((3, 5), 62.0)] {
            doc.transitions[left].end = tick;
            doc.transitions[right].start = tick;
        }
        for (group, &value) in GROUPS.iter().zip(a) {
            for &i in *group {
                doc.transitions[i].to = value;
            }
        }
        doc
    };
    let amplitudes = [1.3, 0.23, 0.97, -1.1, 1.1];
    let fixed = fit_rails(&amplitudes, controls, &spec).unwrap();
    assert!(
        matches!(fixed.outcome, Outcome::OutsideTolerance),
        "{:?}",
        fixed.errors
    );
    assert!(fixed.errors.unwrap().rails.midpoint_m > 0.001);
    let sites = [(Lane::Roll, 67), (Lane::Roll, 85), (Lane::Yaw, 62)];
    let joint = fit_rails_joint(&amplitudes, controls, &sites, &spec).unwrap();
    assert!(
        matches!(joint.outcome, Outcome::Recovered),
        "{:?}",
        joint.errors
    );
    let error = measure(&replay(&joint.controls), &reference);
    assert!(
        error.position_m < 0.0001 && error.orientation_rad < 0.00005,
        "{error:?}"
    );
    for lane in [Lane::Pitch, Lane::Yaw, Lane::Roll] {
        let spans = |doc: &LaneDocument| {
            doc.transitions
                .iter()
                .filter(|s| s.lane == lane)
                .map(|s| (s.start, s.end, s.to))
                .collect::<Vec<_>>()
        };
        let actual = spans(&joint.controls);
        let target = spans(&expected);
        assert_eq!(actual.len(), target.len());
        for (&(start, end, value), &(s, e, v)) in actual.iter().zip(&target) {
            assert_eq!((start, end), (s, e), "{lane:?}");
            if v == 0.0 {
                assert_eq!(value, 0.0);
            }
        }
        if lane == Lane::Yaw {
            assert_eq!(actual[0].2, actual[2].2);
        }
    }
    assert!(fit_rails_joint(&amplitudes, controls, &[sites[0], sites[0]], &spec).is_err());
    assert!(fit_rails_joint(&amplitudes, controls, &[(Lane::Yaw, 101)], &spec).is_err());
}

#[test]
fn rail_joint_corrects_amplitude_for_a_rounded_boundary() {
    let layout = |amplitude: f64, tick: f64| {
        let mut doc = free_coast(20.0);
        doc.transitions = [(0.0, tick, amplitude), (tick, 18.0, 0.0)]
            .into_iter()
            .map(|(start, end, to)| Transition {
                lane: Lane::Roll,
                quantity: "rollRadPerSecond",
                start,
                end,
                to,
                shape: Shape::Preset("linear"),
            })
            .collect();
        doc
    };
    let (_, exit, target) = targets_from(&layout(1.0, 3.0));
    let pairs: Vec<_> = (2..4).map(|t| rail_pair(target[t], t)).collect();
    let spec = RailFitSpec {
        pairs: &pairs,
        heart_to_rail_m: -1.4,
        radius_ticks: 4,
        guide: &[],
        exit: &exit,
        handoff: None,
        weights: RailWeights {
            midpoint: 20.0,
            axis: 20.0,
            guide_position: 0.0,
            guide_orientation: 0.0,
            exit_position: 0.0,
            exit_orientation: 0.0,
            exit_speed: 0.0,
        },
        rate_costs: None,
        rail_limit: RailError {
            midpoint_m: 1e-9,
            axis: 1e-9,
        },
        exit_limit: LIMITS.exit,
        exit_speed_limit_mps: LIMITS.exit_speed_mps,
        iterations: 2,
    };
    let cost = |doc: &LaneDocument| {
        let path: Vec<_> = replay(doc).into_iter().map(pose).collect();
        project_rail_pairs(&path, spec.heart_to_rail_m, &pairs, spec.radius_ticks)
            .unwrap()
            .iter()
            .flat_map(|p| p.midpoint_residual.into_iter().chain(p.axis_residual))
            .map(|r| (20.0 * r).powi(2))
            .sum::<f64>()
    };
    // At this seed the joint timing step rounds back to tick 2. The rail
    // measurements distinguish a timing move with corrected amplitudes from
    // either an amplitude-only fit or a bare move to tick 3.
    let amplitude = 0.82;
    let seed = layout(amplitude, 2.0);
    let before = cost(&seed);
    let raw = cost(&layout(amplitude, 3.0));
    assert!(raw > before, "bare tick: {raw} <= seed: {before}");
    let result = fit_rails_joint(
        &[amplitude],
        |a| layout(a[0], 2.0),
        &[(Lane::Roll, 2)],
        &spec,
    )
    .unwrap();
    let [left, right] = result.controls.transitions.as_slice() else {
        panic!("changed spans")
    };
    let after = cost(&result.controls);
    assert_eq!(
        (left.end, right.start),
        (3.0, 3.0),
        "seed {before}, bare {raw}, fit {after}"
    );
    let fixed = fit_rails(&[amplitude], |a| layout(a[0], 2.0), &spec).unwrap();
    let fixed_cost = cost(&fixed.controls);
    assert!(
        after < fixed_cost && after < before,
        "fit {after}, fixed {fixed_cost}, seed {before}"
    );
}

#[test]
fn rail_rate_costs_cross_shared_edges_in_fixed_and_joint_fits() {
    let controls = |a: &[f64]| {
        let mut doc = free_coast(7.0);
        // The one-tick linear spans are sampled at their midpoints:
        // [a/2, a/2, .01, .015, .005, 0, 0].
        doc.transitions = [a[0], 0.0, 0.02, 0.01, 0.0]
            .into_iter()
            .enumerate()
            .map(|(i, to)| Transition {
                lane: Lane::Yaw,
                quantity: "lateralG",
                start: i as f64,
                end: (i + 1) as f64,
                to,
                shape: Shape::Preset("linear"),
            })
            .collect();
        doc
    };
    let amplitude = 0.08;
    let (_, mut exit, reference) = targets_from(&controls(&[amplitude]));
    exit.pose.position[0] += 1.0;
    let mut spec = RailFitSpec {
        handoff: None,
        pairs: &[rail_pair(reference[3], 3)],
        heart_to_rail_m: -1.4,
        radius_ticks: 10,
        guide: &[],
        exit: &exit,
        weights: RailWeights {
            midpoint: 1e-6,
            axis: 0.0,
            guide_position: 0.0,
            guide_orientation: 0.0,
            exit_position: 0.0,
            exit_orientation: 0.0,
            exit_speed: 0.0,
        },
        rate_costs: Some(RateCosts {
            scales: [10.0, 2.0, 5.9],
            excess_weight: 4.0,
            change_weight: 20.0,
        }),
        rail_limit: RailError {
            midpoint_m: 1.0,
            axis: 1.0,
        },
        exit_limit: PoseError {
            position_m: 1e-9,
            orientation_rad: 1e-9,
        },
        exit_speed_limit_mps: 1.0,
        iterations: 25,
    };
    // The only variable sample difference is d=.01-a/2, bracketed by
    // differences 0 and .005. The change cost minimizes d²+(.005-d)²
    // at d=.0025, inside the ±.02 excess dead zone. The shared edge cannot
    // move between its one-tick neighbors, so both paths have this minimum.
    for result in [
        fit_rails(&[amplitude], controls, &spec),
        fit_rails_joint(&[amplitude], controls, &[(Lane::Yaw, 1)], &spec),
    ] {
        let result = result.unwrap();
        let value = result.controls.transitions[0].to;
        assert!(
            (value - 0.015).abs() < 1e-6,
            "amplitude {value}, {:?}",
            result.outcome
        );
        assert!(matches!(result.outcome, Outcome::OutsideTolerance));
    }
    // With only excess, the optimizer must at least enter the dead zone.
    spec.rate_costs.as_mut().unwrap().change_weight = 0.0;
    for (seed, boundary) in [(0.08, 0.06), (-0.08, -0.02)] {
        let result = fit_rails(&[seed], controls, &spec).unwrap();
        let value = result.controls.transitions[0].to;
        // A forward secant can stop up to one probe step inside the hinge.
        assert!((value - boundary).abs() <= 1.1e-5, "amplitude {value}");
    }
}

#[test]
fn rail_handoff_competes_with_rails_and_survives_saved_timing() {
    use Lane::*;
    const TICK: usize = 67;
    let layout = |a: &[f64], edge: u32| {
        let mut doc = free_coast(170.0);
        doc.transitions = [
            (Pitch, 0, 23, a[0]),
            (Yaw, 4, 27, a[1]),
            (Roll, 9, edge, a[2]),
            (Yaw, 36, 55, 0.0),
            (Pitch, 42, 72, a[3]),
            (Roll, edge, 95, a[4]),
            (Yaw, 83, 101, a[5]),
            (Pitch, 88, 109, a[6]),
            (Roll, 115, 142, 0.0),
            (Pitch, 126, 155, a[7]),
            (Yaw, 127, 159, a[8]),
        ]
        .into_iter()
        .map(|(lane, start, end, to)| Transition {
            lane,
            quantity: doc.initial_lanes[lane as usize].as_ref().unwrap().quantity,
            start: start.into(),
            end: end.into(),
            to,
            shape: Shape::Preset("smoothstep"),
        })
        .collect();
        doc
    };
    let truth = [1.65, 0.29, 1.18, 0.92, -1.42, 0.29, 1.33, 0.95, -0.18];
    let seed = [1.64, 0.30, 1.17, 0.93, -1.41, 0.28, 1.34, 0.96, -0.17];
    let (_, mut exit, reference) = targets_from(&layout(&truth, 60));
    // The opposite quaternion represents exactly the same terminal orientation.
    exit.pose.rotation = exit.pose.rotation.map(|v| -v);
    let mut competing = truth;
    competing[3] += 0.005;
    let competing = replay(&layout(&competing, 60));
    let pairs: Vec<_> = (5..166)
        .step_by(4)
        .map(|t| rail_pair(competing[t], t))
        .collect();
    let mut spec = RailFitSpec {
        pairs: &pairs,
        heart_to_rail_m: -1.4,
        radius_ticks: 10,
        guide: &[],
        exit: &exit,
        handoff: None,
        weights: RailWeights {
            midpoint: 20.0,
            axis: 20.0,
            guide_position: 0.0,
            guide_orientation: 0.0,
            exit_position: 0.0,
            exit_orientation: 0.0,
            exit_speed: 0.0,
        },
        rate_costs: None,
        rail_limit: RailError {
            midpoint_m: 0.020,
            axis: 0.004,
        },
        exit_limit: PoseError {
            position_m: 1e-5,
            orientation_rad: 1e-5,
        },
        exit_speed_limit_mps: 1e-5,
        iterations: 40,
    };
    let errors = |doc: &LaneDocument| {
        let actual = replay(doc);
        let end = actual.last().unwrap();
        let target = reference.last().unwrap();
        let max = |a: &[f64], b: &[f64]| {
            a.iter()
                .zip(b)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f64::max)
        };
        let opposite = target.rotation.map(|v| -v);
        [
            (actual[TICK].speed - reference[TICK].speed).abs(),
            max(&end.position, &target.position),
            max(&end.rotation, &target.rotation).min(max(&end.rotation, &opposite)),
            (end.speed - target.speed).abs(),
        ]
    };
    let sites = [(Roll, 59)];
    let soft = fit_rails_joint(&seed, |a| layout(a, 59), &sites, &spec).unwrap();
    let soft_errors = errors(&soft.controls);
    eprintln!("soft: {soft_errors:?}, {:?}", soft.errors);
    assert!(matches!(soft.outcome, Outcome::OutsideTolerance));
    assert!(soft_errors[0] > 1e-6 && soft_errors[1..].iter().all(|&e| e > 1e-5));
    let soft_rails = soft.errors.unwrap().rails;
    assert!(soft_rails.midpoint_m < 1e-6 && soft_rails.axis < 1e-6);
    spec.handoff = Some(Handoff {
        tick: TICK,
        speed_mps: reference[TICK].speed,
        speed_limit_mps: 1e-6,
    });
    // One joint iteration and one reserved amplitude iteration: a later
    // restoration must not hide a soft-only solve at the proposed integer edge.
    spec.iterations = 2;
    let joint = fit_rails_joint(&seed, |a| layout(a, 59), &sites, &spec).unwrap();
    spec.iterations = 40;
    let fixed = fit_rails(&seed, |a| layout(a, 60), &spec).unwrap();
    for (name, result) in [("joint", &joint), ("fixed", &fixed)] {
        let actual = errors(&result.controls);
        eprintln!(
            "{name}: {actual:?}, {:?}, {:?}, iterations {}",
            result.outcome, result.errors, result.iterations
        );
        assert!(
            matches!(result.outcome, Outcome::Recovered),
            "{:?}",
            result.errors
        );
        assert!(
            actual[0] < 1e-6 && actual[1..].iter().all(|&e| e <= 1e-5),
            "{actual:?}"
        );
    }
    let rolls: Vec<_> = joint
        .controls
        .transitions
        .iter()
        .filter(|s| s.lane == Roll)
        .collect();
    assert_eq!((rolls[0].end, rolls[1].start), (60.0, 60.0));
    assert_eq!(rolls[2].to, 0.0);

    // Exact handoffs do not waive the independently supplied rail limit.
    spec.rail_limit.midpoint_m = 1e-4;
    let rail_miss = fit_rails(&[], |_| layout(&truth, 60), &spec).unwrap();
    assert!(matches!(rail_miss.outcome, Outcome::OutsideTolerance));
    spec.rail_limit.midpoint_m = 0.020;

    // Make the speed demand incompatible with the controls: only a late
    // pitch can move, so the earlier speed row has no sensitivity.
    spec.handoff.as_mut().unwrap().speed_mps += 1.0;
    let impossible = fit_rails(
        &[truth[7]],
        |a| {
            let mut values = truth;
            values[7] = a[0];
            layout(&values, 60)
        },
        &spec,
    )
    .unwrap();
    assert!(matches!(impossible.outcome, Outcome::MissedHandoff));
    assert_eq!(impossible.end_tick, 170);
    assert!(impossible.errors.unwrap().interior_speed_mps.unwrap() > 0.99);
    let stalled = fit_rails(
        &truth,
        |a| {
            let mut doc = layout(a, 60);
            doc.state.constants.friction = 100.0;
            doc
        },
        &spec,
    )
    .unwrap();
    assert!(matches!(stalled.outcome, Outcome::Stalled(_)));
    assert!(stalled.end_tick < 170 && stalled.errors.is_none());
}

#[test]
fn rail_handoff_refits_exit_with_fixed_interior_speed_within_bound() {
    const TICK: usize = 40;
    let seed = fixture();
    let amplitude = seed.transitions[4].to;
    let controls = |a: &[f64]| {
        let mut doc = seed.clone();
        doc.transitions[4].to = a[0]; // Starts at tick 59, after the interior arrival.
        doc
    };
    let (_, exit, reference) = targets_from(&seed);
    let pairs: Vec<_> = (5..166)
        .step_by(4)
        .map(|t| rail_pair(reference[t], t))
        .collect();
    let mut spec = RailFitSpec {
        pairs: &pairs,
        heart_to_rail_m: -1.4,
        radius_ticks: 10,
        guide: &[],
        exit: &exit,
        handoff: Some(Handoff {
            tick: TICK,
            speed_mps: reference[TICK].speed + 5e-7,
            speed_limit_mps: 1e-6,
        }),
        weights: RailWeights {
            midpoint: 20.0,
            axis: 20.0,
            guide_position: 0.0,
            guide_orientation: 0.0,
            exit_position: 0.0,
            exit_orientation: 0.0,
            exit_speed: 0.0,
        },
        rate_costs: None,
        rail_limit: RailError {
            midpoint_m: 1e-5,
            axis: 1e-5,
        },
        exit_limit: PoseError {
            position_m: 1e-5,
            orientation_rad: 1e-5,
        },
        exit_speed_limit_mps: 1e-5,
        iterations: 25,
    };
    let result = fit_rails(&[amplitude + 0.1], controls, &spec).unwrap();
    assert!(result.seed_errors.unwrap().exit.position_m > 1e-3);
    assert!(
        matches!(result.outcome, Outcome::Recovered),
        "{:?}",
        result.errors
    );
    let actual = replay(&result.controls);
    let speed_error = (actual[TICK].speed - spec.handoff.as_ref().unwrap().speed_mps).abs();
    let exit_error = measure(&actual[170..], &reference[170..]);
    let exit_speed_error = (actual[170].speed - exit.speed_mps).abs();
    eprintln!(
        "fixed interior: {speed_error:.3e} m/s; exit {exit_error:?}, {exit_speed_error:.3e} m/s"
    );
    assert!((4.9e-7..5.1e-7).contains(&speed_error));
    assert!(
        exit_error.position_m <= 1e-5
            && exit_error.orientation_rad <= 1e-5
            && exit_speed_error <= 1e-5
    );

    spec.handoff.as_mut().unwrap().speed_mps = reference[TICK].speed + 1.5e-6;
    let missed = fit_rails(&[amplitude + 0.1], controls, &spec).unwrap();
    assert!(matches!(missed.outcome, Outcome::MissedHandoff));
    let errors = missed.errors.unwrap();
    assert!(errors.interior_speed_mps.unwrap() > 1e-6);
    assert!(errors.exit.position_m <= 1e-5);
    assert_eq!(missed.end_tick, 170);

    // Component-wise tolerances would accept these offsets, but their norm
    // exceeds the pose bound. No amplitude is free to correct this exit.
    let mut offset_exit = Exit {
        pose: exit.pose,
        speed_mps: exit.speed_mps,
    };
    offset_exit.pose.position[0] += 8e-6;
    offset_exit.pose.position[1] += 8e-6;
    spec.exit = &offset_exit;
    spec.handoff.as_mut().unwrap().speed_mps = reference[TICK].speed;
    let missed = fit_rails(&[0.0], |_| seed.clone(), &spec).unwrap();
    assert!(matches!(missed.outcome, Outcome::MissedHandoff));
    assert!(missed.errors.unwrap().exit.position_m > 1e-5);

    // Likewise, two ~8 µrad rotation components exceed a 10 µrad angle.
    let [x, y, z, w] = exit.pose.rotation;
    let a = 4e-6;
    let b = (1.0_f64 - 2.0 * a * a).sqrt();
    let rotated_exit = Exit {
        pose: Pose {
            position: exit.pose.position,
            rotation: [
                b * x + a * (w - z),
                b * y + a * (w + z),
                b * z + a * (x - y),
                b * w - a * (x + y),
            ],
        },
        speed_mps: exit.speed_mps,
    };
    spec.exit = &rotated_exit;
    let missed = fit_rails(&[0.0], |_| seed.clone(), &spec).unwrap();
    assert!(matches!(missed.outcome, Outcome::MissedHandoff));
    assert!(missed.errors.unwrap().exit.orientation_rad > 1e-5);
}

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
    layout_with_reversal(59, 95)
}

fn free_coast(length: f64) -> LaneDocument {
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
        length,
        initial_lanes: [
            Some(LaneSeed {
                quantity: "normalG",
                value: 0.7,
            }),
            Some(LaneSeed {
                quantity: "lateralG",
                value: 0.0,
            }),
            Some(LaneSeed {
                quantity: "rollRadPerSecond",
                value: 0.0,
            }),
            None,
        ],
        transitions: Vec::new(),
        energy: Energy::Free,
        style: None,
        extensions: None,
    }
}

fn layout_with_reversal(start: u32, end: u32) -> LaneDocument {
    use Lane::*;
    let mut doc = free_coast(170.0);
    doc.transitions = [
        (Pitch, 0, 28, 1.65),
        (Yaw, 4, 27, 0.29),
        (Roll, 9, 32, 1.18),
        (Yaw, 36, 55, 0.0),
        (Roll, start, end, -1.42),
        (Yaw, 88, 101, 0.29),
        (Roll, 115, 142, 0.0),
        (Pitch, 126, 155, 0.95),
        (Yaw, 145, 159, 0.0),
    ]
    .into_iter()
    .map(|(lane, start, end, to)| Transition {
        lane,
        quantity: doc.initial_lanes[lane as usize].as_ref().unwrap().quantity,
        start: start as f64,
        end: end as f64,
        to,
        shape: Shape::Preset("smoothstep"),
    })
    .collect();
    doc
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
    targets_from(&fixture())
}

fn targets_from(document: &LaneDocument) -> (Vec<Sample>, Exit, Vec<State>) {
    let reference = replay(document);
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

#[test]
fn timing_recovers_bank_reversal_on_saved_remarch() {
    // Same spans, including the holds and fixed zero destinations. Only the
    // observed geometry and exit expose the timing of the reversal.
    let (samples, exit, reference) = targets();
    let mut layout = layout_with_reversal(63, 92);
    let reversal = 4;
    let radius = 4;
    for &i in GROUPS.iter().flat_map(|g| g.iter()) {
        layout.transitions[i].to = 0.0;
    }
    let start = std::time::Instant::now();
    let seed = derive_seed(&layout, GROUPS, &samples).unwrap();
    let baseline = fit(&seed, GROUPS, &samples, &exit, &LIMITS).unwrap();
    assert!(matches!(baseline.outcome, Outcome::OutsideTolerance));
    let (path, at_exit, speed) = saved_errors(&baseline.controls, &exit, &reference);
    eprintln!(
        "amplitude only ({:?}): path {path:?}, exit {at_exit:?}, exit speed {speed:e} m/s",
        start.elapsed()
    );
    assert!(
        path.position_m > LIMITS.path.position_m
            || path.orientation_rad > LIMITS.path.orientation_rad
            || at_exit.position_m > LIMITS.exit.position_m
            || at_exit.orientation_rad > LIMITS.exit.orientation_rad
            || speed > LIMITS.exit_speed_mps,
        "amplitude-only saved replay unexpectedly fits"
    );

    let start = std::time::Instant::now();
    let result = fit_timing(&layout, GROUPS, reversal, radius, &samples, &exit, &LIMITS).unwrap();
    let elapsed = start.elapsed();
    assert!(
        matches!(result.outcome, Outcome::Recovered),
        "{:?}: {:?}",
        result.outcome,
        result.errors
    );
    assert_eq!(result.end_tick, 170);
    let mut restored = result.controls.clone();
    let span = &mut restored.transitions[reversal];
    let original = &layout.transitions[reversal];
    let ticks = (span.start, span.end);
    for (tick, original) in [(span.start, original.start), (span.end, original.end)] {
        assert_eq!(tick.fract(), 0.0);
        assert!((tick - original).abs() <= radius as f64);
    }
    (span.start, span.end) = (original.start, original.end);
    assert_only_groups_changed(&restored, &layout);

    let (path, at_exit, speed) = saved_errors(&result.controls, &exit, &reference);
    eprintln!(
        "timing ({elapsed:?}), ticks {ticks:?}: path {path:?}, exit {at_exit:?}, exit speed {speed:e} m/s"
    );
    assert!(
        path.position_m <= LIMITS.path.position_m
            && path.orientation_rad <= LIMITS.path.orientation_rad,
        "path: {path:?}"
    );
    assert!(
        at_exit.position_m <= LIMITS.exit.position_m
            && at_exit.orientation_rad <= LIMITS.exit.orientation_rad
            && speed <= LIMITS.exit_speed_mps,
        "exit: {at_exit:?}, speed error {speed}"
    );
}

#[test]
fn timing_returns_canonical_order_across_lanes_and_at_equal_starts() {
    for (yaw_start, seed_start, radius, seed_roll, recovered_roll, groups) in [
        (
            60.0,
            63,
            4,
            5,
            4,
            &[&[0][..], &[1, 4], &[2], &[5], &[7]][..],
        ),
        (59.0, 58, 1, 4, 5, GROUPS),
    ] {
        let mut target = fixture();
        target.transitions[5].start = yaw_start;
        let (samples, exit, reference) = targets_from(&target);
        let mut layout = layout_with_reversal(seed_start, 95);
        layout.transitions[5].start = yaw_start;
        if seed_roll == 5 {
            layout.transitions.swap(4, 5);
        }
        for &i in groups.iter().flat_map(|g| g.iter()) {
            layout.transitions[i].to = 0.0;
        }
        let result =
            fit_timing(&layout, groups, seed_roll, radius, &samples, &exit, &LIMITS).unwrap();
        assert!(
            matches!(result.outcome, Outcome::Recovered),
            "{:?}",
            result.errors
        );
        let serialized = text(&result.controls);
        let SavedRide::Shaped(reopened) = open_saved_ride(&serialized).unwrap() else {
            panic!("expected v5");
        };
        assert_eq!(reopened.transitions[recovered_roll].lane, Lane::Roll);
        let roll_start = reopened.transitions[recovered_roll].start;
        if recovered_roll == 4 {
            assert!(roll_start < yaw_start, "the Roll start must cross Yaw");
        } else {
            assert_eq!(roll_start, yaw_start, "the starts must tie");
        }
        assert!(
            serialized == text(&reopened),
            "yaw start {yaw_start}: reopening changed transition indices"
        );

        // Restore the fixture's identity order before checking the allowed edits.
        let mut restored = result.controls.clone();
        if recovered_roll == 5 {
            restored.transitions.swap(4, 5);
        }
        restored.transitions[4].start = seed_start as f64;
        restored.transitions[4].end = 95.0;
        let mut original = layout;
        if seed_roll == 5 {
            original.transitions.swap(4, 5);
        }
        assert_only_groups_changed(&restored, &original);
        let (path, at_exit, speed) = saved_errors(&reopened, &exit, &reference);
        eprintln!(
            "roll {roll_start}, yaw {yaw_start}: path {path:?}, exit {at_exit:?}, exit speed {speed:e} m/s"
        );
        assert!(
            path.position_m <= LIMITS.path.position_m
                && path.orientation_rad <= LIMITS.path.orientation_rad,
            "path: {path:?}"
        );
        assert!(
            at_exit.position_m <= LIMITS.exit.position_m
                && at_exit.orientation_rad <= LIMITS.exit.orientation_rad
                && speed <= LIMITS.exit_speed_mps,
            "exit: {at_exit:?}, speed error {speed}"
        );
    }
}

#[test]
fn timing_cannot_qualify_stalls_at_lane_neighbor() {
    let (samples, exit, _) = targets();
    // This one-tick span meets its predecessor. The search window contains
    // both overlaps and nonpositive durations; every legal march stalls.
    let mut layout = layout_with_reversal(32, 33);
    layout.state.constants.friction = 100.0;
    let result = fit_timing(&layout, GROUPS, 4, 2, &samples, &exit, &LIMITS).unwrap();
    assert!(
        matches!(result.outcome, Outcome::Stalled(_)),
        "{:?}",
        result.outcome
    );
    assert!(result.end_tick < 170);
    assert!(result.errors.is_none());
    assert_only_groups_changed(&result.controls, &layout);
}

fn saved_errors(
    doc: &LaneDocument,
    exit: &Exit,
    reference: &[State],
) -> (PoseError, PoseError, f64) {
    let actual = replay(doc);
    let last = reference.len() - 1;
    (
        measure(&actual, reference),
        measure(&actual[last..], &reference[last..]),
        (actual[last].speed - exit.speed_mps).abs(),
    )
}

#[test]
fn segmentation_recovers_and_prunes_saved_free_coast() {
    let holds = free_coast(125.0);
    let mut target = holds.clone();
    target.transitions = [
        (Lane::Pitch, 0., 43., 1.35),
        (Lane::Roll, 0., 30., 0.9),
        (Lane::Yaw, 0., 64., 0.24),
        (Lane::Roll, 52., 89., -0.8),
    ]
    .into_iter()
    .map(|(lane, start, end, to)| Transition {
        lane,
        quantity: holds.initial_lanes[lane as usize]
            .as_ref()
            .unwrap()
            .quantity,
        start,
        end,
        to,
        shape: Shape::Preset("linear"),
    })
    .collect();
    let (samples, exit, reference) = targets_from(&target);
    let limits = Limits {
        path: PoseError {
            position_m: 0.012,
            orientation_rad: 0.012,
        },
        exit: PoseError {
            position_m: 0.004,
            orientation_rad: 0.003,
        },
        exit_speed_mps: 0.003,
        iterations: 12,
    };
    let qualifies = |(path, handoff, speed): (PoseError, PoseError, f64)| {
        path.position_m <= limits.path.position_m
            && path.orientation_rad <= limits.path.orientation_rad
            && handoff.position_m <= limits.exit.position_m
            && handoff.orientation_rad <= limits.exit.orientation_rad
            && speed <= limits.exit_speed_mps
    };
    let baseline = saved_errors(&holds, &exit, &reference);
    eprintln!("holds: {baseline:?}");
    assert!(!qualifies(baseline));

    let exhausted = infer_spans(&holds, &samples, &exit, &limits, 1).unwrap();
    let exhausted_saved = saved_errors(&exhausted.fit.controls, &exit, &reference);
    eprintln!("exhausted after one split: {exhausted_saved:?}");
    assert!(matches!(exhausted.fit.outcome, Outcome::OutsideTolerance));
    assert_eq!((exhausted.splits, exhausted.removal_trials), (1, 0));
    assert!(!qualifies(exhausted_saved));

    let start = std::time::Instant::now();
    let result = infer_spans(&holds, &samples, &exit, &limits, 20).unwrap();
    let controls = &result.fit.controls;
    let count = controls.transitions.len();
    eprintln!(
        "{:?}: {:?}, {} splits, {} removal trials, {count} retained, {:?}",
        result.fit.outcome,
        result.fit.errors,
        result.splits,
        result.removal_trials,
        start.elapsed()
    );
    assert!(
        matches!(result.fit.outcome, Outcome::Recovered),
        "{:?}",
        result.fit.errors
    );
    assert!(count <= 8, "{count} transitions for 125 observations");
    let mut unchanged = controls.clone();
    unchanged.transitions.clear();
    assert_eq!(
        text(&unchanged),
        text(&holds),
        "inference changed the input policy or entry"
    );
    let saved = saved_errors(controls, &exit, &reference);
    eprintln!("inferred saved: {saved:?}");
    assert!(qualifies(saved));
    assert!(count < result.splits, "no refitted removal qualified");
    let seed = result.fit.seed_errors.unwrap();
    eprintln!("accepted removal before forward refit: {seed:?}");
    assert!(
        !qualifies((seed.path, seed.exit, seed.exit_speed_mps)),
        "removal did not need forward refitting"
    );
    assert!(result.fit.iterations > 0);

    // Check a rejected deletion independently: Yaw has a sole transition, so
    // deletion leaves a hold and the fit is free to adjust every remaining lane.
    let mut fewer = controls.clone();
    fewer.transitions.retain(|span| span.lane != Lane::Yaw);
    assert_eq!(fewer.transitions.len() + 1, count);
    let indices: Vec<_> = (0..fewer.transitions.len()).collect();
    let groups: Vec<_> = indices.iter().map(std::slice::from_ref).collect();
    let seed = derive_seed(&fewer, &groups, &samples).unwrap();
    let rejected = fit(&seed, &groups, &samples, &exit, &limits).unwrap();
    let rejected_saved = saved_errors(&rejected.controls, &exit, &reference);
    eprintln!("rejected Yaw removal after refit: {rejected_saved:?}");
    assert!(matches!(rejected.outcome, Outcome::OutsideTolerance));
    assert!(!qualifies(rejected_saved));
    assert!(
        result.removal_trials >= count + 1,
        "did not probe the final layout"
    );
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
