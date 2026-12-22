#![cfg(feature = "motion")]

use kexedit_authoring::{DrivenArcError, resolve_driven_arc};
use kexedit_trajectory_kernel::{
    State, march,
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
    // Analytic longitudinal solution: 10*2.4 == 10*4 - 4² == 24 m.
    let theta: f64 = 24.0 / RADIUS;
    let position = [-RADIUS * (1.0 - theta.cos()), 0.0, -RADIUS * theta.sin()];
    let rotation = [0.0, (theta / 2.0).sin(), 0.0, (theta / 2.0).cos()];
    for (name, ticks, target, acceleration) in
        [("cruise", 240, 10.0, 0.0), ("braking", 400, 1.0, -2.0)]
    {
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
        let end = march(INITIAL, &solved.inputs, 1.0 / RATE).last().unwrap();
        close(name, end.distance, 24.0, 1e-10);
        close(
            name,
            end.speed,
            10.0 + acceleration * ticks as f64 / RATE,
            1e-10,
        );
        for (actual, expected) in end.position.into_iter().zip(position) {
            close(
                &format!("{name} endpoint position"),
                actual,
                expected,
                1e-10,
            );
        }
        for (actual, expected) in end.rotation.into_iter().zip(rotation) {
            close(&format!("{name} endpoint frame"), actual, expected, 1e-10);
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

    // Counterexample: even using the independently exact incoming speed at
    // every tick, the left sum over-turns by 400 * (0.01 m/s) * dt / R.
    let energy = Energy::Driven {
        target: 1.0,
        accel: 2.0,
    };
    let shortcut: Vec<_> = (0..400)
        .map(|tick| Intent {
            shape: Shape::Rates([0.0, (10.0 - 2.0 * tick as f64 / RATE) / RADIUS, 0.0]),
            energy,
        })
        .collect();
    let solved = solve(&shortcut).unwrap();
    let end = march(INITIAL, &solved.inputs, 1.0 / RATE).last().unwrap();
    close("shortcut travel still matches", end.distance, 24.0, 1e-10);
    close(
        "shortcut excess yaw",
        2.0 * end.rotation[1].atan2(end.rotation[3]) - theta,
        0.002,
        1e-10,
    );
    assert!(
        (end.position[0] - position[0]).abs() > 0.01,
        "shortcut should miss analytic endpoint: {:?}",
        end.position
    );

    assert!(matches!(
        solve(&[Intent {
            shape: Shape::Geometry(CURVATURE),
            energy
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
