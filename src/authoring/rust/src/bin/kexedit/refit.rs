use std::fmt::Write as _;

use kexedit_authoring::{
    FileRevision::Unmarked,
    Lane, LaneDocument, Shape, Transition, Value, apply_lane_batch,
    candidate::{PoseError, pose_at, pose_error},
    fit::{self, Stop},
    path::Stations,
    read_edit_ops, save_lane_document, solve_shaped_ride,
};
use kexedit_trajectory_kernel::{
    motion::Prefix,
    publication::{Publication, Verdict},
};

use super::{Failure, file_edit::Ops, input_error, offset, preview, tick};

const MAX_FREE: usize = 4;
const MAX_TIMINGS: usize = 16;
const POLLS: usize = 32;
const MAX_MARCH_STEPS: usize = 32_000_000;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Selection {
    lane: Lane,
    start: usize,
    bounds: (f64, f64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Match {
    Exit,
    Time,
    Distance,
}

#[derive(Debug, PartialEq)]
pub(super) struct Request<'a> {
    proposal: &'a str,
    exit: usize,
    limits: [f64; 3],
    matching: Match,
    free: Vec<Selection>,
    end: Option<(Lane, usize, usize, usize)>,
}

pub(super) fn parse<'a>(proposal: &'a str, mut args: &[&str]) -> Option<Request<'a>> {
    let tick = |s| usize::try_from(tick("refit", Some(s)).ok()?).ok();
    let lane = |s: &str| Lane::ALL.into_iter().find(|l| l.name() == s);
    let mut exit = None;
    let mut limits = None;
    let mut matching = None;
    let mut free: Vec<Selection> = Vec::new();
    let mut end = None;
    while !args.is_empty() {
        args = match args {
            ["--exit", at, rest @ ..] if exit.is_none() => {
                exit = Some(tick(at)?);
                rest
            }
            ["--limits", m, rad, speed, rest @ ..] if limits.is_none() => {
                let values = [
                    offset::parse(m)?,
                    offset::parse(rad)?,
                    offset::parse(speed)?,
                ];
                if values.iter().any(|&x| x < 0.0) {
                    return None;
                }
                limits = Some(values);
                rest
            }
            ["--match", mode, rest @ ..] if matching.is_none() => {
                matching = Some(match *mode {
                    "exit" => Match::Exit,
                    "time" => Match::Time,
                    "distance" => Match::Distance,
                    _ => return None,
                });
                rest
            }
            ["--free", l, start, lo, hi, rest @ ..] if free.len() < MAX_FREE => {
                let (lane, start) = (lane(l)?, tick(start)?);
                let (lo, hi) = (offset::parse(lo)?, offset::parse(hi)?);
                if lo > hi
                    || !(hi - lo).is_finite()
                    || free.iter().any(|f| (f.lane, f.start) == (lane, start))
                {
                    return None;
                }
                free.push(Selection {
                    lane,
                    start,
                    bounds: (lo, hi),
                });
                rest
            }
            ["--end", l, start, lo, hi, rest @ ..] if end.is_none() => {
                let (lo, hi) = (tick(lo)?, tick(hi)?);
                if hi.checked_sub(lo)? >= MAX_TIMINGS {
                    return None;
                }
                end = Some((lane(l)?, tick(start)?, lo, hi));
                rest
            }
            _ => return None,
        };
    }
    if free.is_empty() && end.is_none() {
        return None;
    }
    Some(Request {
        proposal,
        exit: exit?,
        limits: limits?,
        matching: matching.unwrap_or(Match::Exit),
        free,
        end,
    })
}

fn hand(original: &LaneDocument, path: &str) -> Result<LaneDocument, String> {
    let ops = read_edit_ops(&Ops::File(path).text()?)?;
    let Value::Array(components) = ops.get(ops.root()) else {
        unreachable!()
    };
    apply_lane_batch(original, &ops, components)
        .map(|(doc, _)| doc)
        .map_err(|reason| String::from_utf16_lossy(&reason))
}

fn same_transition(a: &Transition, b: &Transition) -> bool {
    let same = |a: f64, b: f64| a.to_bits() == b.to_bits();
    same(a.start, b.start)
        && same(a.end, b.end)
        && same(a.to, b.to)
        && match (&a.shape, &b.shape) {
            (Shape::Preset(a), Shape::Preset(b)) => a == b,
            (Shape::Bezier(a), Shape::Bezier(b)) => same(a[0], b[0]) && same(a[1], b[1]),
            _ => false,
        }
}

// Check authored suffixes, including the value entering the first remaining
// transition (or the final hold). Equal suffix commands alone are insufficient.
fn check_suffix(original: &LaneDocument, other: &LaneDocument, exit: usize) -> Result<(), String> {
    if exit as f64 == original.length {
        return Ok(());
    }
    for lane in Lane::ALL {
        fn tail(doc: &LaneDocument, lane: Lane, exit: usize) -> (Option<u64>, Vec<&Transition>) {
            let mut incoming = doc.initial_lanes[lane as usize]
                .as_ref()
                .map(|seed| seed.value.to_bits());
            let mut remaining = Vec::new();
            for t in doc.transitions.iter().filter(|t| t.lane == lane) {
                if t.end <= exit as f64 {
                    incoming = Some(t.to.to_bits());
                } else {
                    remaining.push(t);
                }
            }
            (incoming, remaining)
        }
        let (a, b) = (tail(original, lane, exit), tail(other, lane, exit));
        if a.0 != b.0
            || a.1.len() != b.1.len()
            || !a.1.into_iter().zip(b.1).all(|(a, b)| same_transition(a, b))
        {
            return Err(format!(
                "{} controls at or after exit tick {exit} change, including inherited values",
                lane.name()
            ));
        }
    }
    Ok(())
}

#[derive(Debug)]
struct Controls {
    indices: Vec<usize>,
    timing: Option<usize>,
    ticks: Vec<usize>,
}

impl Controls {
    fn select(hand: &LaneDocument, request: &Request) -> Result<Self, String> {
        let index = |lane: Lane, start: usize| {
            hand.transitions
                .iter()
                .position(|t| t.lane == lane && t.start == start as f64)
                .ok_or_else(|| format!("no hand transition at {} {start}", lane.name()))
        };
        let next = |i| {
            let t: &Transition = &hand.transitions[i];
            hand.transitions[i + 1..]
                .iter()
                .find(|other| other.lane == t.lane)
        };
        let mut indices = Vec::new();
        for free in &request.free {
            let i = index(free.lane, free.start)?;
            let t = &hand.transitions[i];
            let (lo, hi) = free.bounds;
            if !(lo..=hi).contains(&t.to) {
                return Err(format!(
                    "{} {} hand target {} is outside its bounds",
                    free.lane.name(),
                    free.start,
                    t.to
                ));
            }
            if t.end > request.exit as f64
                || (lo != hi
                    && request.exit as f64 != hand.length
                    && next(i).is_none_or(|n| n.end > request.exit as f64))
            {
                return Err(format!(
                    "{} {} target bounds can affect controls after exit tick {} (hold or next transition)",
                    free.lane.name(),
                    free.start,
                    request.exit
                ));
            }
            indices.push(i);
        }
        let (timing, ticks) = if let Some((lane, start, lo, hi)) = request.end {
            let i = index(lane, start)?;
            let seed = hand.transitions[i].end as usize;
            if lo <= start
                || !(lo..=hi).contains(&seed)
                || hi > request.exit
                || next(i).is_some_and(|n| hi as f64 > n.start)
            {
                return Err("end bounds must contain the hand end, follow the start, and not pass the next start or exit".into());
            }
            // Keep the hand timing first so ties do not change timing.
            (
                Some(i),
                std::iter::once(seed)
                    .chain((lo..=hi).filter(|&t| t != seed))
                    .collect(),
            )
        } else {
            (None, vec![0])
        };
        let varying = request
            .free
            .iter()
            .filter(|f| f.bounds.0 != f.bounds.1)
            .count();
        let trials = 2 + ticks.len() * (1 + 2 * varying * POLLS);
        if (hand.length as usize) > MAX_MARCH_STEPS / trials {
            return Err("search exceeds the 32000000-step replay budget; narrow the timing range or select fewer targets".into());
        }
        Ok(Self {
            indices,
            timing,
            ticks,
        })
    }

    fn build(&self, hand: &LaneDocument, values: &[f64], end: usize) -> LaneDocument {
        // Selection validates all intervals. Only these fields can change;
        // starts, canonical order, and every unselected target remain fixed.
        let mut doc = hand.clone();
        for (&i, &value) in self.indices.iter().zip(values) {
            doc.transitions[i].to = value;
        }
        if let Some(i) = self.timing {
            doc.transitions[i].end = end as f64;
        }
        doc
    }
}

struct Reference<'a> {
    replay: &'a Publication,
    exit: usize,
    limits: PoseError,
    matching: Match,
}

#[derive(Clone, Copy)]
struct Score {
    exit: PoseError,
    preference: f64,
}

impl Reference<'_> {
    fn measure(&self, actual: &Publication) -> Result<Score, String> {
        let compare = |i| {
            pose_error(
                pose_at(self.replay, i).unwrap(),
                pose_at(actual, i).unwrap(),
            )
        };
        let exit = compare(self.exit);
        let stations = if self.matching == Match::Distance {
            let stations = Stations::through_tick(actual, self.exit)
                .map_err(|e| format!("candidate distance correspondence: {e:?}"))?;
            if stations.length() < station(self.replay, self.exit) {
                return Err(
                    "candidate does not reach the original exit station by the fixed exit tick"
                        .into(),
                );
            }
            Some(stations)
        } else {
            None
        };
        let preference = match self.matching {
            Match::Exit => self.penalty(exit, true),
            Match::Time | Match::Distance => {
                (0..=self.exit)
                    .map(|i| {
                        let e = if let Some(stations) = &stations {
                            pose_error(
                                pose_at(self.replay, i).unwrap(),
                                stations.at(station(self.replay, i)).unwrap(),
                            )
                        } else {
                            compare(i)
                        };
                        self.penalty(e, stations.is_none())
                    })
                    .sum::<f64>()
                    / (self.exit + 1) as f64
            }
        };
        Ok(Score { exit, preference })
    }

    // Bounded, dimensionless component errors. Use a physical unit as scale
    // for a zero limit; zero still means exact equality for the requirement.
    fn penalty(&self, e: PoseError, speed: bool) -> f64 {
        let component =
            |error: f64, limit: f64| error / (error + if limit == 0.0 { 1.0 } else { limit });
        let position = component(e.meters, self.limits.meters);
        let angle = component(e.radians, self.limits.radians);
        if speed {
            (position + angle + component(e.meters_per_second, self.limits.meters_per_second)) / 3.0
        } else {
            (position + angle) / 2.0
        }
    }

    fn cost(&self, score: Score) -> f64 {
        if score.exit.within(self.limits) {
            score.preference
        } else {
            let e = score.exit;
            // Guide failed trials toward the limits, but never prefer one over
            // a candidate that meets all three requirements.
            let excess = PoseError {
                meters: (e.meters - self.limits.meters).max(0.0),
                radians: (e.radians - self.limits.radians).max(0.0),
                meters_per_second: (e.meters_per_second - self.limits.meters_per_second).max(0.0),
            };
            2.0 + self.penalty(excess, true)
        }
    }
}

fn station(replay: &Publication, tick: usize) -> f64 {
    f64::from(replay.rows[tick].distance) - f64::from(replay.rows[0].distance)
}

// Compare authored spans and their incoming values, not solved motion.
// Sweep transition/hold boundaries rather than materializing each tick.
fn affected(a: &LaneDocument, b: &LaneDocument, lane: Lane) -> Vec<preview::Window> {
    let length = a.length as usize;
    let Some(seed) = &a.initial_lanes[lane as usize] else {
        return Vec::new();
    };
    let mut a = a.transitions.iter().filter(|t| t.lane == lane).peekable();
    let mut b = b.transitions.iter().filter(|t| t.lane == lane).peekable();
    let (mut from_a, mut from_b) = (seed.value.to_bits(), seed.value.to_bits());
    let mut at = 0;
    let mut windows: Vec<preview::Window> = Vec::new();
    while at < length {
        let boundary = |t: Option<&&Transition>| {
            t.map_or(length, |t| {
                if t.start as usize <= at {
                    t.end as usize
                } else {
                    t.start as usize
                }
            })
        };
        let end = boundary(a.peek()).min(boundary(b.peek()));
        let left = a.peek().copied().filter(|t| t.start as usize <= at);
        let right = b.peek().copied().filter(|t| t.start as usize <= at);
        let changed = from_a != from_b
            || match (left, right) {
                (None, None) => false,
                (Some(l), Some(r)) => !same_transition(l, r),
                _ => true,
            };
        if changed {
            if let Some(w) = windows.last_mut().filter(|w| w.end == at) {
                w.end = end;
            } else {
                windows.push(preview::Window {
                    lane,
                    start: at,
                    end,
                });
            }
        }
        if let Some(t) = left.filter(|t| t.end as usize == end) {
            from_a = t.to.to_bits();
            a.next();
        }
        if let Some(t) = right.filter(|t| t.end as usize == end) {
            from_b = t.to.to_bits();
            b.next();
        }
        at = end;
    }
    windows
}

fn report_changes(
    out: &mut String,
    a_label: &str,
    a: &LaneDocument,
    b_label: &str,
    b: &LaneDocument,
) {
    writeln!(out, "Affected steps ({a_label} -> {b_label}):").unwrap();
    let mut any = false;
    for lane in Lane::ALL {
        let windows = affected(a, b, lane);
        if windows.is_empty() {
            continue;
        }
        any = true;
        let quantity = a.initial_lanes[lane as usize].as_ref().unwrap().quantity;
        let [left, right] = [a, b].map(|doc| {
            doc.transitions
                .iter()
                .filter(|t| t.lane == lane)
                .collect::<Vec<_>>()
        });
        for window in windows {
            writeln!(
                out,
                "{} ({quantity}) [{}, {})",
                lane.name(),
                window.start,
                window.end
            )
            .unwrap();
            for (label, commands) in [(a_label, &left), (b_label, &right)] {
                let lo = commands.partition_point(|t| t.end as usize <= window.start);
                let hi = commands.partition_point(|t| (t.start as usize) < window.end);
                preview::report_commands(out, label, commands[lo..hi].iter().copied());
            }
        }
    }
    if !any {
        out.push_str("  none\n");
    }
}

#[derive(Default)]
struct Rejections {
    count: usize,
    first: String,
}

impl Rejections {
    fn record(&mut self, error: &TrialError, end: Option<usize>, values: &[f64]) {
        self.count += 1;
        if self.count != 1 {
            return;
        }
        let out = &mut self.first;
        if let Some(end) = end {
            writeln!(out, "First sample: end {end}, targets {values:?}").unwrap();
        } else {
            writeln!(out, "First sample: targets {values:?}").unwrap();
        }
        match error {
            TrialError::Refused(prefix) => {
                preview::replay_prefix(out, "Rejected trial", Ok(prefix))
            }
            TrialError::Solve(error) => writeln!(out, "Native evaluation error: {error}").unwrap(),
            TrialError::Measure(error) => writeln!(out, "Correspondence refused: {error}").unwrap(),
        }
    }

    fn report(&self, out: &mut String, label: &str) {
        writeln!(out, "{label}: {}", self.count).unwrap();
        out.push_str(&self.first);
    }
}

pub(super) fn run(
    original: &LaneDocument,
    request: Request<'_>,
    ops_out: Option<&str>,
) -> Result<String, Failure> {
    run_fit(original, request, ops_out).map_err(|error| input_error(format!("refit: {error}")))
}

fn run_fit(
    original: &LaneDocument,
    request: Request<'_>,
    ops_out: Option<&str>,
) -> Result<String, String> {
    let hand = hand(original, request.proposal)?;
    let non_transitions = |doc: &LaneDocument| {
        let mut doc = doc.clone();
        doc.transitions.clear();
        save_lane_document(&doc, Unmarked)
    };
    if non_transitions(original) != non_transitions(&hand) {
        return Err("proposal may change only transitions".into());
    }
    if request.exit == 0 || request.exit as f64 > original.length {
        return Err("exit must be a positive tick within the ride".into());
    }
    check_suffix(original, &hand, request.exit)?;
    let controls = Controls::select(&hand, &request)?;
    let before = solve_shaped_ride(original).map(|r| r.prefix);
    let proposed = solve_shaped_ride(&hand).map(|r| r.prefix);
    let mut out = String::new();
    let [meters, radians, meters_per_second] = request.limits;
    let l = PoseError {
        meters,
        radians,
        meters_per_second,
    };
    writeln!(
        out,
        "Required at fixed tick {}: <= {} m, {} rad, {} m/s",
        request.exit, l.meters, l.radians, l.meters_per_second
    )
    .unwrap();
    let preference = match request.matching {
        Match::Exit => "exit pose and speed",
        Match::Time => "pose and speed at matching ticks through exit",
        Match::Distance => "pose at matching original heartline stations through exit (no speed)",
    };
    writeln!(out, "Preference: {preference}").unwrap();
    writeln!(
        out,
        "Scope: authored controls unchanged from tick {} onward",
        request.exit
    )
    .unwrap();
    for f in &request.free {
        writeln!(
            out,
            "Free target: {} {} in [{}, {}]",
            f.lane.name(),
            f.start,
            f.bounds.0,
            f.bounds.1
        )
        .unwrap();
    }
    if let Some((lane, start, lo, hi)) = request.end {
        writeln!(
            out,
            "Free end tick: {} {start} in [{lo}, {hi}]",
            lane.name()
        )
        .unwrap();
    }
    report_changes(&mut out, "Original", original, "Hand", &hand);
    preview::replay(&mut out, "Original", &before);
    preview::replay(&mut out, "Hand", &proposed);
    preview::errors(&mut out, request.exit, &before, &proposed);
    let complete = |r: &Result<Prefix, String>| matches!(r, Ok(p) if matches!(p.trajectory.verdict, Verdict::Complete));
    if !complete(&before) || !complete(&proposed) {
        out.push_str("Original or hand replay refused; no operations exported.\n");
        return Ok(out);
    }
    let reference = Reference {
        replay: &before.as_ref().unwrap().trajectory,
        exit: request.exit,
        limits: l,
        matching: request.matching,
    };
    if request.matching == Match::Distance {
        if let Err(e) = Stations::through_tick(reference.replay, request.exit) {
            writeln!(
                out,
                "Original distance correspondence refused: {e:?}; no operations exported."
            )
            .unwrap();
            return Ok(out);
        }
    }
    let hand_score = reference.measure(&proposed.as_ref().unwrap().trajectory);
    match &hand_score {
        Ok(s) => writeln!(
            out,
            "Hand preference score: {}; within limits: {}",
            s.preference,
            s.exit.within(l)
        ),
        Err(e) => writeln!(out, "Hand preference unavailable: {e}"),
    }
    .unwrap();
    let bounds: Vec<_> = request.free.iter().map(|f| f.bounds).collect();
    let seed: Vec<_> = controls
        .indices
        .iter()
        .map(|&i| hand.transitions[i].to)
        .collect();
    let (mut trials, mut limited) = (0, 0);
    let [mut native, mut evaluation, mut correspondence] =
        std::array::from_fn(|_| Rejections::default());
    let mut best = None;
    for (timing_index, &end) in controls.ticks.iter().enumerate() {
        let result = fit::search(&bounds, &seed, 1e-5, POLLS, |values| {
            let sample = if timing_index == 0 && values == seed {
                hand_score
                    .as_ref()
                    .map(|&score| (hand.clone(), score, None))
                    .map_err(|e| TrialError::Measure(e.clone()))
            } else {
                trial(&controls, &hand, values, end, &reference)
                    .map(|(doc, (score, prefix))| (doc, score, Some(prefix)))
            };
            sample
                .inspect_err(|error| {
                    let failures = match error {
                        TrialError::Measure(_) => &mut correspondence,
                        TrialError::Refused(_) => &mut native,
                        TrialError::Solve(_) => &mut evaluation,
                    };
                    failures.record(error, controls.timing.map(|_| end), values);
                })
                .map(|candidate| (reference.cost(candidate.1), candidate))
                .map_err(|_| ())
        })
        .map_err(str::to_owned)?;
        trials += result.evaluations;
        limited += usize::from(result.stop == Stop::PollLimit);
        if let Some((_, cost, candidate)) = result.best {
            if best.as_ref().is_none_or(|(old, _)| cost < *old) {
                best = Some((cost, candidate));
            }
        }
    }
    writeln!(
        out,
        "Search: {} timings, {trials} samples (includes hand), {limited} poll limits",
        controls.ticks.len()
    )
    .unwrap();
    native.report(&mut out, "Native trial refusals");
    evaluation.report(&mut out, "Native evaluation failures");
    correspondence.report(&mut out, "Correspondence failures");
    let Some((_, (fitted, score, prefix))) = best else {
        out.push_str("No candidate could be scored; no operations exported.\n");
        return Ok(out);
    };
    check_suffix(original, &fitted, request.exit)?;
    let fitted_replay = prefix.map(Ok);
    let fitted_replay = fitted_replay.as_ref().unwrap_or(&proposed);
    report_changes(&mut out, "Hand", &hand, "Fitted", &fitted);
    preview::replay(&mut out, "Fitted", fitted_replay);
    preview::errors(&mut out, request.exit, &before, fitted_replay);
    let pass = score.exit.within(l);
    writeln!(
        out,
        "Fitted preference score: {}; within limits: {pass}",
        score.preference
    )
    .unwrap();
    if !pass {
        out.push_str("Search did not meet the exit limits; no operations exported.\n");
    } else if let Some(path) = ops_out {
        preview::export(path, original, &fitted).map_err(|(_, error)| error)?;
        writeln!(out, "Operations written: {path}").unwrap();
    }
    Ok(out)
}

enum TrialError {
    Solve(String),
    Refused(Box<Prefix>),
    Measure(String),
}

fn trial(
    controls: &Controls,
    hand: &LaneDocument,
    values: &[f64],
    end: usize,
    reference: &Reference,
) -> Result<(LaneDocument, (Score, Prefix)), TrialError> {
    let doc = controls.build(hand, values, end);
    // Retain the same native prefix used for scoring for the downstream report.
    let prefix = solve_shaped_ride(&doc).map_err(TrialError::Solve)?.prefix;
    if !matches!(prefix.trajectory.verdict, Verdict::Complete) {
        return Err(TrialError::Refused(Box::new(prefix)));
    }
    let score = reference
        .measure(&prefix.trajectory)
        .map_err(TrialError::Measure)?;
    Ok((doc, (score, prefix)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kexedit_authoring::{SavedRide, open_saved_ride, pullout::merge_normal_rises};

    fn pullout() -> (LaneDocument, LaneDocument) {
        let SavedRide::Shaped(original) =
            open_saved_ride(include_str!("../../../examples/pullout.kex")).unwrap()
        else {
            panic!("expected shaped ride")
        };
        let hand = merge_normal_rises(&original, 15, 95, 3.04).unwrap();
        (original, hand)
    }

    #[test]
    fn refit_affected_intervals_include_inherited_input_but_not_the_rest_of_the_lane() {
        let (original, hand) = pullout();
        let intervals = |a, b, lane| {
            affected(a, b, lane)
                .into_iter()
                .map(|w| (w.start, w.end))
                .collect::<Vec<_>>()
        };
        assert_eq!(intervals(&original, &hand, Lane::Pitch), [(15, 125)]);
        assert!(intervals(&original, &hand, Lane::Yaw).is_empty());
        let mut retimed = hand.clone();
        retimed.transitions[0].end = 84.0;
        assert_eq!(intervals(&hand, &retimed, Lane::Pitch), [(15, 95)]);
    }

    #[test]
    fn refit_timing_and_scope_controls() {
        let (original, hand) = pullout();
        assert!(
            check_suffix(&original, &hand, 105)
                .unwrap_err()
                .contains("inherited")
        );
        check_suffix(&original, &hand, 125).unwrap();
        let mut request = parse(
            "hand.json",
            &[
                "--exit", "125", "--limits", ".03", ".004", ".015", "--free", "pitch", "15", "2.5",
                "3.5", "--end", "pitch", "15", "80", "95",
            ],
        )
        .unwrap();
        let controls = Controls::select(&hand, &request).unwrap();
        assert_eq!(
            controls.ticks,
            std::iter::once(95).chain(80..95).collect::<Vec<_>>()
        );
        assert_eq!(controls.indices, [0]);
        let trial = controls.build(&hand, &[2.9], 84);
        assert_eq!(trial.transitions.len(), hand.transitions.len());
        assert_eq!(
            (trial.transitions[0].to, trial.transitions[0].end),
            (2.9, 84.0)
        );
        assert!(
            trial.transitions[1..]
                .iter()
                .zip(&hand.transitions[1..])
                .all(|(a, b)| same_transition(a, b))
        );
        check_suffix(&original, &trial, 125).unwrap();
        request.exit = 110;
        assert!(
            Controls::select(&hand, &request)
                .unwrap_err()
                .contains("hold or next transition")
        );
        request.exit = 125;
        request.end = Some((Lane::Pitch, 15, 91, 106));
        assert!(
            Controls::select(&hand, &request)
                .unwrap_err()
                .contains("next start")
        );
        request.end = Some((Lane::Pitch, 15, 80, 94));
        assert!(
            Controls::select(&hand, &request)
                .unwrap_err()
                .contains("contain the hand end")
        );
    }

    #[test]
    fn refit_parser_rejects_unbounded_or_ambiguous_controls() {
        for extra in [
            vec![],
            vec!["--end", "pitch", "15", "79", "95"],
            vec!["--end", "pitch", "15", "80.5", "95"],
            vec!["--free", "pitch", "15", "NaN", "3.5"],
            vec!["--free", "yaw", "15", "3.5", "3.0"],
            vec![
                "--free", "yaw", "15", "0", "1", "--free", "yaw", "15", "0", "1",
            ],
            vec!["--end", "pitch", "15", "80", "95", "--match", "nearest"],
        ] {
            let mut args = vec!["--exit", "125", "--limits", ".03", ".004", ".015"];
            args.extend(extra);
            assert!(parse("hand.json", &args).is_none(), "accepted {args:?}");
        }
    }

    #[test]
    fn refit_recovers_only_with_retiming_and_checks_limits_separately() {
        let (original, hand) = pullout();
        let prefix = solve_shaped_ride(&original).unwrap().prefix;
        let mut request = parse(
            "hand.json",
            &[
                "--exit", "125", "--limits", ".03", ".004", ".015", "--free", "pitch", "15", "2.5",
                "3.5", "--end", "pitch", "15", "80", "95",
            ],
        )
        .unwrap();
        let reference = Reference {
            replay: &prefix.trajectory,
            exit: 125,
            matching: Match::Exit,
            limits: PoseError {
                meters: 0.03,
                radians: 0.004,
                meters_per_second: 0.015,
            },
        };
        let search = |controls: &Controls, end| {
            fit::search(&[request.free[0].bounds], &[3.04], 1e-5, POLLS, |values| {
                let (doc, (score, _)) = trial(controls, &hand, values, end, &reference)?;
                Ok::<_, TrialError>((reference.cost(score), (doc, score)))
            })
            .unwrap()
            .best
            .unwrap()
            .2
        };
        let controls = Controls::select(&hand, &request).unwrap();
        let (fixed, bad) = search(&controls, 95);
        assert_eq!(fixed.transitions[0].end, 95.0);
        assert!(
            !bad.exit.within(reference.limits),
            "fixed timing: {:?}",
            bad.exit
        );
        let (fitted, good) = search(&controls, 84);
        assert_eq!(fitted.transitions[0].end, 84.0);
        assert!(
            good.exit.within(reference.limits),
            "retiming: {:?}",
            good.exit
        );
        let exact = PoseError {
            meters: 0.0,
            radians: 0.0,
            meters_per_second: 0.0,
        };
        assert!(!good.exit.within(exact));
        assert!(
            reference.cost(Score {
                preference: 1.0,
                ..good
            }) < reference.cost(Score {
                preference: 0.0,
                ..bad
            })
        );
        request.matching = Match::Distance;
        let distance = Reference {
            matching: request.matching,
            ..reference
        };
        let timed = Reference {
            matching: Match::Time,
            ..reference
        };
        let actual = solve_shaped_ride(&fitted).unwrap().prefix.trajectory;
        let by_distance = distance.measure(&actual).unwrap();
        let by_time = timed.measure(&actual).unwrap();
        assert_ne!(by_distance.preference, by_time.preference);
        assert_eq!(
            by_distance.exit.meters.to_bits(),
            by_time.exit.meters.to_bits()
        );
    }
}
