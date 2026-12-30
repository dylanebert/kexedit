//! Structural proposals on validated v5 documents, without fitting or solving.

use crate::{
    FileRevision, Lane, LaneDocument, Shape, StateError, Transition, parse_unique_json,
    read_lane_document, save_lane_document,
};

#[derive(Debug)]
pub enum EditError {
    InvalidSelection,
    UnsupportedShape,
    NonFiniteControl,
    NotLateral,
    NonzeroBoundary,
    InvalidDocument(StateError),
}

// All newly calculated fields must be finite before reaching the canonical writer.
pub(crate) fn validate_proposal(proposal: &LaneDocument) -> Result<LaneDocument, StateError> {
    let json = parse_unique_json(&save_lane_document(proposal, FileRevision::Unmarked))
        .expect("canonical v5 writer must emit JSON");
    read_lane_document(&json)
}

fn finish(proposal: LaneDocument) -> Result<LaneDocument, EditError> {
    if proposal.transitions.iter().any(|t| {
        !t.to.is_finite() || matches!(t.shape, Shape::Bezier(c) if !c.iter().all(|v| v.is_finite()))
    }) {
        return Err(EditError::NonFiniteControl);
    }
    validate_proposal(&proposal).map_err(EditError::InvalidDocument)
}

// Walk one lane in authored order, pairing each span with its incoming value.
fn spans(doc: &LaneDocument, lane: Lane) -> impl Iterator<Item = (usize, &Transition, f64)> {
    let mut from = doc.initial_lanes[lane as usize].as_ref().map(|s| s.value);
    doc.transitions
        .iter()
        .enumerate()
        .filter(move |(_, t)| t.lane == lane)
        .map_while(move |(i, t)| Some((i, t, from.replace(t.to)?)))
}

fn mix(a: f64, b: f64, u: f64) -> f64 {
    (1.0 - u) * a + u * b
}

fn cubic(t: &Transition, from: f64) -> Result<[f64; 2], EditError> {
    Ok(match t.shape {
        Shape::Bezier(controls) => controls,
        Shape::Preset("linear") => [mix(from, t.to, 1.0 / 3.0), mix(from, t.to, 2.0 / 3.0)],
        Shape::Preset("smoothstep") => [from, t.to],
        Shape::Preset("quadIn") => [from, mix(from, t.to, 1.0 / 3.0)],
        Shape::Preset("quadOut") => [mix(from, t.to, 2.0 / 3.0), t.to],
        Shape::Preset("sineInOut" | "smootherstep") if from == t.to => [from, from],
        Shape::Preset(_) => return Err(EditError::UnsupportedShape),
    })
}

/// Restrict the transition containing `tick` in its interior to two curves.
/// Preserves the entire polynomial (up to floating-point roundoff), not just
/// samples at the cut. Nonconstant sine and smootherstep are not cubic.
pub fn split_transition(
    original: &LaneDocument,
    lane: Lane,
    tick: u64,
) -> Result<LaneDocument, EditError> {
    let tick = tick as f64;
    let (i, t, from) = spans(original, lane)
        .find(|(_, t, _)| t.start < tick && tick < t.end)
        .ok_or(EditError::InvalidSelection)?;
    let [p, q] = cubic(t, from)?;
    let u = (tick - t.start) / (t.end - t.start);
    let [a, b, c] = [mix(from, p, u), mix(p, q, u), mix(q, t.to, u)];
    let [d, e] = [mix(a, b, u), mix(b, c, u)];
    let mut proposal = original.clone();
    proposal.transitions[i] = Transition {
        end: tick,
        to: mix(d, e, u),
        shape: Shape::Bezier([a, d]),
        ..t.clone()
    };
    proposal.transitions.push(Transition {
        start: tick,
        shape: Shape::Bezier([e, c]),
        ..t.clone()
    });
    finish(proposal)
}

/// Give two touching transitions the same derivative at their join, averaging
/// the incoming and outgoing slopes in units per tick. Keeps their knot values,
/// timing and outer derivatives. Refuses gaps and non-cubic curves.
pub fn smooth_join(
    original: &LaneDocument,
    lane: Lane,
    tick: u64,
) -> Result<LaneDocument, EditError> {
    let tick = tick as f64;
    let mut lane = spans(original, lane);
    let (i, left, from) = lane
        .find(|(_, t, _)| t.end == tick)
        .ok_or(EditError::InvalidSelection)?;
    let (j, right, join) = lane
        .next()
        .filter(|(_, t, _)| t.start == tick)
        .ok_or(EditError::InvalidSelection)?;
    let [a, b] = cubic(left, from)?;
    let [c, d] = cubic(right, join)?;
    let l = left.end - left.start;
    let r = right.end - right.start;
    let slope_over_three = 0.5 * ((join - b) / l) + 0.5 * ((c - join) / r);
    let mut proposal = original.clone();
    proposal.transitions[i].shape = Shape::Bezier([a, join - slope_over_three * l]);
    proposal.transitions[j].shape = Shape::Bezier([join + slope_over_three * r, d]);
    finish(proposal)
}

/// Remove the Lateral transitions in `[start, end)`, leaving an implicit,
/// exact zero hold without allocating transition samples for it. Both boundary
/// values must already be zero, and no Lateral transition may straddle a
/// boundary. Other lanes and Lateral commands outside the selection are unchanged.
pub fn zero_lateral_hold(
    original: &LaneDocument,
    start: u64,
    end: u64,
) -> Result<LaneDocument, EditError> {
    let lane = Lane::Yaw;
    let start = start as f64;
    let end = end as f64;
    if start >= end || end > original.length {
        return Err(EditError::InvalidSelection);
    }
    let seed = original.initial_lanes[lane as usize]
        .as_ref()
        .filter(|s| s.quantity == "lateralG")
        .ok_or(EditError::NotLateral)?;
    let (mut incoming, mut outgoing) = (seed.value, seed.value);
    for (_, t, _) in spans(original, lane) {
        if t.end <= start {
            incoming = t.to;
        }
        if t.end <= end {
            outgoing = t.to;
        }
        if t.start < start && start < t.end || t.start < end && end < t.end {
            return Err(EditError::InvalidSelection);
        }
    }
    if incoming != 0.0 || outgoing != 0.0 {
        return Err(EditError::NonzeroBoundary);
    }
    let mut proposal = original.clone();
    proposal
        .transitions
        .retain(|t| t.lane != lane || t.end <= start || t.start >= end);
    finish(proposal)
}
