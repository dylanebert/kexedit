use kexedit_authoring::{FileRevision, SavedRide, bake_scoped_yaw, save_lane_document};
use serde_json::json;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Request {
    start: usize,
    end: usize,
    length_m: f64,
    end_curvature: f64,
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
            end_curvature: number(curvature, "curvature in rad/m")?,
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
            self.end_curvature.to_string(),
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
        end_curvature,
    } = request;
    let (baked, crossing) = bake_scoped_yaw(document.clone(), start..end, length_m, end_curvature)
        .map_err(|error| format!("distance-preview: {error}"))?;
    let before = save_lane_document(document, FileRevision::Unmarked);
    let after = save_lane_document(&baked, FileRevision::Unmarked);
    // Guard the entire base (including upstream speed) in the same batch as
    // the write. Embed raw canonical numbers, including signed zero.
    let metadata = json!({
        "scope": [start, end],
        "bake": [start, crossing],
        "lengthM": length_m,
        "endCurvatureRadPerM": end_curvature,
        "durationChangeTicks": 0,
    });
    Ok(format!(
        "{{\"preview\":{metadata},\"ops\":[{{\"p\":[],\"od\":{},\"oi\":{}}}]}}\n",
        before.trim_end(),
        after.trim_end()
    ))
}
