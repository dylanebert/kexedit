#[allow(dead_code)]
#[path = "../../../../oracle/rust-core/envelope-target/src/wire.rs"]
mod wire;

use kexedit_authoring::{
    FileRevision, Json, LaneDocument, Node, Value, apply_lane_batch, parse_unique_json,
    read_lane_document, read_ride_envelope, save_lane_document,
};
use serde_json::{Value as Wire, value::RawValue};
use std::collections::BTreeMap;

const RIDE: &str = include_str!("../../../../oracle/rust-core/edit-batch-ride.kex");
const CASES: &str = include_str!("../../../../oracle/rust-core/edit-batch-cases.jsonl");
const REFERENCE: &str = include_str!("../../../../oracle/rust-core/edit-batch-reference.jsonl");

fn open(bytes: &str) -> LaneDocument {
    read_lane_document(&read_ride_envelope(bytes).unwrap().fields).unwrap()
}

fn save(doc: &LaneDocument) -> String {
    save_lane_document(doc, FileRevision::Stamped)
}

fn components(ops: &Json) -> &[Node] {
    let Value::Array(components) = ops.get(ops.root()) else {
        panic!("expected an operation list");
    };
    components
}

fn compare(case: &str, expected: &str) {
    let fields: BTreeMap<&str, &RawValue> = serde_json::from_str(case).unwrap();
    let name: &str = serde_json::from_str(fields["name"].get()).unwrap();
    // Keep expected diagnostics raw: serde strings cannot represent lone surrogates.
    let expected: BTreeMap<&str, &RawValue> = serde_json::from_str(expected).unwrap();
    assert_eq!(
        name,
        serde_json::from_str::<&str>(expected["name"].get()).unwrap()
    );
    let source = open(RIDE);
    let original = save(&source);
    let ops = parse_unique_json(fields["ops"].get()).unwrap();
    let result = apply_lane_batch(&source, &ops, components(&ops));
    assert_eq!(save(&source), original, "{name}: mutated source");
    if let Some(error) = expected.get("error") {
        let error = parse_unique_json(error.get()).unwrap();
        let Value::String(units) = error.get(error.root()) else {
            panic!("{name}: expected a diagnostic")
        };
        assert_eq!(
            &result.expect_err(name),
            units,
            "{name}: refusal diagnostic"
        );
        assert_eq!(
            original,
            serde_json::from_str::<String>(expected["unchanged"].get()).unwrap(),
            "{name}: unchanged bytes"
        );
        return;
    }
    let (edited, inverse) =
        result.unwrap_or_else(|error| panic!("{name}: {}", String::from_utf16_lossy(&error)));
    let edited = save(&edited);
    assert_eq!(
        edited,
        serde_json::from_str::<String>(expected["edited"].get()).unwrap(),
        "{name}: edited bytes"
    );
    let (restored, _) = apply_lane_batch(&open(&edited), &inverse, components(&inverse))
        .unwrap_or_else(|error| panic!("{name}: undo: {}", String::from_utf16_lossy(&error)));
    assert_eq!(
        wire::encode(&inverse, inverse.root()),
        serde_json::from_str::<Wire>(expected["inverse"].get()).unwrap(),
        "{name}: inverse values"
    );
    assert_eq!(
        save(&restored),
        serde_json::from_str::<String>(expected["restored"].get()).unwrap(),
        "{name}: restored bytes"
    );
    assert_eq!(
        save(&restored),
        original,
        "{name}: undo did not restore source"
    );
}

#[test]
fn extensions_survive_edit_save_reopen_and_undo() {
    let edit = |doc: &LaneDocument, text: &str| {
        let ops = parse_unique_json(text).unwrap();
        apply_lane_batch(doc, &ops, components(&ops))
    };
    let (doc, _) = edit(
        &open(RIDE),
        r#"[{"p":["extensions"],"oi":{
            "other":{"a":[true,null,-0,"x"]},"kexedit.viewer":{"train":{"cars":9}}
        }}]"#,
    )
    .unwrap();
    let before = save(&doc);
    let (changed, inverse) = edit(
        &open(&before),
        r#"[{"p":["extensions","kexedit.viewer","train","cars"],"od":9,"oi":6}]"#,
    )
    .unwrap();
    let text = save(&changed);
    let wire: Wire = serde_json::from_str(&text).unwrap();
    let other = &wire["extensions"]["other"]["a"];
    assert_eq!(other, &serde_json::json!([true, null, -0.0, "x"]));
    assert!(other[2].as_f64().unwrap().is_sign_negative());
    let (restored, _) = apply_lane_batch(&open(&text), &inverse, components(&inverse)).unwrap();
    assert_eq!(save(&restored), before);
    assert!(edit(&open(RIDE), r#"[{"p":["extensions"],"oi":[]}]"#).is_err());
    assert!(
        edit(
            &open(RIDE),
            r#"[{"p":["extensions"],"oi":{"other":1e999}}]"#
        )
        .is_err()
    );
}

#[test]
fn style_is_an_atomic_optional_override() {
    let source = open(RIDE);
    let edit = |doc: &LaneDocument, text: &str| {
        let ops = parse_unique_json(text).unwrap();
        apply_lane_batch(doc, &ops, components(&ops))
            .map_err(|error| String::from_utf16_lossy(&error))
    };
    let (edited, inverse) = edit(
        &source,
        r#"[
        {"p":["style"],"oi":{"rail":[0,0.25,1]}},
        {"p":["style","spine"],"oi":[0.8,0.1,0]},
        {"p":["style","tie"],"oi":[0,1,0]}
    ]"#,
    )
    .unwrap();
    assert_eq!(
        edited.style,
        Some([
            Some([0., 0.25, 1.]),
            Some([0.8, 0.1, 0.]),
            Some([0., 1., 0.])
        ])
    );
    let reopened = open(&save(&edited));
    let (restored, _) = apply_lane_batch(&reopened, &inverse, components(&inverse)).unwrap();
    assert_eq!(save(&restored), save(&source));
    let before = save(&reopened);
    for (bad, reason) in [
        (
            r#"{"p":["style","spine"],"od":[0,0,0]}"#,
            "op 1: stale old value",
        ),
        (r#"{"p":["style","cap"],"oi":[0,0,0]}"#, "cap"),
        (
            r#"{"p":["style","tie"],"od":[0,1,0],"oi":[0,1.01,0]}"#,
            "[0, 1]",
        ),
        (
            r#"{"p":["style","tie"],"od":[0,1,0],"oi":[0,1,0,1]}"#,
            "style.tie",
        ),
    ] {
        let batch = format!(r#"[{{"p":["style","rail"],"od":[0,0.25,1]}},{bad}]"#);
        assert!(edit(&reopened, &batch).unwrap_err().contains(reason));
        assert_eq!(save(&reopened), before);
    }
    let (reset, _) = edit(&reopened, r#"[{"p":["style","rail"],"od":[0,0.25,1]}]"#).unwrap();
    assert_eq!(reset.style.unwrap()[0], None);
}

#[test]
fn dependent_replacements() {
    compare(
        CASES.lines().next().unwrap(),
        REFERENCE.lines().next().unwrap(),
    );
}

#[test]
fn batches_match_pin() {
    assert_eq!(CASES.lines().count(), REFERENCE.lines().count());
    for (case, expected) in CASES.lines().zip(REFERENCE.lines()) {
        compare(case, expected);
    }
}
