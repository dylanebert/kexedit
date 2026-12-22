use std::collections::BTreeMap;

use kexedit_authoring::{
    FileRevision, Json, SavedRide, Value, bake_scoped_level_pitch, bake_scoped_yaw,
    parse_unique_json, save_lane_document,
};
use serde_json::{json, value::RawValue};

/// Accept only the preview artifact's guarded batch. The ordinary transaction
/// checks the old ride and validates the replacement; the summary is not replayed.
pub fn plan_ops(text: &str) -> Option<&str> {
    fn fields<'a, const N: usize>(
        plan: &'a Json,
        value: &Value,
        keys: [&str; N],
    ) -> Option<[&'a Value; N]> {
        let Value::Object(entries) = value else {
            return None;
        };
        if entries.len() != N {
            return None;
        }
        let mut fields = [&Value::Null; N];
        for (slot, key) in fields.iter_mut().zip(keys) {
            let (_, node) = entries
                .iter()
                .find(|(name, _)| name.iter().copied().eq(key.encode_utf16()))?;
            *slot = plan.get(*node);
        }
        Some(fields)
    }

    let plan = parse_unique_json(text).ok()?;
    let [summary, Value::Array(ops)] = fields(&plan, plan.get(plan.root()), ["preview", "ops"])?
    else {
        return None;
    };
    let [op] = ops.as_slice() else { return None };
    let [Value::Array(path), Value::Object(_), Value::Object(_)] =
        fields(&plan, plan.get(*op), ["p", "od", "oi"])?
    else {
        return None;
    };
    let summary_fields = |key| {
        fields(
            &plan,
            summary,
            ["scope", "bake", "lengthM", key, "durationChangeTicks"],
        )
    };
    let yaw = summary_fields("endCurvatureRadPerM")
        .filter(|values| matches!(values[3], Value::Number(k) if k.is_finite()));
    let pitch =
        || summary_fields("endPitchRad").filter(|values| matches!(values[3], Value::Number(0.0)));
    let [scope, bake, Value::Number(length), _, Value::Number(0.0)] = yaw.or_else(pitch)? else {
        return None;
    };
    let range = |value: &Value| {
        let Value::Array(items) = value else {
            return None;
        };
        let [a, b] = items.as_slice() else {
            return None;
        };
        let (Value::Number(a), Value::Number(b)) = (plan.get(*a), plan.get(*b)) else {
            return None;
        };
        (0.0 <= *a
            && a < b
            && *b <= 9_007_199_254_740_991.0
            && a.fract() == 0.0
            && b.fract() == 0.0)
            .then_some((*a, *b))
    };
    let (start, end) = range(scope)?;
    let (from, crossing) = range(bake)?;
    if !path.is_empty() || from != start || crossing > end || !length.is_finite() || *length <= 0.0
    {
        return None;
    }
    // Keep the original numbers, including the sign of zero.
    let raw: BTreeMap<String, &RawValue> = serde_json::from_str(text).ok()?;
    Some(raw.get("ops")?.get())
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Request {
    start: usize,
    end: usize,
    length_m: f64,
    profile: Profile,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Profile {
    Yaw(f64),
    LevelPitch,
}

impl Request {
    pub fn parse(args: &[&str]) -> Result<Self, String> {
        let [start, end, length, curvature] = args else {
            return Err(super::help::command("distance-preview")
                .unwrap()
                .trim_end()
                .into());
        };
        let index = |s| {
            usize::try_from(super::tick("distance-preview", Some(s))?)
                .map_err(|_| "distance-preview: tick exceeds the target index range".to_owned())
        };
        let number = |s: &str, label| {
            s.parse::<f64>()
                .ok()
                .filter(|n| n.is_finite())
                .ok_or_else(|| format!("distance-preview: expected finite {label}"))
        };
        let request = Self {
            start: index(start)?,
            end: index(end)?,
            length_m: number(length, "meters")?,
            profile: if *curvature == "--level-pitch" {
                Profile::LevelPitch
            } else {
                Profile::Yaw(number(curvature, "curvature in rad/m")?)
            },
        };
        if request.start >= request.end || request.length_m <= 0.0 {
            return Err("distance-preview: expected a nonempty scope and positive distance".into());
        }
        Ok(request)
    }

    #[cfg(unix)]
    pub fn words(self) -> Vec<String> {
        vec![
            "distance-preview".into(),
            self.start.to_string(),
            self.end.to_string(),
            self.length_m.to_string(),
            match self.profile {
                Profile::Yaw(k) => k.to_string(),
                Profile::LevelPitch => "--level-pitch".into(),
            },
        ]
    }
}

pub fn preview(ride: &SavedRide, request: Request) -> Result<String, String> {
    let SavedRide::Shaped(document) = ride else {
        return Err("distance-preview requires a version 5 ride".into());
    };
    let Request {
        start,
        end,
        length_m,
        profile,
    } = request;
    let (baked, crossing) = match profile {
        Profile::Yaw(k) => bake_scoped_yaw(document.clone(), start..end, length_m, k),
        Profile::LevelPitch => bake_scoped_level_pitch(document.clone(), start..end, length_m),
    }
    .map_err(|error| format!("distance-preview: {error}"))?;
    let before = save_lane_document(document, FileRevision::Unmarked);
    let after = save_lane_document(&baked, FileRevision::Unmarked);
    // Guard the entire base (including upstream speed) in the same batch as
    // the write. Embed raw canonical numbers, including signed zero.
    let mut metadata = json!({
        "scope": [start, end],
        "bake": [start, crossing],
        "lengthM": length_m,
        "durationChangeTicks": 0,
    });
    match profile {
        Profile::Yaw(k) => metadata["endCurvatureRadPerM"] = json!(k),
        Profile::LevelPitch => metadata["endPitchRad"] = json!(0),
    }
    Ok(format!(
        "{{\"preview\":{metadata},\"ops\":[{{\"p\":[],\"od\":{},\"oi\":{}}}]}}\n",
        before.trim_end(),
        after.trim_end()
    ))
}
