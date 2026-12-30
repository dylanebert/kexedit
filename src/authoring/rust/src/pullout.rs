//! A structural proposal, independent of how its parameters are fitted.

use crate::{
    FileRevision, Lane, LaneDocument, Shape, StateError, parse_unique_json, read_lane_document,
    save_lane_document,
};

#[derive(Debug)]
pub enum PulloutError {
    NotTwoNormalRises,
    InvalidPeak,
    InvalidDocument(StateError),
}

/// From a validated v5 document, replace the Normal transition starting at
/// `start` and the next Normal transition with one linear rise. Both selected
/// targets must rise from their preceding values; other lanes may interleave.
/// All unselected transitions stay authored as before. A different peak does
/// affect the implicit hold and the entry value of the next Normal transition.
pub fn merge_normal_rises(
    original: &LaneDocument,
    start: u32,
    peak_tick: u32,
    peak_g: f64,
) -> Result<LaneDocument, PulloutError> {
    let Some(seed) = original.initial_lanes[Lane::Pitch as usize]
        .as_ref()
        .filter(|seed| seed.quantity == "normalG")
    else {
        return Err(PulloutError::NotTwoNormalRises);
    };
    let mut pitch = original
        .transitions
        .iter()
        .enumerate()
        .filter(|(_, t)| t.lane == Lane::Pitch);
    let mut from = seed.value;
    let (first, rise) = loop {
        let Some((index, transition)) = pitch.next() else {
            return Err(PulloutError::NotTwoNormalRises);
        };
        if transition.start == f64::from(start) {
            break (index, transition);
        }
        from = transition.to;
    };
    let Some((second, next)) = pitch.next() else {
        return Err(PulloutError::NotTwoNormalRises);
    };
    if !(from < rise.to && rise.to < next.to) {
        return Err(PulloutError::NotTwoNormalRises);
    }
    if !peak_g.is_finite() || peak_g <= from {
        return Err(PulloutError::InvalidPeak);
    }
    let mut proposed = original.clone();
    proposed.transitions.remove(second);
    let replacement = &mut proposed.transitions[first];
    replacement.end = f64::from(peak_tick);
    replacement.to = peak_g;
    replacement.shape = Shape::Preset("linear");
    let json = parse_unique_json(&save_lane_document(&proposed, FileRevision::Unmarked))
        .expect("canonical v5 writer must emit JSON");
    read_lane_document(&json).map_err(PulloutError::InvalidDocument)
}
