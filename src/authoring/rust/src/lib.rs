#[cfg(feature = "motion")]
pub mod candidate;
#[cfg(feature = "motion")]
pub mod distance;
mod edit;
mod envelope;
#[cfg(feature = "ffi")]
mod ffi;
#[cfg(feature = "motion")]
pub mod fit;
#[cfg(feature = "motion")]
pub mod path;
mod json;
mod lane_document;
mod legacy_document;
mod legacy_save;
#[cfg(feature = "motion")]
pub mod pullout;
mod sampled_document;
mod save;
mod state;
#[cfg(feature = "motion")]
pub mod structural;
mod unity;

/// Normalize binary Unity graphs at the file boundary. JSON stays borrowed.
pub fn ride_text(
    bytes: &[u8],
) -> Result<(std::borrow::Cow<'_, str>, Option<&'static str>), &'static str> {
    if matches!(bytes, [2..=7, 0, 0, 0, ..]) {
        let (doc, warning) = unity::convert(bytes)?;
        return Ok((
            save_sampled_document(&doc, FileRevision::Stamped).into(),
            Some(warning),
        ));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "ride text: expected UTF-8")?;
    Ok((text.into(), None))
}

pub use edit::{
    ComponentError, ComponentRefusal, LaneBatchError, apply_components, apply_lane_batch,
    apply_lane_batch_detailed, read_edit_ops, serialize_edit_inverse,
};
pub use envelope::{EnvelopeError, FileRevision, MotionVersion, RideEnvelope, read_ride_envelope};

pub use json::{Json, Node, ReadError, Value, parse_unique_json};
pub use lane_document::{
    Energy, Lane, LaneDocument, LaneSeed, Shape, Transition, read_lane_document,
};
pub use legacy_document::{
    BodyRateSpan, HandoffParameters, HandoffSpan, KeyEase, LegacyKey, LegacyRollTransition,
    LegacySpan, LegacyTargetKey, LegacyTargetTransition, LegacyV1Document, LegacyV2Document,
    LegacyV3Document, LegacyV4Document, TargetShape, read_legacy_v1_document,
    read_legacy_v2_document, read_legacy_v3_document, read_legacy_v4_document,
};
pub use legacy_save::{
    save_legacy_v1_document, save_legacy_v2_document, save_legacy_v3_document,
    save_legacy_v4_document,
};
pub use sampled_document::{
    AccelerationLimit, RegionSamples, SampledDocument, SampledRegion, read_sampled_document,
};
pub use save::{save_lane_document, save_sampled_document};
pub use state::{InitialState, RideConstants, RideState, StateError, read_state};

#[cfg(feature = "motion")]
mod legacy_ride;
#[cfg(feature = "motion")]
pub use legacy_ride::{LegacyPrescriptions, LegacyRide};
#[cfg(feature = "motion")]
mod ride;
#[cfg(feature = "motion")]
mod saved_ride;
#[cfg(feature = "motion")]
pub use saved_ride::{SavedRide, open_saved_ride};
#[cfg(feature = "motion")]
mod sampled_ride;
#[cfg(feature = "motion")]
pub use sampled_ride::{SampledPrescription, resolve_sampled_ride, solve_sampled_ride};
#[cfg(feature = "motion")]
mod shaped_ride;
#[cfg(feature = "motion")]
pub use shaped_ride::{read_shaped_prescriptions, solve_shaped_ride};
