//! From the repository root:
//! `cargo run --manifest-path src/authoring/rust/Cargo.toml --features motion --example distance`
use kexedit_authoring::{
    FileRevision, Lane, LaneDocument, SavedRide,
    distance::{self, Crossing},
    open_saved_ride, save_lane_document,
};
use kexedit_trajectory_kernel::publication::{Publication, Verdict};

fn ride() -> LaneDocument {
    let SavedRide::Shaped(document) = open_saved_ride(
        r#"{
        "kex":1,"version":5,"length":140,
        "initial":{"position":[0,0,0],"rotation":[0,0,0,1],"speed":10},
        "constants":{"g":10,"heartToCom":0,"mass":500,"friction":0,"drag":0},
        "initialLanes":{
            "pitch":{"quantity":"pitchRadPerSecond","value":0},
            "yaw":{"quantity":"yawRadPerSecond","value":0},
            "roll":{"quantity":"rollRadPerSecond","value":0}
        },"transitions":[],"energy":{"kind":"driven","target":10,"accel":0}
    }"#,
    )
    .unwrap() else {
        unreachable!()
    };
    document
}

fn reopen(document: &LaneDocument) -> Publication {
    let saved = save_lane_document(document, FileRevision::Stamped);
    let replay = open_saved_ride(&saved)
        .unwrap()
        .solve()
        .unwrap()
        .prefix
        .trajectory;
    assert!(matches!(replay.verdict, Verdict::Complete));
    replay
}

fn show(label: &str, document: &LaneDocument, scope: std::ops::Range<usize>, meters: f64) {
    let replay = reopen(document);
    let Crossing {
        end_tick,
        before_meters,
        end_meters,
        ..
    } = distance::crossing(&replay, scope, meters).unwrap();
    println!(
        "{label}: {meters} m bracketed by {before_meters:.4}..{end_meters:.4} m at ticks {}..{end_tick}; next rates {:?}",
        end_tick - 1,
        replay.inputs.get(end_tick).map(|input| input.omega)
    );
}

fn main() {
    let base = ride();
    let yaw = distance::driven_yaw(&base, 20..100, 4.95, 0.5, [0.0, 1.0]).unwrap();
    show("yaw ramp, then rate hold", &yaw.document, 20..100, 4.95);

    let mut slope = base.clone();
    slope.state.initial.rotation = [0.125_f64.sin(), 0.0, 0.0, 0.125_f64.cos()];
    let level = distance::level(&slope, 20..100, 4.95, [1.0, 1.0]).unwrap();
    show(
        "level, then zero pitch rate",
        &level.document,
        20..100,
        4.95,
    );

    let arc = distance::tapered_arc(&base, Lane::Yaw, 20..100, 4.95, -0.4, [1.0, 0.5]).unwrap();
    show("taper, then zero yaw rate", &arc.document, 20..100, 4.95);

    let mut accelerating = base;
    accelerating.energy = kexedit_authoring::Energy::Driven {
        target: 20.0,
        accel: 2.0,
    };
    let circle = distance::angular_over_distance(
        &accelerating,
        Lane::Yaw,
        20..100,
        5.4,
        |meters| meters / 5.0,
        0.0,
    )
    .unwrap();
    show(
        "constant curvature through crossing, then straight",
        &circle.document,
        20..100,
        5.4,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use distance::Error;
    use kexedit_authoring::{Energy, LaneSeed, Shape, Transition};

    fn near(actual: f64, expected: f64, tolerance: f64) {
        assert!(
            (actual - expected).abs() < tolerance,
            "{actual} vs {expected} (tol {tolerance})"
        );
    }

    #[test]
    fn analytic_distance_under_acceleration() {
        let mut base = ride();
        base.energy = Energy::Driven {
            target: 20.0,
            accel: 2.0,
        };
        let edit = distance::driven_yaw(&base, 20..100, 5.4, 0.5, [0.0, 1.0]).unwrap();
        let station = |t: f64| 10.0 * t + t * t;
        assert_eq!(edit.crossing.end_tick, 70);
        near(
            edit.crossing.before_meters,
            station(0.69) - station(0.2),
            1e-6,
        );
        near(edit.crossing.end_meters, station(0.7) - station(0.2), 1e-6);
        near(edit.crossing.overshoot_meters(), 0.05, 1e-6);
    }

    #[test]
    fn saved_yaw_level_and_taper() {
        let base = ride();
        let yaw = distance::driven_yaw(&base, 20..100, 4.95, 0.5, [0.0, 1.0]).unwrap();
        let replay = reopen(&yaw.document);
        let c = distance::crossing(&replay, 20..100, 4.95).unwrap();
        assert_eq!(c.end_tick, 70);
        near(c.before_meters, 4.9, 1e-6);
        near(c.end_meters, 5.0, 1e-6);
        assert!(replay.inputs[..20].iter().all(|s| s.omega == [0.0; 3]));
        let heading = |tick: usize| {
            let [_, y, _, w] = replay.rows[tick].rotation.map(f64::from);
            2.0 * y.atan2(w)
        };
        near(heading(70), 0.5, 1e-7);
        near(heading(95), 1.0, 1e-7);
        assert!(
            replay.inputs[70..]
                .iter()
                .all(|s| s.omega == [0.0, 2.0, 0.0])
        );
        // At 10 m/s the rate hold is a circle of radius 5 m.
        let [x, _, z] = replay.rows[95].position.map(f64::from);
        let [x0, _, z0] = replay.rows[70].position.map(f64::from);
        near(x - x0, 5.0 * (1.0_f64.cos() - 0.5_f64.cos()), 2e-6);
        near(z - z0, -5.0 * (1.0_f64.sin() - 0.5_f64.sin()), 2e-6);

        let mut slope = base.clone();
        slope.state.initial.rotation = [0.125_f64.sin(), 0.0, 0.0, 0.125_f64.cos()];
        let level = distance::level(&slope, 20..100, 4.95, [1.0, 1.0]).unwrap();
        let replay = reopen(&level.document);
        near(f64::from(replay.rows[70].rotation[0]), 0.0, 1e-7);
        near(
            f64::from(replay.rows[70].position[1]),
            f64::from(replay.rows[140].position[1]),
            2e-7,
        );
        assert!(replay.inputs[70..].iter().all(|s| s.omega == [0.0; 3]));

        let mut suffix = base.clone();
        suffix.transitions.extend([
            yaw_transition(30.0, 40.0),
            Transition {
                to: 0.0,
                ..yaw_transition(40.0, 60.0)
            },
            yaw_transition(100.0, 120.0),
        ]);
        let arc =
            distance::tapered_arc(&suffix, Lane::Yaw, 20..100, 4.95, -0.4, [1.0, 0.5]).unwrap();
        assert_eq!(arc.document.transitions.len(), 2);
        let before = reopen(&suffix);
        let replay = reopen(&arc.document);
        let [_, y, _, w] = replay.rows[70].rotation.map(f64::from);
        near(2.0 * y.atan2(w), -0.4, 1e-7);
        assert!(replay.inputs[25].omega[1].abs() > replay.inputs[64].omega[1].abs());
        for i in (0..20).chain(70..140) {
            assert_eq!(replay.inputs[i].omega, before.inputs[i].omega, "tick {i}");
        }
    }

    #[test]
    fn saved_custom_distance_profile_with_changing_speed() {
        let mut doc = ride();
        doc.energy = Energy::Driven {
            target: 20.0,
            accel: 2.0,
        };
        let edit =
            distance::angular_over_distance(&doc, Lane::Yaw, 20..100, 5.4, |s| 1.0 + 0.2 * s, 0.75)
                .unwrap();
        assert_eq!(edit.crossing.end_tick, 70);
        assert_eq!(edit.transitions.len(), 50);
        let replay = reopen(&edit.document);
        let [x0, _, z0] = replay.rows[20].position.map(f64::from);
        for tick in [21, 42, 69, 70] {
            let time = tick as f64 / 100.0;
            let s = 10.0 * time + time * time - 2.04;
            let angle = s / 5.0;
            let [x, _, z] = replay.rows[tick].position.map(f64::from);
            let [_, y, _, w] = replay.rows[tick].rotation.map(f64::from);
            near(2.0 * y.atan2(w), angle, 2e-7);
            near(x - x0, 5.0 * (angle.cos() - 1.0), 2e-6);
            near(z - z0, -5.0 * angle.sin(), 2e-6);
        }
        assert!(replay.inputs[69].omega[1] > replay.inputs[20].omega[1]);
        assert!(
            replay.inputs[70..]
                .iter()
                .all(|s| s.omega == [0.0, 0.75, 0.0])
        );
        let [_, y, _, w] = replay.rows[140].rotation.map(f64::from);
        near(2.0 * y.atan2(w), 0.2 * 5.45 + 0.75 * 0.7, 2e-7);
        assert!(matches!(
            distance::angular_over_distance(
                &doc,
                Lane::Yaw,
                20..100,
                5.4,
                |s| if s > 5.4 { f64::NAN } else { s },
                0.0
            ),
            Err(Error::NonFiniteControl)
        ));
    }

    #[test]
    fn crossing_at_ride_end_and_unrepresentable_angle() {
        let doc = ride();
        let edit =
            distance::angular_over_distance(&doc, Lane::Yaw, 139..140, 0.05, |s| 0.1 * s, 0.0)
                .unwrap();
        let replay = reopen(&edit.document);
        assert_eq!(edit.crossing.end_tick, replay.end_tick());
        let [_, y, _, w] = replay.rows[140].rotation.map(f64::from);
        near(2.0 * y.atan2(w), 0.01, 2e-7);
        show("final tick", &edit.document, 139..140, 0.05);
        assert!(matches!(
            distance::angular_over_distance(
                &doc,
                Lane::Yaw,
                139..140,
                0.05,
                |s| 0.1 * s,
                3.0 * 2.0_f64.powi(60)
            ),
            Err(Error::AngleMismatch { .. })
        ));
    }

    #[test]
    fn saved_force_hold_is_not_curvature_hold() {
        let mut doc = ride();
        doc.energy = Energy::Driven {
            target: 20.0,
            accel: 2.0,
        };
        doc.initial_lanes[0] = Some(LaneSeed {
            quantity: "normalG",
            value: 1.0,
        });
        doc.initial_lanes[1] = Some(LaneSeed {
            quantity: "lateralG",
            value: 0.0,
        });
        doc.transitions.push(Transition {
            lane: Lane::Yaw,
            quantity: "lateralG",
            start: 20.0,
            end: 70.0,
            to: -0.2,
            shape: Shape::Preset("smoothstep"),
        });
        let text = save_lane_document(&doc, FileRevision::Stamped);
        let saved = open_saved_ride(&text).unwrap();
        let replay = reopen(&doc);
        let end = distance::crossing(&replay, 20..100, 5.4).unwrap().end_tick;
        assert_eq!(end, 70);
        let mut curvature = Vec::new();
        for i in [end, 130] {
            assert!(matches!(saved.sample(i as i64).unwrap()[1],
                kexedit_authoring::SampledPrescription::Angular { quantity: "lateralG", value } if value == -0.2));
            // Flat, unbanked, zero-offset: yaw rate is transverse acceleration / speed.
            let time = i as f64 / 100.0;
            let v = 10.0 + 2.0 * time;
            near(replay.inputs[i].omega[1], 2.0 / v, 1e-12);
            curvature.push(replay.inputs[i].omega[1] / (v + 0.01));
        }
        assert!(curvature[1] < 0.85 * curvature[0]);
    }

    fn yaw_transition(start: f64, end: f64) -> Transition {
        Transition {
            lane: Lane::Yaw,
            quantity: "yawRadPerSecond",
            start,
            end,
            to: 0.2,
            shape: Shape::Preset("linear"),
        }
    }

    #[test]
    fn refusals_do_not_replace_the_original() {
        let base = ride();
        let yaw = |doc: &LaneDocument, scope, meters, profile| {
            distance::driven_yaw(doc, scope, meters, 0.5, profile)
        };
        assert!(matches!(
            yaw(&base, 20..60, 4.95, [0.0, 1.0]),
            Err(Error::NoCrossing)
        ));
        assert!(matches!(
            yaw(&base, 20..100, f64::NAN, [0.0, 1.0]),
            Err(Error::InvalidDistance)
        ));
        assert!(matches!(
            yaw(&base, 20..100, 4.95, [0.0, 2.0]),
            Err(Error::InvalidProfile)
        ));
        let mut doc = base.clone();
        doc.transitions.push(yaw_transition(10.0, 30.0));
        assert!(matches!(
            yaw(&doc, 20..100, 4.95, [0.0, 1.0]),
            Err(Error::StraddlingTransition)
        ));
        doc.transitions[0] = yaw_transition(60.0, 80.0);
        assert!(matches!(
            yaw(&doc, 20..100, 4.95, [0.0, 1.0]),
            Err(Error::StraddlingTransition)
        ));
        doc.transitions[0] = yaw_transition(100.0, 120.0);
        assert!(matches!(
            yaw(&doc, 20..100, 4.95, [0.0, 1.0]),
            Err(Error::WouldChangeFollowingTransition)
        ));
        assert_eq!(reopen(&doc).inputs[70].omega, [0.0; 3]);
        doc.initial_lanes[2].as_mut().unwrap().value = 0.1;
        assert!(matches!(
            yaw(&doc, 20..100, 4.95, [0.0, 1.0]),
            Err(Error::CoupledRotation)
        ));
        doc = base.clone();
        doc.state.initial.rotation = [0.0, 0.0, 0.1_f64.sin(), 0.1_f64.cos()];
        assert!(matches!(
            distance::level(&doc, 20..100, 4.95, [1.0, 1.0]),
            Err(Error::NotUpright)
        ));
        doc.energy = Energy::Free;
        assert!(matches!(
            yaw(&doc, 20..100, 4.95, [0.0, 1.0]),
            Err(Error::UnsupportedMotion)
        ));
        doc = base.clone();
        doc.length = u32::MAX as f64;
        assert!(matches!(
            yaw(&doc, 20..100, 4.95, [0.0, 1.0]),
            Err(Error::Solve(_))
        ));
    }
}
