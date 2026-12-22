#![cfg(feature = "motion")]

use kexedit_authoring::{DrivenArcError, resolve_driven_arc};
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
