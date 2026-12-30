#![cfg(feature = "motion")]

use kexedit_authoring::{SavedRide, open_saved_ride};
use kexedit_trajectory_kernel::{
    execution::EndReason,
    prescriptions::{Lanes, Speed},
    publication::Verdict,
};
use serde_json::{Value as Json, json};

#[path = "support/motion.rs"]
mod motion;

const PIN: &str = include_str!("../../../../oracle/rust-core/v1-v4-motion-reference.jsonl");

pub fn geometry_return() {
    let mut ride: Json = serde_json::from_str(include_str!("../../geometric-handoff.kex")).unwrap();
    let solve = |ride: &Json| open_saved_ride(&ride.to_string()).unwrap().solve().unwrap();
    ride["spans"][1]["parameters"] = json!({
        "pitchRadPerMeter": 0.1, "yawRadPerMeter": 0, "rollRadPerMeter": 0
    });
    let pitched = solve(&ride);
    let t = &pitched.prefix.trajectory;
    assert!(matches!(t.verdict, Verdict::Complete));
    assert_eq!(t.end_tick(), 75);
    // At 10 m/s the 30-tick geometry span turns 0.3 rad about local +X.
    // Right is fixed; up turns toward back, whose vertical component is -0.6.
    let (sin, cos) = 0.3_f64.sin_cos();
    let lift = 0.64 * cos - 0.6 * sin;
    let execution = pitched.execution.as_ref().unwrap().execution();
    assert_eq!(execution.end_reason(), EndReason::Complete);
    assert_eq!(execution.end_tick(), 75);
    for (stream, rows) in [("policy", &t.rows[..]), ("execution", execution.ticks())] {
        let [x, _, z, _] = rows[50].rotation.map(f64::from);
        let [pitch, yaw, roll] = rows[51].omega.map(f64::from);
        // The seam pose supplies gravity; the next row carries the return rates.
        for (field, actual, expected) in [
            ("seam lift", 1.0 - 2.0 * (x * x + z * z), lift),
            (
                "return normal load",
                lift + pitch,
                0.16,
            ),
            (
                "return lateral load",
                -0.48 - yaw,
                -1.12,
            ),
            ("return roll", roll, 0.6),
        ] {
            assert!(
                (actual - expected).abs() < 1e-6,
                "v4 pitch-only {stream} {field}: expected {expected}, got {actual}"
            );
        }
    }

    ride["spans"][1]["parameters"]["pitchRadPerMeter"] = json!(0);
    for speed in [10.0_f64, 15.0] {
        let w = speed / 10.0;
        let force = json!({ "normalG": 0.64 - 0.48*w*w,
            "lateralG": -0.48 - 0.64*w*w, "rollRadPerSecond": 0.6*w });
        ride["initial"]["speed"] = json!(speed);
        ride["energy"]["target"] = json!(speed);
        ride["spans"][0]["parameters"] = force.clone();
        ride["spans"][2]["parameters"] = force;
        let complete = solve(&ride);
        ride["spans"][2]["parameters"]["normalG"] = json!(-10);
        let changed = solve(&ride);
        // The helix and straight leave the vertical projection of up at 0.64.
        // A normal edit must not change yaw or invalidate the return for an offset COM.
        for result in [&complete, &changed] {
            let t = &result.prefix.trajectory;
            assert!(matches!(t.verdict, Verdict::Complete));
            assert!((f64::from(t.rows[51].omega[1]) - 0.64 * w).abs() < 1e-6);
        }
        let pitch = f64::from(changed.prefix.trajectory.rows[51].omega[0]);
        assert!((0.64 + w * pitch + 10.0).abs() < 1e-6);
    }
}

fn fixtures() -> impl Iterator<Item = Json> {
    PIN.lines().map(|line| serde_json::from_str(line).unwrap())
}

fn compare_samples(name: &str, length: usize, lanes: Lanes<'_>, p: &Json) {
    assert_eq!(json!(length), p["length"], "{name} length");
    for (tick, expected) in p["samples"].as_array().unwrap().iter().enumerate() {
        let owns_tick = |start, end| (start..end).contains(&tick);
        for (i, (lane, regions)) in [
            ("pitch", lanes.pitch),
            ("yaw", lanes.yaw),
            ("roll", lanes.roll),
        ]
        .into_iter()
        .enumerate()
        {
            let label = format!("{name} {lane} sample tick {tick}");
            let region = regions
                .iter()
                .find(|r| owns_tick(r.start, r.end))
                .expect(&label);
            let (quantity, values) = region.prescription;
            assert_eq!(quantity.label(), expected[i][0], "{label} quantity");
            assert_eq!(
                Some(values.at(tick - region.start)),
                expected[i][1].as_f64(),
                "{label} value"
            );
        }
        let label = format!("{name} speed sample tick {tick}");
        let region = lanes
            .speed
            .iter()
            .find(|r| owns_tick(r.start, r.end))
            .expect(&label);
        let offset = tick - region.start;
        match region.prescription {
            Speed::Free => assert_eq!(expected[3], json!(["free"]), "{label} quantity"),
            Speed::Driven { target, accel } => {
                assert_eq!("speedMps", expected[3][0], "{label} quantity");
                assert_eq!(
                    Some(target.at(offset)),
                    expected[3][1].as_f64(),
                    "{label} target"
                );
                assert_eq!(
                    Some(accel.at(offset)),
                    expected[3][2].as_f64(),
                    "{label} limit"
                );
            }
        }
    }
    for (name, bounds) in [
        ("pitch", lanes.pitch.last().map(|r| r.end)),
        ("yaw", lanes.yaw.last().map(|r| r.end)),
        ("roll", lanes.roll.last().map(|r| r.end)),
        ("speed", lanes.speed.last().map(|r| r.end)),
    ] {
        assert_eq!(bounds, Some(length), "{name} exclusive end");
    }
}

fn compare(p: &Json) {
    let raw = p["text"].as_str().unwrap();
    // Fixture label only: some invalid inputs cannot be decoded as JSON numbers.
    let version = raw.split_once("\"version\":").unwrap().1.as_bytes()[0] - b'0';
    let name = format!("v{version} {}", p["name"].as_str().unwrap());
    let name = name.as_str();
    let opened = open_saved_ride(raw);
    if let Some(expected) = p["openError"].as_str() {
        assert_eq!(
            String::from_utf16(&opened.unwrap_err()).unwrap(),
            expected,
            "{name} opening"
        );
        return;
    }
    let opened =
        opened.unwrap_or_else(|error| panic!("{name}: {}", String::from_utf16_lossy(&error)));
    let SavedRide::Legacy(ride) = &opened else {
        panic!("{name}: expected legacy document")
    };
    let regions = ride.read_prescriptions();
    if let Some(expected) = p["sampleError"].as_str() {
        assert_eq!(regions.err().unwrap(), expected, "{name} sampling");
        assert_eq!(
            opened.solve().err().unwrap(),
            expected,
            "{name} solve ordering"
        );
        return;
    }
    let regions = regions.unwrap_or_else(|error| panic!("{name}: {error}"));
    let sample = || regions.with_lanes(|length, lanes| compare_samples(name, length, lanes, p));
    sample();
    motion::compare_intents(name, &regions.resolve().unwrap(), &p["intents"]);
    let solved = opened.solve();
    if let Some(expected) = p["evaluationError"].as_str() {
        assert_eq!(solved.err().unwrap(), expected, "{name} evaluation");
    } else {
        motion::compare_evaluation(
            name,
            u64::from(version),
            p,
            &solved.unwrap_or_else(|error| panic!("{name}: {error}")),
        );
    }
    sample();
}

#[cfg_attr(test, test)]
pub(crate) fn handoffs() {
    compare(&fixtures().find(|p| p["name"] == "v4-handoffs").unwrap());
}

#[cfg_attr(test, test)]
pub(crate) fn pinned_legacy_rides() {
    for p in fixtures().filter(|p| p["name"] != "v4-handoffs") {
        compare(&p);
    }
}

#[cfg_attr(test, test)]
pub(crate) fn opening_does_not_expand() {
    let max = 9_007_199_254_740_991u64;
    for (name, span) in [
        ("endpoint", "spans"),
        ("transitions", "spans"),
        ("stalled", "span"),
        ("v4-handoffs", "spans"),
    ] {
        let p = fixtures().find(|p| p["name"] == name).unwrap();
        let mut raw: Json = serde_json::from_str(p["text"].as_str().unwrap()).unwrap();
        let last = match &mut raw[span] {
            Json::Array(spans) => spans.last_mut().unwrap(),
            span => span,
        };
        last["end"] = json!(max);
        let opened =
            open_saved_ride(&raw.to_string()).expect("opening does not use execution limits");
        let SavedRide::Legacy(ride) = &opened else {
            unreachable!()
        };
        let intent_error = format!("ride intents: cannot materialize {max} ticks");
        assert_eq!(opened.solve().err().unwrap(), intent_error, "{name} solve");
        let sample_error = if raw["version"].as_u64().unwrap() <= 2 {
            &intent_error
        } else {
            "ride samples: authored length exceeds the target index range"
        };
        assert_eq!(
            ride.read_prescriptions().err().unwrap(),
            sample_error,
            "{name} samples"
        );
    }
}
