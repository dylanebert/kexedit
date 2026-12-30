#![cfg(feature = "motion")]

use kexedit_authoring::{
    FileRevision, Lane, LaneDocument, SampledPrescription, SavedRide, Shape, open_saved_ride,
    save_lane_document,
    structural::{EditError, smooth_join, split_transition, zero_lateral_hold},
};
use kexedit_trajectory_kernel::shapes::{Shape as Curve, ShapeParams};

fn original() -> LaneDocument {
    let SavedRide::Shaped(doc) = open_saved_ride(include_str!("../examples/pullout.kex")).unwrap()
    else {
        unreachable!()
    };
    doc
}

fn angular(sample: SampledPrescription) -> f64 {
    let SampledPrescription::Angular { value, .. } = sample else {
        unreachable!()
    };
    value
}

#[test]
fn exact_splits_over_entire_curves() {
    for shape in [
        Shape::Preset("linear"),
        Shape::Preset("quadIn"),
        Shape::Preset("quadOut"),
        Shape::Preset("smoothstep"),
        Shape::Bezier([4.5, -2.0]),
    ] {
        let mut doc = original();
        doc.transitions[2].shape = shape.clone(); // nonzero incoming value, interleaved yaw
        let base = SavedRide::Shaped(doc.clone());
        for cut in [51, 61, 84] {
            let split = split_transition(&doc, Lane::Pitch, cut).unwrap();
            let first = &split.transitions[2];
            let second = &split.transitions[3];
            assert_eq!(
                (first.start, first.end, second.start, second.end),
                (50.0, cut as f64, cut as f64, 85.0)
            );
            let curve = |s: &Shape| match *s {
                Shape::Preset(id) => Curve::new(id, ShapeParams::Null).unwrap(),
                Shape::Bezier(pair) => Curve::new("bezier", ShapeParams::Pair(pair)).unwrap(),
            };
            let old = curve(&shape);
            let left = curve(&first.shape);
            let right = curve(&second.shape);
            // Include integer endpoints and quarter ticks, not only native
            // midpoint samples or the value at the shared knot.
            for i in 0..=140 {
                let t = 50.0 + f64::from(i) / 4.0;
                let expected = old.sample((t - 50.0) / 35.0, 1.775, 3.0);
                let actual = if t <= first.end {
                    left.sample(
                        (t - first.start) / (first.end - first.start),
                        1.775,
                        first.to,
                    )
                } else {
                    right.sample(
                        (t - second.start) / (second.end - second.start),
                        first.to,
                        3.0,
                    )
                };
                assert!(
                    (actual - expected).abs() < 4e-15,
                    "{shape:?}: cut {cut}, time {t}"
                );
            }
            let split = SavedRide::Shaped(split);
            for tick in 0..220 {
                let old = base.sample(tick).unwrap();
                let new = split.sample(tick).unwrap();
                assert_eq!(old[1..], new[1..], "other lanes at {tick}");
                if (50..85).contains(&tick) {
                    assert!(
                        (angular(old[0]) - angular(new[0])).abs() < 4e-15,
                        "pitch at {tick}"
                    );
                } else {
                    assert_eq!(old[0], new[0], "unaffected pitch at {tick}");
                }
            }
        }
    }
}

#[test]
fn smoothing_preserves_knots_and_outer_slopes() {
    let mut doc = original();
    doc.transitions[4].shape = Shape::Preset("linear");
    let smoothed = smooth_join(&doc, Lane::Pitch, 125).unwrap();
    let (left, right) = (&smoothed.transitions[3], &smoothed.transitions[4]);
    assert_eq!((left.start, left.end, left.to), (105.0, 125.0, 2.5));
    assert_eq!((right.start, right.end, right.to), (125.0, 170.0, 1.0));
    let (Shape::Bezier([l1, l2]), Shape::Bezier([r1, r2])) = (&left.shape, &right.shape) else {
        panic!("expected cubic controls")
    };
    assert_eq!(*l1, 3.0); // smoothstep starts flat
    assert!((3.0 * (1.0 - r2) / 45.0 - (-1.5 / 45.0)).abs() < 1e-15);
    let expected = -0.75 / 45.0;
    assert!((3.0 * (2.5 - l2) / 20.0 - expected).abs() < 1e-15);
    assert!((3.0 * (r1 - 2.5) / 45.0 - expected).abs() < 1e-15);
    let (old, new) = (SavedRide::Shaped(doc), SavedRide::Shaped(smoothed));
    for tick in 0..220 {
        let a = old.sample(tick).unwrap();
        let b = new.sample(tick).unwrap();
        if !(105..170).contains(&tick) {
            assert_eq!(a, b, "outside smooth selection at {tick}");
        }
        assert_eq!(a[1..], b[1..], "other lanes at {tick}");
    }
}

#[test]
fn long_zero_hold_keeps_native_sampling_compact() {
    let mut doc = original();
    doc.length = 10_000_220.0;
    doc.transitions
        .retain(|t| t.lane != Lane::Yaw || t.start < 135.0);
    let hold = zero_lateral_hold(&doc, 25, 10_000_200).unwrap();
    let reopen = |doc| open_saved_ride(&save_lane_document(doc, FileRevision::Stamped)).unwrap();
    let (old, new) = (reopen(&doc), reopen(&hold));
    for tick in [10, 24, 10_000_200, 10_000_219] {
        assert_eq!(
            old.sample(tick).unwrap(),
            new.sample(tick).unwrap(),
            "outside hold at {tick}"
        );
    }
    for tick in [25, 60, 5_000_000, 10_000_199] {
        assert_eq!(angular(new.sample(tick).unwrap()[1]), 0.0, "hold at {tick}");
    }
}

#[test]
fn structural_refusals_and_constant_restrictions() {
    let mut doc = original();
    assert!(matches!(
        split_transition(&doc, Lane::Pitch, 50),
        Err(EditError::InvalidSelection)
    ));
    assert!(matches!(
        split_transition(&doc, Lane::Pitch, 90),
        Err(EditError::InvalidSelection)
    ));
    assert!(matches!(
        smooth_join(&doc, Lane::Pitch, 85),
        Err(EditError::InvalidSelection)
    ));
    assert!(matches!(
        zero_lateral_hold(&doc, 155, 170),
        Err(EditError::InvalidSelection)
    ));
    assert!(matches!(
        zero_lateral_hold(&doc, 185, 220),
        Err(EditError::NonzeroBoundary)
    ));
    assert!(matches!(
        zero_lateral_hold(&doc, 135, 185),
        Err(EditError::NonzeroBoundary)
    ));
    assert!(matches!(
        zero_lateral_hold(&doc, 0, 221),
        Err(EditError::InvalidSelection)
    ));
    for preset in ["sineInOut", "smootherstep"] {
        doc.transitions[2].shape = Shape::Preset(preset);
        assert!(matches!(
            split_transition(&doc, Lane::Pitch, 60),
            Err(EditError::UnsupportedShape)
        ));
        assert!(matches!(
            smooth_join(&doc, Lane::Pitch, 50),
            Err(EditError::UnsupportedShape)
        ));
        doc.transitions[1].shape = Shape::Preset(preset); // constant, hence representable
        let split = split_transition(&doc, Lane::Yaw, 26).unwrap();
        let ride = SavedRide::Shaped(split);
        for tick in 25..60 {
            assert_eq!(angular(ride.sample(tick).unwrap()[1]), 0.0);
        }
    }
    doc.initial_lanes[Lane::Yaw as usize]
        .as_mut()
        .unwrap()
        .quantity = "yawRadPerSecond";
    for t in doc.transitions.iter_mut().filter(|t| t.lane == Lane::Yaw) {
        t.quantity = "yawRadPerSecond";
    }
    assert!(matches!(
        zero_lateral_hold(&doc, 25, 60),
        Err(EditError::NotLateral)
    ));
}
