#![cfg(feature = "motion")]

use kexedit_authoring::{
    DrivenArcError, Energy as LaneEnergy, FileRevision, Lane, Shape as LaneShape, Transition,
    bake_driven_yaw_smoothstep, read_lane_document, read_ride_envelope, resolve_driven_arc,
    save_lane_document, solve_shaped_ride,
};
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

fn solve_baked(
    transitions: Vec<Transition>,
    length: usize,
    speed: f64,
    target: f64,
) -> Publication {
    // Start with an ordinary editable force document, then save and reopen
    // the generated transitions through the same v5 reader as the CLI.
    let source = r#"{
        "version":5,"length":1,
        "initial":{"position":[0,0,0],"rotation":[0,0,0,1],"speed":10},
        "constants":{"g":9.81,"heartToCom":0,"heartToRail":-1.2,"mass":1,"friction":0,"drag":0},
        "initialLanes":{"pitch":{"quantity":"normalG","value":1},
            "yaw":{"quantity":"lateralG","value":0},
            "roll":{"quantity":"rollRadPerSecond","value":0}},
        "transitions":[],"energy":{"kind":"driven","target":1,"accel":2}
    }"#;
    let read = |bytes| read_lane_document(&read_ride_envelope(bytes).unwrap().fields).unwrap();
    let mut doc = read(source);
    doc.length = length as f64;
    doc.state.initial.speed = speed;
    doc.energy = LaneEnergy::Driven { target, accel: 2.0 };
    doc.transitions = transitions;
    let saved = save_lane_document(&doc, FileRevision::Stamped);
    let solved = solve_shaped_ride(&read(&saved)).unwrap().prefix.trajectory;
    assert!(matches!(solved.verdict, Verdict::Complete));
    assert_eq!(solved.end_tick(), length);
    solved
}

fn bake(scope: usize) -> Result<Vec<Transition>, DrivenArcError> {
    bake_driven_yaw_smoothstep(EXTENT, 1.0 / RADIUS, 10.0, (1.0, 2.0), scope, CONSTANTS)
}

// Analytic braking and antiderivative of the spatial curvature. Beyond
// the spatial endpoint the reference holds the destination curvature.
fn station(t: f64) -> f64 {
    t * (10.0 - t)
}

fn heading(s: f64) -> f64 {
    let u = (s / EXTENT).min(1.0);
    (EXTENT * (u.powi(3) - 0.5 * u.powi(4)) + (s - EXTENT).max(0.0)) / RADIUS
}

#[test]
fn driven_profile_interior_extent_and_loads() {
    let transitions = bake(54).unwrap();
    assert_eq!(transitions.len(), CROSSING_TICK);
    let solved = solve_baked(transitions, CROSSING_TICK, 10.0, 1.0);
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
        // exactly at 5 m to integrate the destination-curvature remainder.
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
        let u = (s / EXTENT).min(1.0);
        let instantaneous = -v * v * u * u * (3.0 - 2.0 * u) / (RADIUS * CONSTANTS.g);
        max_instant_error = max_instant_error.max((observed.lateral - instantaneous).abs());
        close(
            &format!("instantaneous lateral g at tick {tick}"),
            observed.lateral,
            instantaneous,
            0.008,
        );
        if tick == CROSSING_TICK {
            // A truncated ramp would unload by ~0.087 g, not the small
            // end-versus-midpoint difference on a driven tick.
            close(
                "crossing load against destination",
                observed.lateral,
                instantaneous,
                0.0005,
            );
        }
    }
    close("remainder travel", station(0.53) - EXTENT, 0.0191, 1e-14);
    eprintln!(
        "profile maxima: {max_pose_error:.8} m/component, {max_load_error:.9} g held, {max_instant_error:.7} g vs instantaneous"
    );
}

#[test]
fn driven_profile_force_handoff() {
    let mut transitions = bake(CROSSING_TICK).unwrap();
    // A preceding straight, zero-lateral-force tick arrives at 10 m/s.
    let start = 1;
    for span in &mut transitions {
        span.start += start as f64;
        span.end += start as f64;
    }
    let crossing_tick = start + CROSSING_TICK;
    let t = CROSSING_TICK as f64 / RATE;
    let theta = heading(station(t));
    let v = 10.0 - 2.0 * t;
    let handoff_yaw = RATE * (theta - heading(station(t - 1.0 / RATE)));
    let handoff_load = -v * handoff_yaw / CONSTANTS.g;
    let next = crossing_tick + 1;
    let held_force = -v * v / (RADIUS * CONSTANTS.g);
    close(
        "authored destination",
        transitions.last().unwrap().to,
        held_force,
        1e-12,
    );
    // Leave a gap after the bake, then let an ordinary timed force
    // transition take its incoming value from the baked destination.
    let following_to = -0.2;
    transitions.push(Transition {
        lane: Lane::Yaw,
        quantity: "lateralG",
        start: next as f64,
        end: (next + 1) as f64,
        to: following_to,
        shape: LaneShape::Preset("linear"),
    });
    let solved = solve_baked(transitions, next + 1, 10.02, 1.0);
    let yaw = v / RADIUS;
    let observe = |tick| at_tick(&solved.rows, &solved.verdict, CONSTANTS.g, tick as f64).unwrap();
    close(
        "initial yaw rate",
        solved.inputs[start].omega[1],
        RATE * heading(station(1.0 / RATE)),
        1e-12,
    );
    close("incoming lateral g", observe(start).lateral, 0.0, 1e-7);
    close(
        "first tick lateral g",
        observe(start + 1).lateral,
        -9.98 * RATE * heading(station(1.0 / RATE)) / CONSTANTS.g,
        1e-7,
    );
    close(
        "handoff incoming lateral g",
        observe(crossing_tick).lateral,
        handoff_load,
        1e-7,
    );
    // Force inversion uses incoming speed; observation uses arrival speed.
    let end_speed = v - 2.0 / RATE;
    let end_load = -end_speed * yaw / CONSTANTS.g;
    close(
        "handoff outgoing lateral g",
        observe(next).lateral,
        end_load,
        1e-7,
    );
    close(
        "handoff resolved yaw rate",
        solved.inputs[crossing_tick].omega[1],
        yaw,
        1e-12,
    );
    let end = &solved.rows[next];
    let end_heading = 2.0 * f64::from(end.rotation[1]).atan2(end.rotation[3].into());
    close("handoff heading", end_heading, theta + yaw / RATE, 2e-8);
    let ds = station(t + 1.0 / RATE) - station(t);
    let middle = theta + yaw / (2.0 * RATE);
    let half_turn = yaw / (2.0 * RATE);
    let chord = ds * half_turn.sin() / half_turn;
    let crossing = &solved.rows[crossing_tick];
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
    let following_sample = (held_force + following_to) / 2.0;
    close(
        "timed force starts from the baked destination",
        solved.inputs[next].omega[1],
        -CONSTANTS.g * following_sample / end_speed,
        1e-12,
    );
    close(
        "handoff lateral load continuity",
        observe(next).lateral,
        observe(crossing_tick).lateral,
        0.002,
    );
    eprintln!(
        "force handoff: {handoff_load:.8} g arriving, {held_force:.8} g destination, {end_load:.8} g after one held tick"
    );
}

#[test]
fn driven_profile_aligned_extent_needs_no_extra_tick() {
    // Eleven rounded 0.06 m steps sum to one ULP below 0.66 m.
    for scope in [11, 12] {
        let transitions =
            bake_driven_yaw_smoothstep(0.66, 1.0 / RADIUS, 6.0, (6.0, 2.0), scope, CONSTANTS)
                .unwrap();
        assert_eq!(transitions.len(), 11, "0.66 m at 6 m/s with scope {scope}");
    }
    for scope in [51, 50] {
        let transitions =
            bake_driven_yaw_smoothstep(EXTENT, 1.0 / RADIUS, 10.0, (10.0, 2.0), scope, CONSTANTS)
                .unwrap();
        assert_eq!(transitions.len(), 50, "5 m at 10 m/s with scope {scope}");
        let solved = solve_baked(transitions, 50, 10.0, 10.0);
        let end = &solved.rows[50];
        close("aligned station", end.distance.into(), EXTENT, 1e-7);
        close(
            "aligned heading",
            2.0 * f64::from(end.rotation[1]).atan2(end.rotation[3].into()),
            heading(EXTENT),
            2e-8,
        );
    }
}

#[test]
fn driven_profile_refuses_scope_and_stall() {
    let Err(DrivenArcError::InsufficientScope { remaining_m }) = bake(CROSSING_TICK - 1) else {
        panic!("52 ticks must not cover 5 m");
    };
    close("missing scope", remaining_m, EXTENT - station(0.52), 1e-12);
    assert!(matches!(
        bake_driven_yaw_smoothstep(EXTENT, 1.0 / RADIUS, 10.0, (0.0, 1000.0), 2, CONSTANTS),
        Err(DrivenArcError::NonForward { tick: 1 })
    ));
}

#[test]
fn driven_profile_refuses_crossing_at_full_stop() {
    // The crossing tick travels 0.05 m, but brakes to zero before the
    // destination force would take effect. No editable bake can hand off.
    let result = bake_driven_yaw_smoothstep(0.04, 1.0 / RADIUS, 10.0, (0.0, 1000.0), 1, CONSTANTS);
    assert!(
        matches!(result, Err(DrivenArcError::NonForward { tick: 0 })),
        "{result:?}"
    );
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
