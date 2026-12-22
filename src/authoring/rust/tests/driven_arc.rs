#![cfg(feature = "motion")]

use kexedit_authoring::{DrivenArcError, bake_driven_yaw_smoothstep, resolve_driven_arc};
use kexedit_trajectory_kernel::{
    State,
    motion::{Error, Source, evaluate_prefix},
    observation::at_tick,
    policy::{Constants, Energy, Intent, Shape},
    publication::{self, Publication, Verdict},
};

const RADIUS: f64 = 20.0;
const RATE: f64 = 100.0;
const INITIAL: State = State {
    position: [0.0; 3],
    rotation: [0.0, 0.0, 0.0, 1.0],
    speed: 10.0,
    distance: 0.0,
};
const CONSTANTS: Constants = Constants {
    g: 9.81,
    heart_to_com: 0.0,
    heart_to_rail: Some(-1.2),
    friction: 0.0,
    drag: 0.0,
    mass: 1.0,
};
const CURVATURE: [f64; 3] = [0.0, 1.0 / RADIUS, 0.0];

fn solve(intents: &[Intent]) -> Result<Publication, Error> {
    evaluate_prefix(Source {
        length: intents.len() as f64,
        intents,
        initial: INITIAL,
        rate: RATE,
        constants: CONSTANTS,
    })
    .map(|prefix| prefix.trajectory)
}

fn close(label: &str, actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{label}: {actual} vs {expected} (tolerance {tolerance})"
    );
}

#[test]
fn driven_arc_equal_distance() {
    // Analytic stations from s(t) = 10t + at²/2: both drives pass
    // 16 m and 24 m at these respective pairs of ticks.
    for (name, interior, ticks, target, acceleration) in [
        ("cruise", 160, 240, 10.0, 0.0),
        ("braking", 200, 400, 1.0, -2.0),
    ] {
        let intents = resolve_driven_arc(
            CURVATURE,
            INITIAL.speed,
            target,
            2.0,
            ticks,
            RATE,
            CONSTANTS,
        )
        .unwrap();
        let solved = solve(&intents).unwrap();
        assert!(matches!(solved.verdict, Verdict::Complete));
        assert_eq!(solved.end_tick(), ticks);
        for (tick, station) in [(interior, 16.0), (ticks, 24.0)] {
            let row = &solved.rows[tick];
            let theta = station / RADIUS;
            let position = [-RADIUS * (1.0 - theta.cos()), 0.0, -RADIUS * theta.sin()];
            let rotation = [0.0, (theta / 2.0).sin(), 0.0, (theta / 2.0).cos()];
            let label = |quantity| format!("{name} tick {tick} {quantity}");
            // Compare the published f32 rows directly, allowing packing error.
            close(&label("station"), row.distance.into(), station, 2e-6);
            close(
                &label("speed"),
                row.speed.into(),
                10.0 + acceleration * tick as f64 / RATE,
                1e-6,
            );
            for (actual, expected) in row.position.into_iter().zip(position) {
                close(&label("position"), actual.into(), expected, 2e-6);
            }
            for (actual, expected) in row.rotation.into_iter().zip(rotation) {
                close(&label("frame"), actual.into(), expected, 1e-7);
            }
        }

        for tick in 1..=ticks {
            let observed =
                at_tick(&solved.rows, &solved.verdict, CONSTANTS.g, tick as f64).unwrap();
            let speed = 10.0 + acceleration * tick as f64 / RATE;
            let midpoint_speed = speed - acceleration / (2.0 * RATE);
            let label = |quantity| format!("{name} tick {tick} {quantity}");
            // At an integer tick the published load uses end speed and the
            // ending interval's held rate, not an instantaneous curvature rate.
            close(
                &label("lateral g"),
                observed.lateral,
                -speed * midpoint_speed / (RADIUS * CONSTANTS.g),
                1e-7,
            );
            close(&label("normal g"), observed.normal, 1.0, 1e-7);
            close(
                &label("longitudinal g"),
                observed.longitudinal,
                acceleration / CONSTANTS.g,
                1e-7,
            );
            close(
                &label("instantaneous lateral g"),
                observed.lateral,
                -speed.powi(2) / (RADIUS * CONSTANTS.g),
                0.00051,
            );
        }
    }
}

const EXTENT: f64 = 5.0;
const CROSSING_TICK: usize = 53;

fn bake(scope: usize) -> Result<Vec<Intent>, DrivenArcError> {
    bake_driven_yaw_smoothstep(
        EXTENT,
        1.0 / RADIUS,
        10.0,
        (1.0, 2.0),
        scope,
        RATE,
        CONSTANTS,
    )
}

// Analytic braking and antiderivative of the spatial curvature. Beyond
// the spatial endpoint the reference moves along the endpoint tangent.
fn station(t: f64) -> f64 {
    t * (10.0 - t)
}

fn heading(s: f64) -> f64 {
    let u = (s / EXTENT).min(1.0);
    EXTENT / RADIUS * (u.powi(3) - 0.5 * u.powi(4))
}

#[test]
fn driven_profile_interior_extent_and_loads() {
    let intents = bake(54).unwrap();
    assert_eq!(intents.len(), CROSSING_TICK);
    let solved = solve(&intents).unwrap();
    assert!(matches!(solved.verdict, Verdict::Complete));
    let mut position = [0.0; 3];
    let mut max_pose_error: f64 = 0.0;
    let mut max_load_error: f64 = 0.0;
    let mut max_instant_error: f64 = 0.0;
    for tick in 1..=CROSSING_TICK {
        let t = tick as f64 / RATE;
        let s = station(t);
        let prev = station(t - 1.0 / RATE);
        let theta = heading(s);
        let row = &solved.rows[tick];
        close(
            &format!("station at tick {tick}"),
            row.distance.into(),
            s,
            3e-7,
        );
        let yaw = 2.0 * f64::from(row.rotation[1]).atan2(row.rotation[3].into());
        close(&format!("heading at tick {tick}"), yaw, theta, 2e-8);
        // Independent midpoint quadrature in space, ~1.6 mm panels. Split
        // exactly at 5 m so the entire remainder uses the endpoint tangent.
        for (from, to) in [(prev, s.min(EXTENT)), (s.min(EXTENT), s)] {
            let ds = (to - from) / 64.0;
            for j in 0..64 {
                let (sin, cos) = heading(from + (j as f64 + 0.5) * ds).sin_cos();
                position[0] -= ds * sin;
                position[2] -= ds * cos;
            }
        }
        for (actual, expected) in row.position.into_iter().zip(position) {
            let error = (f64::from(actual) - expected).abs();
            max_pose_error = max_pose_error.max(error);
            close(
                &format!("position at tick {tick}"),
                actual.into(),
                expected,
                5e-5,
            );
        }
        if tick == CROSSING_TICK {
            let endpoint_error = row
                .position
                .into_iter()
                .zip(position)
                .map(|(actual, expected)| (f64::from(actual) - expected).powi(2))
                .sum::<f64>()
                .sqrt();
            eprintln!(
                "crossing endpoint: {endpoint_error:.8} m, {:.9} rad error",
                (yaw - theta).abs()
            );
        }
        let observed = at_tick(&solved.rows, &solved.verdict, CONSTANTS.g, tick as f64).unwrap();
        let v = 10.0 - 2.0 * t;
        let expected = -v * RATE * (theta - heading(prev)) / CONSTANTS.g;
        max_load_error = max_load_error.max((observed.lateral - expected).abs());
        close(
            &format!("held lateral g at tick {tick}"),
            observed.lateral,
            expected,
            1e-7,
        );
        close("normal g", observed.normal, 1.0, 1e-7);
        close(
            "longitudinal g",
            observed.longitudinal,
            -2.0 / CONSTANTS.g,
            1e-7,
        );
        if tick < CROSSING_TICK {
            let u = s / EXTENT;
            let instantaneous = -v * v * u * u * (3.0 - 2.0 * u) / (RADIUS * CONSTANTS.g);
            max_instant_error = max_instant_error.max((observed.lateral - instantaneous).abs());
            close(
                &format!("instantaneous lateral g at tick {tick}"),
                observed.lateral,
                instantaneous,
                0.008,
            );
        }
    }
    close("remainder travel", station(0.53) - EXTENT, 0.0191, 1e-14);
    eprintln!(
        "profile maxima: {max_pose_error:.8} m/component, {max_load_error:.9} g held, {max_instant_error:.7} g vs instantaneous before crossing"
    );
}

#[test]
fn driven_profile_force_handoff() {
    let mut intents = bake(CROSSING_TICK).unwrap();
    let t = CROSSING_TICK as f64 / RATE;
    let theta = heading(EXTENT);
    let yaw = RATE * (theta - heading(station(t - 1.0 / RATE)));
    let handoff_load = -(10.0 - 2.0 * t) * yaw / CONSTANTS.g;
    intents.push(Intent {
        shape: Shape::Forces {
            normal: 1.0,
            lateral: handoff_load,
            roll: 0.0,
        },
        energy: Energy::Driven {
            target: 1.0,
            accel: 2.0,
        },
    });
    let solved = solve(&intents).unwrap();
    assert!(matches!(solved.verdict, Verdict::Complete));
    let next = CROSSING_TICK + 1;
    let observe = |tick| at_tick(&solved.rows, &solved.verdict, CONSTANTS.g, tick as f64).unwrap();
    close(
        "handoff incoming lateral g",
        observe(CROSSING_TICK).lateral,
        handoff_load,
        1e-7,
    );
    // Force inversion uses incoming speed; observation uses arrival speed.
    let end_speed = 10.0 - 2.0 * next as f64 / RATE;
    let end_load = -end_speed * yaw / CONSTANTS.g;
    close(
        "handoff outgoing lateral g",
        observe(next).lateral,
        end_load,
        1e-7,
    );
    close(
        "handoff resolved yaw rate",
        solved.inputs[CROSSING_TICK].omega[1],
        yaw,
        1e-12,
    );
    let end = &solved.rows[next];
    let end_heading = 2.0 * f64::from(end.rotation[1]).atan2(end.rotation[3].into());
    close("handoff heading", end_heading, theta + yaw / RATE, 2e-8);
    let ds = station(next as f64 / RATE) - station(t);
    let middle = theta + yaw / (2.0 * RATE);
    let half_turn = yaw / (2.0 * RATE);
    let chord = ds * half_turn.sin() / half_turn;
    let crossing = &solved.rows[CROSSING_TICK];
    close(
        "handoff displacement x",
        f64::from(end.position[0]) - f64::from(crossing.position[0]),
        -chord * middle.sin(),
        5e-7,
    );
    close(
        "handoff displacement z",
        f64::from(end.position[2]) - f64::from(crossing.position[2]),
        -chord * middle.cos(),
        5e-7,
    );
    eprintln!("force handoff: {handoff_load:.8} g incoming, {end_load:.8} g next arrival");
}

#[test]
fn driven_profile_v5_rate_encoding_and_handoff_blocker() {
    use kexedit_authoring::{parse_unique_json, read_lane_document, read_shaped_prescriptions};
    use serde_json::json;

    let intents = bake(CROSSING_TICK).unwrap();
    // With a fixed seed, one linear destination per tick is sufficient
    // to encode every rate at its tick center, without any shape controls.
    // This covers the timing syntax, not the supported lane combinations.
    let mut from = 0.0;
    let mut transitions = Vec::new();
    for (start, intent) in intents.iter().enumerate() {
        let Shape::Rates([_, yaw, _]) = intent.shape else {
            panic!("not timed rates")
        };
        let to = 2.0 * yaw - from;
        transitions.push(json!({
            "lane": "yaw", "quantity": "yawRadPerSecond", "start": start,
            "end": start + 1, "to": to, "shape": {"id": "linear", "params": null}
        }));
        from = to;
    }
    let mut fields = json!({
        "version": 5, "length": CROSSING_TICK,
        "initial": {"position": [0,0,0], "rotation": [0,0,0,1], "speed": 10},
        "constants": {"g": 9.81, "heartToCom": 0, "mass": 1, "friction": 0, "drag": 0},
        "initialLanes": {
            "pitch": {"quantity": "pitchRadPerSecond", "value": 0},
            "yaw": {"quantity": "yawRadPerSecond", "value": 0},
            "roll": {"quantity": "rollRadPerSecond", "value": 0}
        },
        "transitions": transitions,
        "energy": {"kind": "driven", "target": 1, "accel": 2}
    });
    let read = |fields: &serde_json::Value| {
        read_lane_document(&parse_unique_json(&fields.to_string()).unwrap())
    };
    let doc = read(&fields).expect("v5 accepts the timed rate parameter syntax");
    let Err(error) = read_shaped_prescriptions(&doc) else {
        panic!("v5 unexpectedly supports body rates");
    };
    assert!(error.contains("unsupported lane combination (pitchRadPerSecond, yawRadPerSecond, rollRadPerSecond, none)"), "{error}");

    fields["length"] = json!(CROSSING_TICK + 1);
    fields["transitions"].as_array_mut().unwrap().push(json!({
        "lane": "yaw", "quantity": "lateralG", "start": CROSSING_TICK,
        "end": CROSSING_TICK + 1, "to": -0.32072, "shape": {"id": "linear", "params": null}
    }));
    let error = String::from_utf16_lossy(read(&fields).unwrap_err().diagnostic());
    assert!(
        error.contains("unsupported handoff from yawRadPerSecond to lateralG"),
        "{error}"
    );
}

#[test]
fn driven_profile_refuses_scope_and_stall() {
    let Err(DrivenArcError::InsufficientScope { remaining_m }) = bake(CROSSING_TICK - 1) else {
        panic!("52 ticks must not cover 5 m");
    };
    close("missing scope", remaining_m, EXTENT - station(0.52), 1e-12);
    assert!(matches!(
        bake_driven_yaw_smoothstep(EXTENT, 1.0 / RADIUS, 0.02, (0.0, 2.0), 2, RATE, CONSTANTS),
        Err(DrivenArcError::NonForward { tick: 1 })
    ));
}

#[test]
fn legacy_geometry_still_refuses_braking() {
    assert!(matches!(
        solve(&[Intent {
            shape: Shape::Geometry(CURVATURE),
            energy: Energy::Driven {
                target: 1.0,
                accel: 2.0
            },
        }]),
        Err(Error::PolicyPrefix(publication::Error::Evaluation(
            kexedit_trajectory_kernel::policy::Error::GeometryCruise
        )))
    ));
}

#[test]
fn driven_arc_uses_capture_and_refuses_stationary_tail() {
    let captured = resolve_driven_arc(CURVATURE, 10.0, 9.99, 2.0, 1, RATE, CONSTANTS).unwrap();
    let solved = solve(&captured).unwrap();
    close("capture acceleration", solved.inputs[0].a, -1.0, 1e-10);
    close(
        "capture yaw rate",
        solved.inputs[0].omega[1],
        9.995 / RADIUS,
        1e-10,
    );
    assert!(matches!(
        resolve_driven_arc(CURVATURE, 0.02, 0.0, 2.0, 2, RATE, CONSTANTS),
        Err(DrivenArcError::NonForward { tick: 1 })
    ));
}

#[test]
fn driven_arc_refuses_reverse_and_invalid_inputs() {
    // Net travel is positive, but the train reverses before the tick ends.
    assert!(matches!(
        resolve_driven_arc(CURVATURE, 0.015, -1.0, 2.0, 1, RATE, CONSTANTS),
        Err(DrivenArcError::NonForward { tick: 0 })
    ));
    for (ticks, rate, accel, yaw) in [
        (0, RATE, 2.0, 0.05),
        (1, 0.0, 2.0, 0.05),
        (1, RATE, -2.0, 0.05),
        (1, RATE, 2.0, f64::NAN),
    ] {
        assert!(
            matches!(
                resolve_driven_arc([0.0, yaw, 0.0], 10.0, 1.0, accel, ticks, rate, CONSTANTS),
                Err(DrivenArcError::InvalidInput)
            ),
            "ticks={ticks}, rate={rate}, accel={accel}, yaw={yaw}"
        );
    }
}
