//! Run with `cargo run --features motion --example path_fit` from the authoring crate.
//! Fit supplied world poses, then sparse rail and camera positions, on a flat arc.
use kexedit_authoring::{
    Energy, FileRevision, Lane, LaneDocument, SavedRide,
    candidate::{self, Pose, PoseError},
    fit, open_saved_ride, path, save_lane_document, solve_shaped_ride,
};
use kexedit_trajectory_kernel::publication::{Publication, Verdict};

const SPEED: f64 = 10.0;
const CURVATURE: f64 = 0.04;
const MOUNT: f64 = 0.7;
const BIASED: f64 = -0.15;
const RAIL: f64 = 0.55; // One rail at known lateral offset on this planar fixture.
const BOUNDS: [(f64, f64); 3] = [(7.0, 13.0), (0.02, 0.06), (-0.5, 1.5)];
const SEED: [f64; 3] = [8.0, 0.03, BIASED];
const LIMIT: f64 = 0.002;

// Generate the observations analytically, not by solving a target document.
// Heading about +Y is k*s; forward at entry is -Z. The offset is local +X.
fn truth(station: f64, offset: f64) -> [f64; 3] {
    let (sin, cos) = (CURVATURE * station).sin_cos();
    [
        (cos - 1.0) / CURVATURE + offset * cos,
        0.0,
        -sin / CURVATURE - offset * sin,
    ]
}

fn timed_truth(seconds: f64) -> Pose {
    let station = SPEED * seconds;
    let (sin, cos) = (CURVATURE * station / 2.0).sin_cos();
    Pose {
        position: truth(station, 0.0),
        rotation: [0.0, sin, 0.0, cos],
        speed: SPEED,
    }
}

fn proposal() -> LaneDocument {
    let SavedRide::Shaped(doc) = open_saved_ride(
        r#"{
      "kex":1,"version":5,"length":200,
      "initial":{"position":[0,0,0],"rotation":[0,0,0,1],"speed":8},
      "constants":{"g":9.81,"heartToCom":0,"mass":500,"friction":0,"drag":0},
      "initialLanes":{
        "pitch":{"quantity":"pitchRadPerSecond","value":0},
        "yaw":{"quantity":"yawRadPerSecond","value":0.24},
        "roll":{"quantity":"rollRadPerSecond","value":0}
      },"transitions":[],"energy":{"kind":"driven","target":8,"accel":1}
    }"#,
    )
    .unwrap() else {
        unreachable!()
    };
    doc
}

fn layout(proposal: &LaneDocument, x: &[f64]) -> LaneDocument {
    let mut doc = proposal.clone();
    doc.state.initial.speed = x[0];
    doc.energy = Energy::Driven {
        target: x[0],
        accel: 1.0,
    };
    doc.initial_lanes[Lane::Yaw as usize]
        .as_mut()
        .unwrap()
        .value = x[0] * x[1];
    doc
}

fn replay(doc: &LaneDocument) -> Publication {
    let replay = solve_shaped_ride(doc).unwrap().prefix.trajectory;
    assert!(matches!(replay.verdict, Verdict::Complete));
    replay
}

fn reopened(doc: &LaneDocument) -> Publication {
    let saved = save_lane_document(doc, FileRevision::Stamped);
    let ride = open_saved_ride(&saved).unwrap();
    let replay = ride.solve().unwrap().prefix.trajectory;
    assert!(matches!(replay.verdict, Verdict::Complete));
    assert_eq!(replay.end_tick(), doc.length as usize);
    let end = replay.end_tick() as f64 / replay.rate;
    let error = timed_error((end, timed_truth(end)), &replay);
    assert!(
        error.within(PoseError {
            meters: LIMIT,
            radians: LIMIT,
            meters_per_second: LIMIT
        }),
        "reopened terminal pose: {error:?}"
    );
    replay
}

fn fit_layout<const N: usize, T>(
    proposal: &LaneDocument,
    bounds: [(f64, f64); N],
    seed: [f64; N],
    mut objective: impl FnMut(&[f64], &Publication) -> (f64, T),
) -> (Vec<f64>, LaneDocument, T) {
    let search = fit::search(&bounds, &seed, 1e-6, 128, |x| {
        let (doc, (cost, measured)) = candidate::evaluate(
            &x,
            |x| Ok::<_, ()>(layout(proposal, x)),
            |x, evaluation| objective(x, &evaluation.prefix.trajectory),
        )?;
        Ok::<_, candidate::Rejection<()>>((cost, (doc, measured)))
    })
    .unwrap();
    assert_eq!(search.rejected, 0, "native refusals");
    let (x, cost, (doc, measured)) = search.best.unwrap();
    println!(
        "{x:?}: cost {cost:.3e}; {:?}, {} evaluations",
        search.stop, search.evaluations
    );
    (x, doc, measured)
}

fn timed_error(observation: (f64, Pose), replay: &Publication) -> PoseError {
    let (seconds, target) = observation;
    candidate::pose_error(
        target,
        path::at_time(replay, seconds).expect("time coverage"),
    )
}

fn timed_fit(proposal: &LaneDocument) {
    let observations = [0.253, 0.746, 1.317].map(|t| (t, timed_truth(t)));
    let objective = |_: &[f64], replay: &Publication| {
        // Fixture scales: 1 m, 1 rad and 1 m/s. Acceptance below is separate.
        let cost = observations
            .iter()
            .map(|&o| {
                let e = timed_error(o, replay);
                e.meters.powi(2) + e.radians.powi(2) + e.meters_per_second.powi(2)
            })
            .sum();
        (cost, ())
    };
    let before = replay(proposal);
    assert!(timed_error(observations[2], &before).meters > 1.0);
    let (_, fitted, ()) = fit_layout(
        proposal,
        [BOUNDS[0], BOUNDS[1]],
        [SEED[0], SEED[1]],
        objective,
    );
    let after = reopened(&fitted);
    let limit = PoseError {
        meters: LIMIT,
        radians: LIMIT,
        meters_per_second: LIMIT,
    };
    let withheld = (1.683, timed_truth(1.683));
    for o in observations.into_iter().chain([withheld]) {
        let e = timed_error(o, &after);
        assert!(e.within(limit), "timed pose at {} s: {e:?}", o.0);
    }
    println!(
        "reopened timed pose at {} s (withheld): {:?}",
        withheld.0,
        timed_error(withheld, &after)
    );
}

fn sensor_position(pose: Pose, offset: f64) -> [f64; 3] {
    // Rotate local +X with the world-from-train quaternion. This is a world
    // camera-center observation, not image projection or camera calibration.
    let [x, y, z, w] = pose.rotation;
    let right = [
        1.0 - 2.0 * (y * y + z * z),
        2.0 * (x * y + w * z),
        2.0 * (x * z - w * y),
    ];
    std::array::from_fn(|i| pose.position[i] + offset * right[i])
}

fn miss(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).fold(0.0, |n, (a, b)| n.hypot(a - b))
}

type Observation = (f64, [f64; 3]);

fn joint_error(
    replay: &Publication,
    mount: f64,
    rail: &[Observation],
    camera: &[Observation],
) -> [f64; 2] {
    let stations = path::Stations::new(replay).expect("forward traversal");
    let rail = rail.iter().map(|&(s, p)| {
        miss(
            p,
            sensor_position(stations.at(s).expect("rail coverage"), RAIL),
        )
    });
    let camera = camera.iter().map(|&(t, p)| {
        miss(
            p,
            sensor_position(path::at_time(replay, t).expect("camera coverage"), mount),
        )
    });
    [rail.fold(0.0, f64::max), camera.fold(0.0, f64::max)]
}

fn joint_fit(proposal: &LaneDocument) {
    let rail = [3.83, 8.27, 12.36].map(|s| (s, truth(s, RAIL)));
    // One camera center supplies only two independent coordinates in this plane.
    let camera = [(1.327, truth(1.327 * SPEED, MOUNT))];
    let score = |x: &[f64], replay: &Publication| {
        let errors = joint_error(replay, x[2], &rail, &camera);
        (errors.into_iter().map(|e| e * e).sum(), errors)
    };
    let (_, _, fixed) = fit_layout(
        proposal,
        [BOUNDS[0], BOUNDS[1], (BIASED, BIASED)],
        SEED,
        score,
    );
    assert!(
        fixed[1] > 0.2,
        "biased mount passed camera tolerance: {fixed:?}"
    );
    for (omitted, used) in [(0, 1), (1, 0)] {
        let (_, _, errors) = fit_layout(proposal, BOUNDS, SEED, |x, replay| {
            let (_, errors) = score(x, replay);
            (errors[used].powi(2), errors)
        });
        assert!(
            errors[used] < LIMIT && errors[omitted] > 0.02,
            "sensor {omitted} omitted: {errors:?}"
        );
    }
    let (parameters, fitted, measured) = fit_layout(proposal, BOUNDS, SEED, score);
    let after = reopened(&fitted);
    assert_eq!(joint_error(&after, parameters[2], &rail, &camera), measured);
    let withheld = joint_error(
        &after,
        parameters[2],
        &[(13.64, truth(13.64, RAIL))],
        &[(1.673, truth(16.73, MOUNT))],
    );
    println!(
        "max rail/camera error (m): fixed {fixed:?}; fitted {measured:?}; withheld {withheld:?}"
    );
    for [rail, camera] in [measured, withheld] {
        assert!(
            rail < LIMIT && camera < LIMIT,
            "rail {rail} m, camera {camera} m"
        );
    }
    for (i, (actual, expected)) in parameters
        .into_iter()
        .zip([SPEED, CURVATURE, MOUNT])
        .enumerate()
    {
        assert!(
            (actual - expected).abs() < [0.002, 0.00002, 0.002][i],
            "parameter {i}: {actual} vs {expected}"
        );
    }
}

fn correspondence(proposal: &LaneDocument) {
    // Faster traversal of the same arc: a station matches even though its time doesn't.
    let faster = replay(&layout(proposal, &[12.5, CURVATURE]));
    let t = 1.237;
    let (station, target) = (SPEED * t, timed_truth(t));
    let stations = path::Stations::new(&faster).unwrap();
    let matched = candidate::pose_error(target, stations.at(station).unwrap());
    assert!(
        matched.meters < LIMIT && matched.radians < LIMIT,
        "same station: {matched:?}"
    );
    assert!(
        (matched.meters_per_second - 2.5).abs() < LIMIT,
        "retimed speed: {matched:?}"
    );
    let mistimed = timed_error((t, target), &faster);
    assert!(
        mistimed.meters > 3.0 && mistimed.radians > 0.1,
        "wrong correspondence: {mistimed:?}"
    );
    println!(
        "retimed: {} m at matching distance vs {} m at matching time",
        matched.meters, mistimed.meters
    );
}

fn main() {
    let proposal = proposal();
    correspondence(&proposal);
    timed_fit(&proposal);
    joint_fit(&proposal);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_references() {
        main();
    }

    #[test]
    fn query_coverage() {
        let mut replay = replay(&proposal());
        let stations = path::Stations::new(&replay).unwrap();
        let length = stations.length();
        let end = replay.end_tick() as f64 / replay.rate;
        for (seconds, meters, tick) in [(0.0, 0.0, 0), (end, length, replay.end_tick())] {
            let expected = candidate::pose_at(&replay, tick).unwrap();
            for actual in [path::at_time(&replay, seconds), stations.at(meters)] {
                assert_eq!(actual.unwrap().position, expected.position);
            }
        }
        for x in [-f64::EPSILON, end.next_up(), f64::NAN, f64::INFINITY] {
            assert!(path::at_time(&replay, x).is_none(), "invalid time {x}");
        }
        for x in [-f64::EPSILON, length.next_up(), f64::NAN, f64::INFINITY] {
            assert!(stations.at(x).is_none(), "invalid station {x}");
        }
        replay.rows[1].distance = replay.rows[0].distance;
        assert!(matches!(
            path::Stations::new(&replay),
            Err(path::StationError::NonIncreasingDistance)
        ));
        assert!(path::at_time(&replay, 0.005).is_some());
    }

    #[test]
    fn native_refused_prefix() {
        use kexedit_trajectory_kernel::{State, policy, publication::publish};

        let base = replay(&proposal());
        let initial = State {
            position: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            speed: 2.0,
            distance: 0.0,
        };
        let rates = policy::Intent {
            shape: policy::Shape::Rates([0.0; 3]),
            energy: policy::Energy::Free,
        };
        let forces = policy::Intent {
            shape: policy::Shape::Forces {
                normal: 1.0,
                lateral: 0.0,
                roll: 0.0,
            },
            ..rates
        };
        let solve =
            |intents: &[policy::Intent]| publish(initial, intents, 17.0, base.constants).unwrap();
        let partial = solve(&[rates, forces]);
        assert!(matches!(partial.verdict, Verdict::Unsatisfiable(_)));
        assert_eq!(partial.end_tick(), 1);
        let end = 1.0_f64 / 17.0;
        assert!(path::at_time(&partial, end).is_some());
        assert!(path::at_time(&partial, end.next_up()).is_none());
        let stations = path::Stations::new(&partial).unwrap();
        assert!(stations.at(stations.length()).is_some());
        assert!(stations.at(stations.length().next_up()).is_none());

        let immediate = solve(&[forces]);
        assert!(matches!(immediate.verdict, Verdict::Unsatisfiable(_)));
        assert!(path::at_time(&immediate, 0.0).is_none());
        assert!(matches!(
            path::Stations::new(&immediate),
            Err(path::StationError::NoRetainedPath)
        ));
    }
}
