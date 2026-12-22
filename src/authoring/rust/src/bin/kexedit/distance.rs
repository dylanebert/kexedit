use std::collections::BTreeMap;

use kexedit_authoring::{
    FileRevision, Lane, Node, SavedRide, Value, bake_scoped_level_pitch, bake_scoped_rate_arc,
    bake_scoped_yaw, parse_unique_json, save_lane_document,
};
use serde_json::{json, value::RawValue};

/// Accept only the preview artifact's guarded batch. The ordinary transaction
/// checks the old ride and validates the replacement; the summary is not replayed.
pub fn plan_ops(text: &str) -> Option<&str> {
    let plan = parse_unique_json(text).ok()?;
    let field = |entries: &[(Vec<u16>, Node)], key: &str| {
        let (_, node) = entries
            .iter()
            .find(|(name, _)| name.iter().copied().eq(key.encode_utf16()))?;
        Some(plan.get(*node))
    };
    let Value::Object(root) = plan.get(plan.root()) else {
        return None;
    };
    let (Value::Object(summary), Value::Array(ops)) =
        (field(root, "preview")?, field(root, "ops")?)
    else {
        return None;
    };
    let [op] = ops.as_slice() else { return None };
    let Value::Object(op) = plan.get(*op) else {
        return None;
    };
    let (Value::Array(path), Value::Object(_), Value::Object(_)) =
        (field(op, "p")?, field(op, "od")?, field(op, "oi")?)
    else {
        return None;
    };
    if root.len() != 2 || op.len() != 3 {
        return None;
    }

    let get = |key| field(summary, key);
    let scope = get("scope")?;
    let bake = get("bake")?;
    let (Value::Number(length), Value::Number(0.0)) =
        (get("lengthM")?, get("durationChangeTicks")?)
    else {
        return None;
    };
    match summary.len() {
        5 => {
            if !matches!(get("endCurvatureRadPerM"), Some(Value::Number(k)) if k.is_finite())
                && !matches!(get("endPitchRad"), Some(Value::Number(0.0)))
            {
                return None;
            }
        }
        7 | 8 => {
            let (Value::String(axis), Value::Number(offset), Value::Number(curvature)) =
                (get("axis")?, get("offsetM")?, get("curvatureRadPerM")?)
            else {
                return None;
            };
            let taper = match get("taperM") {
                None if summary.len() == 7 => 0.0,
                Some(Value::Number(taper)) if summary.len() == 8 => *taper,
                _ => return None,
            };
            if !["pitch", "yaw"]
                .into_iter()
                .any(|name| axis.iter().copied().eq(name.encode_utf16()))
                || !offset.is_finite()
                || *offset < 0.0
                || !curvature.is_finite()
                || !(taper >= 0.0 && taper <= *length / 2.0)
            {
                return None;
            }
        }
        _ => return None,
    }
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
    RateArc {
        lane: Lane,
        offset: f64,
        curvature: f64,
        taper: f64,
    },
}

impl Request {
    pub fn parse(args: &[&str]) -> Result<Self, String> {
        let usage = || {
            super::help::command("distance-preview")
                .unwrap()
                .trim_end()
                .to_owned()
        };
        let [start, end, length, profile @ ..] = args else {
            return Err(usage());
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
            profile: match profile {
                ["--level-pitch"] => Profile::LevelPitch,
                ["--rate", axis, offset, curvature, options @ ..] => Profile::RateArc {
                    lane: match *axis {
                        "pitch" => Lane::Pitch,
                        "yaw" => Lane::Yaw,
                        _ => return Err(usage()),
                    },
                    offset: number(offset, "offset in meters")?,
                    curvature: number(curvature, "curvature in rad/m")?,
                    taper: match options {
                        [] => 0.0,
                        ["--taper", m] => number(m, "taper in meters")?,
                        _ => return Err(usage()),
                    },
                },
                [curvature] => Profile::Yaw(number(curvature, "curvature in rad/m")?),
                _ => return Err(usage()),
            },
        };
        if request.start >= request.end || request.length_m <= 0.0 {
            return Err("distance-preview: expected a nonempty scope and positive distance".into());
        }
        Ok(request)
    }

    #[cfg(unix)]
    pub fn words(self) -> Vec<String> {
        let mut words = vec![
            "distance-preview".into(),
            self.start.to_string(),
            self.end.to_string(),
            self.length_m.to_string(),
        ];
        match self.profile {
            Profile::Yaw(k) => words.push(k.to_string()),
            Profile::LevelPitch => words.push("--level-pitch".into()),
            Profile::RateArc {
                lane,
                offset,
                curvature,
                taper,
            } => {
                words.extend([
                    "--rate".into(),
                    lane.name().into(),
                    offset.to_string(),
                    curvature.to_string(),
                ]);
                if taper != 0.0 {
                    words.extend(["--taper".into(), taper.to_string()]);
                }
            }
        }
        words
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
        Profile::RateArc {
            lane,
            offset,
            curvature,
            taper,
        } => bake_scoped_rate_arc(
            document.clone(),
            start..end,
            lane,
            offset,
            length_m,
            curvature,
            taper,
        ),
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
        Profile::RateArc {
            lane,
            offset,
            curvature,
            taper,
        } => {
            if taper != 0.0 {
                metadata["taperM"] = json!(taper);
            }
            metadata["axis"] = json!(lane.name());
            metadata["offsetM"] = json!(offset);
            metadata["curvatureRadPerM"] = json!(curvature);
        }
    }
    Ok(format!(
        "{{\"preview\":{metadata},\"ops\":[{{\"p\":[],\"od\":{},\"oi\":{}}}]}}\n",
        before.trim_end(),
        after.trim_end()
    ))
}
