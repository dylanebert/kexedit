//! Fit force controls to timed heartline poses or measured rail pairs.

pub mod defect;
pub mod guide;

use crate::{
    Lane, LaneDocument, Shape as SpanShape, Transition, read_shaped_prescriptions, ride::source,
};
use kexedit_trajectory_kernel::{
    State, march, motion,
    policy::{Intent, Refusal, Shape},
    prescriptions,
    publication::Verdict,
};

/// Heartline pose in the motion core's world frame: meters and a unit
/// quaternion in (x, y, z, w) order, with local -Z forward and +Y up.
#[derive(Clone, Copy)]
pub struct Pose {
    pub position: [f64; 3],
    pub rotation: [f64; 4],
}

/// Ordered left/right rail picks in world meters, with a section-local tick hint.
pub struct RailPair {
    pub left: [f64; 3],
    pub right: [f64; 3],
    pub tick_hint: f64,
}

#[derive(Debug)]
pub struct RailProjection {
    /// Index of the segment's starting arrival in the supplied path.
    pub segment: usize,
    pub fraction: f64,
    /// Unit tangent of the offset midpoint chord, pointing toward the next arrival.
    pub tangent: [f64; 3],
    /// Predicted minus measured midpoint, in world meters.
    pub midpoint_residual: [f64; 3],
    /// Linearly interpolated local +X minus the measured unit left-to-right axis.
    /// Neither renormalized nor projected out of the along-track direction.
    pub axis_residual: [f64; 3],
}

/// Project each pair independently onto consecutive heartline arrivals, starting
/// at local tick zero. `heart_to_rail_m` is the signed offset along local +Y.
/// Search segment starts within `radius_ticks` of the hint truncated toward zero,
/// clipping both bounds to the path. Equal distances prefer the earlier segment.
/// Results preserve pair order. Returns `None` for invalid inputs (including a
/// path with fewer than two poses or coincident picks) or a window without a
/// usable rail midpoint chord.
pub fn project_rail_pairs(
    path: &[Pose],
    heart_to_rail_m: f64,
    pairs: &[RailPair],
    radius_ticks: usize,
) -> Option<Vec<RailProjection>> {
    let last = path.len().checked_sub(2)?;
    if !heart_to_rail_m.is_finite() || !path.iter().all(valid_pose) {
        return None;
    }
    let rails: Vec<_> = path
        .iter()
        .map(|pose| {
            let length = norm(pose.rotation);
            let [x, y, z, w] = pose.rotation.map(|v| v / length);
            let up = [
                2.0 * (x * y - z * w),
                1.0 - 2.0 * (x * x + z * z),
                2.0 * (y * z + x * w),
            ];
            let right = [
                1.0 - 2.0 * (y * y + z * z),
                2.0 * (x * y + z * w),
                2.0 * (x * z - y * w),
            ];
            let center =
                std::array::from_fn::<_, 3, _>(|i| pose.position[i] + heart_to_rail_m * up[i]);
            (center, right)
        })
        .collect();
    pairs
        .iter()
        .map(|pair| {
            if !pair.tick_hint.is_finite() {
                return None;
            }
            let midpoint = std::array::from_fn::<_, 3, _>(|i| 0.5 * (pair.left[i] + pair.right[i]));
            let axis = std::array::from_fn::<_, 3, _>(|i| pair.right[i] - pair.left[i]);
            let length = norm(axis);
            if !length.is_finite() || length == 0.0 {
                return None;
            }
            let hint = pair.tick_hint.trunc();
            let first = (hint - radius_ticks as f64).clamp(0.0, last as f64) as usize;
            let end = (hint + radius_ticks as f64).clamp(0.0, last as f64) as usize;
            let mut best = None;
            let mut best_distance = f64::INFINITY;
            for segment in first..=end {
                let (center, right) = rails[segment];
                let (next_center, next_right) = rails[segment + 1];
                let delta = std::array::from_fn::<_, 3, _>(|i| next_center[i] - center[i]);
                let squared = dot(&delta, &delta);
                if squared == 0.0 || !squared.is_finite() {
                    continue;
                }
                let offset = std::array::from_fn::<_, 3, _>(|i| midpoint[i] - center[i]);
                let fraction = (dot(&offset, &delta) / squared).clamp(0.0, 1.0);
                let miss = std::array::from_fn::<_, 3, _>(|i| offset[i] - fraction * delta[i]);
                let distance = dot(&miss, &miss);
                if distance < best_distance {
                    best_distance = distance;
                    best = Some(RailProjection {
                        segment,
                        fraction,
                        tangent: delta.map(|v| v / squared.sqrt()),
                        midpoint_residual: std::array::from_fn(|i| {
                            center[i] + fraction * delta[i] - midpoint[i]
                        }),
                        axis_residual: std::array::from_fn(|i| {
                            right[i] + fraction * (next_right[i] - right[i]) - axis[i] / length
                        }),
                    });
                }
            }
            best
        })
        .collect()
}

pub struct Sample {
    /// Arrival tick at 100 Hz; zero is the entry pose.
    pub tick: usize,
    pub pose: Pose,
}

pub struct Exit {
    /// Pose at the document's final arrival tick.
    pub pose: Pose,
    pub speed_mps: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct PoseError {
    pub position_m: f64,
    pub orientation_rad: f64,
}

pub struct Limits {
    /// Maximum error over the supplied path samples.
    pub path: PoseError,
    pub exit: PoseError,
    pub exit_speed_mps: f64,
    pub iterations: usize,
}

#[derive(Clone, Copy, Debug)]
pub struct Errors {
    pub path: PoseError,
    pub exit: PoseError,
    pub exit_speed_mps: f64,
}

#[derive(Debug)]
pub enum Outcome {
    Recovered,
    OutsideTolerance,
    /// The march completed, but a required handoff exceeded its replay bounds.
    MissedHandoff,
    Stalled(Refusal),
    Unsatisfiable(Refusal),
}

pub struct Fit<E = Errors> {
    pub controls: LaneDocument,
    pub outcome: Outcome,
    pub end_tick: usize,
    /// Present only for complete marches.
    pub seed_errors: Option<E>,
    pub errors: Option<E>,
    pub iterations: usize,
}

/// Estimate grouped destinations from consecutive heartline poses at 100 Hz.
/// Supply arrivals 1 through the final tick; tick zero comes from the layout's
/// entry (an optional sample at zero is ignored). Rotations within each tick
/// must follow the shortest arc, strictly less than half a turn. The layout
/// must otherwise be a validated v5 force layout; grouped placeholders need
/// not agree and are not used. No observed speed is required. This is an
/// initializer, not a feasibility check: pass the result to [`fit`].
pub fn derive_seed(
    layout: &LaneDocument,
    groups: &[&[usize]],
    samples: &[Sample],
) -> Result<LaneDocument, String> {
    validate_layout(layout, groups)?;
    project_seed(layout, groups, &observed_forces(layout, samples)?)
}

fn observed_forces(layout: &LaneDocument, samples: &[Sample]) -> Result<Vec<f64>, String> {
    let arrivals = if samples.first().is_some_and(|s| s.tick == 0) {
        &samples[1..]
    } else {
        samples
    };
    if arrivals.len() != layout.length as usize
        || arrivals
            .iter()
            .enumerate()
            .any(|(i, s)| s.tick != i + 1 || !valid_pose(&s.pose))
    {
        return Err("force seed: expected one finite pose per arrival tick".into());
    }
    let entry = &layout.state.initial;
    let mut incoming = Pose {
        position: entry.position,
        rotation: entry.rotation,
    };
    let (g, h) = (
        layout.state.constants.g,
        layout.state.constants.heart_to_com,
    );
    let mut observed = Vec::new();
    for sample in arrivals {
        let next = sample.pose;
        let [x, y, z, w] = incoming.rotation;
        let [a, b, c, d] = next.rotation;
        // conjugate(incoming) * next, on the shortest quaternion arc.
        let scalar = dot(&incoming.rotation, &next.rotation);
        if scalar == 0.0 {
            return Err(format!(
                "force seed: ambiguous half turn at arrival {}",
                sample.tick
            ));
        }
        let vector = [
            w * a - x * d - y * c + z * b,
            w * b - y * d - z * a + x * c,
            w * c - z * d - x * b + y * a,
        ];
        let sine = norm(vector);
        let rate = if sine == 0.0 {
            0.0
        } else {
            scalar.signum() * (200.0 * sine.atan2(scalar.abs()) / sine)
        };
        let [pitch, yaw, roll] = [vector[0] * rate, vector[1] * rate, -vector[2] * rate];
        let speed = if sample.tick == 1 {
            entry.speed
        } else {
            // Signed chord speed approximates incoming heartline speed over
            // this short tick. Use both headings to determine travel direction.
            let chord = std::array::from_fn::<_, 3, _>(|i| next.position[i] - incoming.position[i]);
            let from = forward(incoming.rotation);
            let to = forward(next.rotation);
            let heading = std::array::from_fn::<_, 3, _>(|i| from[i] + to[i]);
            100.0 * norm(chord) * dot(&chord, &heading).signum()
        };
        // Invert the force resolver at the incoming frame and estimated speed.
        let lift_x = 2.0 * (x * y + w * z);
        let lift_y = 1.0 - 2.0 * (x * x + z * z);
        observed.extend([
            lift_y + (pitch * (speed - h * pitch) - h * roll * roll) / g,
            lift_x - yaw * (speed - h * pitch) / g,
            roll,
        ]);
        incoming = next;
    }
    if observed.iter().any(|v| !v.is_finite()) {
        return Err("force seed: observed motion out of numeric range".into());
    }

    Ok(observed)
}

fn project_seed(
    layout: &LaneDocument,
    groups: &[&[usize]],
    observed: &[f64],
) -> Result<LaneDocument, String> {
    // Preset shapes and absolute-control Béziers are affine in destinations.
    // Sample a zero baseline and one unit response per tie group through the
    // ordinary shaped evaluator so transitions and holds share its timing.
    let mut baseline = layout.clone();
    for group in groups {
        set_group(&mut baseline, group, 0.0);
    }
    let base = force_samples(&baseline)?;
    let residual: Vec<_> = base.iter().zip(observed).map(|(b, o)| b - o).collect();
    let mut columns = Vec::with_capacity(groups.len());
    for group in groups {
        set_group(&mut baseline, group, 1.0);
        columns.push(
            force_samples(&baseline)?
                .into_iter()
                .zip(&base)
                .map(|(v, b)| v - b)
                .collect(),
        );
        set_group(&mut baseline, group, 0.0);
    }
    let values = damped_step(&columns, &residual, &[], &[], 0.0)
        .filter(|v| v.iter().all(|x| x.is_finite()))
        .ok_or("force seed: could not project observed motion onto amplitude groups")?;
    for (group, value) in groups.iter().zip(values) {
        set_group(&mut baseline, group, value);
    }
    Ok(baseline)
}

fn forward([x, y, z, w]: [f64; 4]) -> [f64; 3] {
    [
        -2.0 * (x * z + w * y),
        -2.0 * (y * z - w * x),
        2.0 * (x * x + y * y) - 1.0,
    ]
}

fn force_samples(document: &LaneDocument) -> Result<Vec<f64>, String> {
    let intents = intents(document)?;
    let mut samples = Vec::with_capacity(3 * intents.len());
    for intent in intents {
        let Shape::Forces {
            normal,
            lateral,
            roll,
        } = intent.shape
        else {
            return Err("force seed: expected force prescriptions throughout".into());
        };
        samples.extend([normal, lateral, roll]);
    }
    Ok(samples)
}

/// Fit only the listed transition destinations in an already validated v5
/// document. Each nonempty group is one amplitude, with equal seed values and
/// a common quantity. Unlisted destinations (including fixed zeros), initial
/// lanes, shapes, ticks, entry and energy policy are untouched. This local fit
/// does not search for a feasible seed or prove that a missed exit is impossible.
pub fn fit(
    seed: &LaneDocument,
    groups: &[&[usize]],
    samples: &[Sample],
    exit: &Exit,
    limits: &Limits,
) -> Result<Fit, String> {
    validate_layout(seed, groups)?;
    if samples.is_empty()
        || samples.windows(2).any(|p| p[0].tick >= p[1].tick)
        || samples
            .iter()
            .any(|s| s.tick > seed.length as usize || !valid_pose(&s.pose))
        || !valid_pose(&exit.pose)
        || !exit.speed_mps.is_finite()
        || exit.speed_mps < 0.0
        || [
            limits.path.position_m,
            limits.path.orientation_rad,
            limits.exit.position_m,
            limits.exit.orientation_rad,
            limits.exit_speed_mps,
        ]
        .iter()
        .any(|&v| !v.is_finite() || v <= 0.0)
    {
        return Err("force fit: expected ordered in-range sample ticks, finite poses and exit speed, and positive finite tolerances".into());
    }
    let mut values = Vec::with_capacity(groups.len());
    for &group in groups {
        let value = seed.transitions[group[0]].to;
        if group.iter().any(|&i| seed.transitions[i].to != value) {
            return Err("force fit: expected equal seeds within each amplitude group".into());
        }
        values.push(value);
    }

    let controls = |values: &[f64]| {
        let mut doc = seed.clone();
        for (&value, group) in values.iter().zip(groups) {
            set_group(&mut doc, group, value);
        }
        doc
    };
    optimize(values, controls, limits.iterations, |doc| {
        evaluate(doc, samples, exit, limits)
    })
}

/// Maximum local projection errors over the supplied pairs (not global rail scores).
#[derive(Clone, Copy, Debug)]
pub struct RailError {
    pub midpoint_m: f64,
    /// Norm of the axis residual perpendicular to the projected chord.
    pub axis: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct RailErrors {
    pub rails: RailError,
    pub exit: PoseError,
    pub exit_speed_mps: f64,
    pub interior_speed_mps: Option<f64>,
}

/// Inverse objective scales, applied to each residual component without
/// normalization by sample count. Zero disables a term, not its verdict bound.
/// Orientation weights multiply the shortest quaternion chord times two.
pub struct RailWeights {
    pub midpoint: f64,
    pub axis: f64,
    pub guide_position: f64,
    pub guide_orientation: f64,
    pub exit_position: f64,
    pub exit_orientation: f64,
    pub exit_speed: f64,
}

/// Optional objective costs on authored Normal, Lateral and Roll samples.
/// Rates are divided by `scales` (positive, in g/s, g/s and rad/s²),
/// then excess outside ±1 and successive changes are weighted separately.
/// These costs do not set replay bounds.
#[derive(Clone, Copy)]
pub struct RateCosts {
    pub scales: [f64; 3],
    pub excess_weight: f64,
    pub change_weight: f64,
}

/// Require native speed at an interior arrival and the spec's terminal state.
/// The limits judge the remarch; they do not scale the equality equations.
pub struct Handoff {
    pub tick: usize,
    pub speed_mps: f64,
    pub speed_limit_mps: f64,
}

pub struct RailFitSpec<'a> {
    pub pairs: &'a [RailPair],
    pub heart_to_rail_m: f64,
    pub radius_ticks: usize,
    pub guide: &'a [Sample],
    pub exit: &'a Exit,
    /// When present, the exit is an equality rather than a weighted objective term.
    pub handoff: Option<Handoff>,
    pub weights: RailWeights,
    pub rate_costs: Option<RateCosts>,
    pub rail_limit: RailError,
    pub exit_limit: PoseError,
    pub exit_speed_limit_mps: f64,
    pub iterations: usize,
}

/// Refit a fixed section to measured rails, reprojecting on every march.
/// `controls` maps amplitudes to ordinary validated v5 documents; it must keep
/// the layout, entry, duration and policies fixed. The caller owns the mapping
/// (including tied, fixed and clipped controls), guide anchors and weights.
/// `Recovered` checks the supplied local rail, exit and any interior speed
/// bounds. It is not an independent replay or a global survey score.
/// `MissedHandoff` does not prove infeasibility; the search is local.
pub fn fit_rails(
    amplitudes: &[f64],
    controls: impl Fn(&[f64]) -> LaneDocument,
    spec: &RailFitSpec<'_>,
) -> Result<Fit<RailErrors>, String> {
    validate_rail_fit(&controls(amplitudes), amplitudes, spec)?;
    optimize(amplitudes.to_vec(), controls, spec.iterations, |doc| {
        evaluate_rails(doc, spec)
    })
}

/// Jointly fit amplitudes and selected shared boundaries of force or roll-rate
/// spans. Each `(lane, tick)` identifies a shared end/start in the seed; only
/// those endpoints move. The amplitude mapping has the same contract as in
/// [`fit_rails`] and is applied before moving endpoints, so it can use seed
/// indices or ticks for ties and fixed values.
///
/// Timing columns are secants on the tick lattice. Fit amplitudes for the
/// rounded displacement. If no boundary would move, also try one tick in each
/// direction at each selected boundary, one boundary at a time. Reject
/// collapsed spans and judge descent by the ordinary v5 remarch. Reserve one
/// fifth of the iteration budget (at least one when nonzero) for an
/// amplitude-only refit at the selected ticks.
pub fn fit_rails_joint(
    amplitudes: &[f64],
    controls: impl Fn(&[f64]) -> LaneDocument,
    boundaries: &[(Lane, u32)],
    spec: &RailFitSpec<'_>,
) -> Result<Fit<RailErrors>, String> {
    if boundaries.is_empty() {
        return fit_rails(amplitudes, controls, spec);
    }
    let seed = controls(amplitudes);
    validate_rail_fit(&seed, amplitudes, spec)?;
    let mut sites = Vec::new();
    for (i, &(lane, tick)) in boundaries.iter().enumerate() {
        let tick_f = f64::from(tick);
        if lane == Lane::Speed || boundaries[..i].contains(&(lane, tick)) {
            return Err("rail timing: expected distinct force or roll-rate boundaries".into());
        }
        let left = seed
            .transitions
            .iter()
            .position(|s| s.lane == lane && s.end == tick_f);
        let right = seed
            .transitions
            .iter()
            .position(|s| s.lane == lane && s.start == tick_f);
        let (Some(left), Some(right)) = (left, right) else {
            return Err("rail timing: expected a shared lane boundary".into());
        };
        if tick_f <= 0.0 || tick_f >= seed.length || left == right {
            return Err("rail timing: expected an interior lane boundary".into());
        }
        sites.push((left, right));
    }
    let n = amplitudes.len();
    let build = |values: &[f64]| {
        let mut doc = controls(&values[..n]);
        for (&(left, right), &tick) in sites.iter().zip(&values[n..]) {
            doc.transitions[left].end = tick;
            doc.transitions[right].start = tick;
        }
        // Shared edges move as a unit, so crossing a lane neighbor would
        // collapse or reverse one of these spans.
        if doc.transitions.iter().any(|s| s.start >= s.end) {
            return None;
        }
        doc.transitions.sort_by(Transition::canonical_cmp);
        Some(doc)
    };
    let mut values = amplitudes.to_vec();
    values.extend(boundaries.iter().map(|&(_, tick)| f64::from(tick)));
    let measure = |doc: &LaneDocument| evaluate_rails(doc, spec);
    let reserved = (spec.iterations / 5).max(1).min(spec.iterations);
    let (joint, values) = search(
        values,
        build,
        spec.iterations - reserved,
        n,
        false,
        &measure,
    )?;
    let (mut refit, _) = search(
        values[..n].to_vec(),
        |a| build(&[a, &values[n..]].concat()),
        spec.iterations - joint.iterations,
        n,
        true,
        measure,
    )?;
    refit.seed_errors = joint.seed_errors;
    refit.iterations += joint.iterations;
    Ok(refit)
}

fn validate_rail_fit(
    seed: &LaneDocument,
    amplitudes: &[f64],
    spec: &RailFitSpec<'_>,
) -> Result<(), String> {
    validate_layout(seed, &[])?;
    let w = &spec.weights;
    if spec.pairs.is_empty()
        || !spec.heart_to_rail_m.is_finite()
        || spec
            .guide
            .iter()
            .any(|s| s.tick > seed.length as usize || !valid_pose(&s.pose))
        || !valid_pose(&spec.exit.pose)
        || !spec.exit.speed_mps.is_finite()
        || spec.exit.speed_mps < 0.0
        || spec.handoff.as_ref().is_some_and(|h| {
            h.tick == 0
                || h.tick >= seed.length as usize
                || !h.speed_mps.is_finite()
                || h.speed_mps < 0.0
                || !h.speed_limit_mps.is_finite()
                || h.speed_limit_mps <= 0.0
        })
        || amplitudes.iter().any(|v| !v.is_finite())
        || [
            w.midpoint,
            w.axis,
            w.guide_position,
            w.guide_orientation,
            w.exit_position,
            w.exit_orientation,
            w.exit_speed,
        ]
        .iter()
        .any(|v| !v.is_finite() || *v < 0.0)
        || spec.rate_costs.as_ref().is_some_and(|c| {
            c.scales.iter().any(|v| !v.is_finite() || *v <= 0.0)
                || [c.excess_weight, c.change_weight]
                    .iter()
                    .any(|v| !v.is_finite() || *v < 0.0)
        })
        || (w.midpoint == 0.0 && w.axis == 0.0)
        || [
            spec.rail_limit.midpoint_m,
            spec.rail_limit.axis,
            spec.exit_limit.position_m,
            spec.exit_limit.orientation_rad,
            spec.exit_speed_limit_mps,
        ]
        .iter()
        .any(|v| !v.is_finite() || *v <= 0.0)
    {
        return Err("rail fit: expected measurements, finite amplitudes and targets, nonnegative weights and positive finite limits".into());
    }
    Ok(())
}

fn optimize<E: Copy>(
    values: Vec<f64>,
    controls: impl Fn(&[f64]) -> LaneDocument,
    budget: usize,
    measure: impl Fn(&LaneDocument) -> Evaluation<E>,
) -> Result<Fit<E>, String> {
    let n = values.len();
    search(values, |v| Some(controls(v)), budget, n, false, measure).map(|(fit, _)| fit)
}

fn search<E: Copy>(
    mut values: Vec<f64>,
    controls: impl Fn(&[f64]) -> Option<LaneDocument>,
    budget: usize,
    amplitude_count: usize,
    refit: bool,
    measure: impl Fn(&LaneDocument) -> Evaluation<E>,
) -> Result<(Fit<E>, Vec<f64>), String> {
    let evaluate = |values: &[f64]| {
        measure(&controls(values).ok_or("rail timing: proposal collapses a span")?)
    };
    let (mut outcome, mut end_tick, seed_trial) = evaluate(&values)?;
    let mut iterations = 0;
    let mut errors = None;
    let seed_errors = if let Some(mut trial) = seed_trial {
        let seed_errors = trial.errors;
        let mut damping = 1e-3;
        while iterations < budget && !values.is_empty() {
            let recovered = matches!(outcome, Outcome::Recovered);
            if recovered && !(refit && iterations == 0) {
                break;
            }
            iterations += 1;
            let mut columns = Vec::with_capacity(values.len());
            let mut equality_columns = Vec::with_capacity(values.len());
            for (i, &value) in values.iter().enumerate() {
                let h = if i < amplitude_count {
                    1e-5 * value.abs().max(1.0)
                } else {
                    1.0
                };
                let mut probe = values.clone();
                let mut column = None;
                for step in [h, -h] {
                    probe[i] = value + step;
                    if let Ok((_, _, Some(probe))) = evaluate(&probe) {
                        let secant = |next: &[f64], previous: &[f64]| {
                            next.iter()
                                .zip(previous)
                                .map(|(p, r)| (p - r) / step)
                                .collect()
                        };
                        column = Some((
                            secant(&probe.residual, &trial.residual),
                            secant(&probe.equality, &trial.equality),
                        ));
                        break;
                    }
                }
                // No usable local linearization in this direction.
                let (objective, equality) = column.unwrap_or_else(|| {
                    (
                        vec![0.0; trial.residual.len()],
                        vec![0.0; trial.equality.len()],
                    )
                });
                columns.push(objective);
                equality_columns.push(equality);
            }
            if let Some(delta) = damped_step(
                &columns,
                &trial.residual,
                &equality_columns,
                &trial.equality,
                damping,
            ) {
                let candidate: Vec<_> = values
                    .iter()
                    .zip(delta)
                    .enumerate()
                    .map(|(i, (v, d))| {
                        let next = v + d;
                        if i < amplitude_count {
                            next
                        } else {
                            next.round()
                        }
                    })
                    .collect();
                let mut best = None;
                // Restore the handoff before trading soft cost, and never
                // leave a met handoff to improve rail or rate residuals.
                let score = |verdict: &Outcome, trial: &Trial<E>| {
                    let missed = matches!(verdict, Outcome::MissedHandoff);
                    (
                        missed,
                        if missed {
                            dot(&trial.equality, &trial.equality)
                        } else {
                            0.0
                        },
                        dot(&trial.residual, &trial.residual),
                    )
                };
                let mut cost = score(&outcome, &trial);
                let joint = amplitude_count < values.len();
                let mut consider = |candidate: Vec<f64>| {
                    if candidate.iter().any(|v| !v.is_finite()) {
                        return false;
                    }
                    if let Ok((verdict, tick, Some(next))) = evaluate(&candidate) {
                        let next_cost = score(&verdict, &next);
                        let qualifies = matches!(verdict, Outcome::Recovered);
                        if (!recovered || qualifies)
                            && (next_cost < cost || (!joint && !recovered && qualifies))
                        {
                            cost = next_cost;
                            best = Some((candidate, verdict, tick, next));
                            return true;
                        }
                    }
                    false
                };
                let mut fit_at_ticks =
                    |mut candidate: Vec<f64>, residual: &[f64], equality: &[f64]| {
                        if let Some(step) = damped_step(
                            &columns[..amplitude_count],
                            residual,
                            &equality_columns[..amplitude_count],
                            equality,
                            damping,
                        ) {
                            for ((v, &old), d) in candidate.iter_mut().zip(&values).zip(step) {
                                *v = old + d;
                            }
                            consider(candidate);
                        }
                    };
                if candidate[amplitude_count..] != values[amplitude_count..] {
                    // Condition the amplitude solve on the rounded displacement,
                    // not the fractional timing step from the joint solve.
                    let mut residual = trial.residual.clone();
                    let mut equality = trial.equality.clone();
                    for i in amplitude_count..values.len() {
                        let dt = candidate[i] - values[i];
                        for (r, &j) in residual.iter_mut().zip(&columns[i]) {
                            *r += dt * j;
                        }
                        for (r, &j) in equality.iter_mut().zip(&equality_columns[i]) {
                            *r += dt * j;
                        }
                    }
                    fit_at_ticks(candidate, &residual, &equality);
                } else if joint {
                    // A sub-tick proposal does not rule out a legal descent.
                    // Try only the immediate neighbors, once per iteration.
                    for i in amplitude_count..values.len() {
                        for step in [-1.0, 1.0] {
                            let mut neighbor = values.clone();
                            neighbor[i] += step;
                            if let Ok((_, _, Some(displaced))) = evaluate(&neighbor) {
                                fit_at_ticks(neighbor, &displaced.residual, &displaced.equality);
                            }
                        }
                    }
                    fit_at_ticks(candidate, &trial.residual, &trial.equality);
                } else if trial.equality.is_empty() {
                    consider(candidate);
                } else if !consider(candidate.clone()) {
                    // Damping cannot shrink a required equality correction.
                    // Try shorter steps when the linear model is too local.
                    for fraction in [0.5, 0.25, 0.125] {
                        if consider(
                            values
                                .iter()
                                .zip(&candidate)
                                .map(|(v, c)| v + fraction * (c - v))
                                .collect(),
                        ) {
                            break;
                        }
                    }
                }
                if let Some((candidate, verdict, tick, next)) = best {
                    values = candidate;
                    trial = next;
                    outcome = verdict;
                    end_tick = tick;
                    damping = (damping / 3.0_f64).max(1e-12);
                    continue;
                }
            }
            damping *= 10.0;
            if damping > 1e12 {
                break;
            }
        }
        errors = Some(trial.errors);
        Some(seed_errors)
    } else {
        None
    };
    Ok((
        Fit {
            controls: controls(&values).expect("accepted controls were marched"),
            outcome,
            end_tick,
            seed_errors,
            errors,
            iterations,
        },
        values,
    ))
}

/// Fit both endpoints of one selected force or roll-rate transition within
/// `radius` integer ticks of the supplied layout, without passing its lane
/// neighbors. The layout must be validated, and samples must contain every
/// arrival as in [`derive_seed`]. Each legal pair gets a fresh geometry seed
/// and amplitude fit. Try the supplied ticks first, then pairs in increasing
/// start/end order. Return the first recovered fit, or the fixed-tick fit if
/// none qualifies. Indices refer to the supplied layout throughout fitting;
/// returned controls are in canonical saved order. Use a small radius: the
/// work grows quadratically in it.
pub fn fit_timing(
    layout: &LaneDocument,
    groups: &[&[usize]],
    transition: usize,
    radius: usize,
    samples: &[Sample],
    exit: &Exit,
    limits: &Limits,
) -> Result<Fit, String> {
    let span = layout
        .transitions
        .get(transition)
        .filter(|span| (span.lane as usize) < 3)
        .ok_or("force timing: expected a force or roll-rate transition index")?;
    let refit = |doc: &LaneDocument| {
        fit(
            &derive_seed(doc, groups, samples)?,
            groups,
            samples,
            exit,
            limits,
        )
    };
    let baseline = refit(layout)?;
    if matches!(baseline.outcome, Outcome::Recovered) {
        return Ok(baseline);
    }

    let (start, end) = (span.start as usize, span.end as usize);
    let (before, after) = layout.transitions.split_at(transition);
    let lower = before
        .iter()
        .rev()
        .find(|other| other.lane == span.lane)
        .map_or(0, |other| other.end as usize);
    let upper = after[1..]
        .iter()
        .find(|other| other.lane == span.lane)
        .map_or(layout.length as usize, |other| other.start as usize);
    let mut candidate = layout.clone();
    for s in start.saturating_sub(radius).max(lower)..=start.saturating_add(radius).min(upper - 1) {
        for e in end.saturating_sub(radius).max(s + 1)..=end.saturating_add(radius).min(upper) {
            if (s, e) == (start, end) {
                continue;
            }
            candidate.transitions[transition].start = s as f64;
            candidate.transitions[transition].end = e as f64;
            let mut result = refit(&candidate)?;
            if matches!(result.outcome, Outcome::Recovered) {
                // A cross-lane crossing can change saved indices. Reorder
                // only after the fit has finished using the layout's indices.
                result
                    .controls
                    .transitions
                    .sort_by(crate::Transition::canonical_cmp);
                return Ok(result);
            }
        }
    }
    Ok(baseline)
}

pub struct Segmentation {
    pub fit: Fit,
    /// Added transitions before pruning.
    pub splits: usize,
    /// All refitted deletions, including refused or out-of-tolerance trials.
    pub removal_trials: usize,
}

/// Start with a v5 document containing only entry, initial lanes, duration and
/// free-coast policy. Supply every timed arrival as in [`derive_seed`]. Search
/// piecewise-linear force and roll-rate lanes ending in holds. Each added knot
/// targets a residual in the pose-derived commands; only a complete forward fit
/// within all path and exit limits can qualify. `split_budget` bounds growth,
/// not the desired count. Intended for short sections: site scoring is quadratic
/// in the number of ticks in an unsplit interval. Pruning takes the first
/// qualifying removal and restarts; it does not establish minimality.
pub fn infer_spans(
    holds: &LaneDocument,
    samples: &[Sample],
    exit: &Exit,
    limits: &Limits,
    split_budget: usize,
) -> Result<Segmentation, String> {
    if !holds.transitions.is_empty() || !matches!(holds.energy, crate::Energy::Free) {
        return Err("force segmentation: expected transition-free free coast".into());
    }
    validate_layout(holds, &[])?;
    let observed = observed_forces(holds, samples)?;
    let refit = |layout: &mut LaneDocument| {
        layout.transitions.sort_by(Transition::canonical_cmp);
        let indices: Vec<_> = (0..layout.transitions.len()).collect();
        let groups: Vec<_> = indices.iter().map(std::slice::from_ref).collect();
        let seed = project_seed(layout, &groups, &observed)?;
        let result = fit(&seed, &groups, samples, exit, limits)?;
        Ok::<_, String>((seed, result))
    };
    let mut layout = holds.clone();
    let mut result = fit(holds, &[], samples, exit, limits)?;
    let mut splits = 0;
    while !matches!(result.outcome, Outcome::Recovered) && splits < split_budget {
        // Use the projection residual, not amplitudes traded across lanes by
        // the pose optimizer to compensate for a still-inadequate layout.
        if !split_residual(&mut layout, &observed)? {
            break;
        }
        (layout, result) = refit(&mut layout)?;
        splits += 1;
    }

    let mut removal_trials = 0;
    if matches!(result.outcome, Outcome::Recovered) {
        'prune: loop {
            for i in 0..result.controls.transitions.len() {
                let mut layout = result.controls.clone();
                let removed = layout.transitions.remove(i);
                if let Some(next) = layout.transitions[i..]
                    .iter_mut()
                    .find(|span| span.lane == removed.lane)
                {
                    next.start = removed.start;
                }
                removal_trials += 1;
                let (_, trial) = refit(&mut layout)?;
                if matches!(trial.outcome, Outcome::Recovered) {
                    result = trial;
                    continue 'prune;
                }
            }
            break;
        }
    }
    Ok(Segmentation {
        fit: result,
        splits,
        removal_trials,
    })
}

// A lane is a chain of linear transitions from tick zero with a final hold.
// Rank integer sites by the residual reduction of a single new destination
// with its neighbors fixed: a tent inside a transition, or ramp then hold at
// the tail. This is only a placement heuristic, not a replay criterion.
fn split_residual(layout: &mut LaneDocument, observed: &[f64]) -> Result<bool, String> {
    let residual: Vec<_> = observed
        .iter()
        .zip(force_samples(layout)?)
        .map(|(target, actual)| target - actual)
        .collect();
    let length = layout.length as usize;
    let mut best = None;
    let mut best_gain = 0.0;
    for lane in [Lane::Pitch, Lane::Yaw, Lane::Roll] {
        let spans = layout
            .transitions
            .iter()
            .enumerate()
            .filter(|(_, span)| span.lane == lane)
            .map(|(i, span)| (Some(i), span.end as usize));
        let mut start = 0;
        for (next, end) in spans.chain([(None, length)]) {
            let last = end - usize::from(next.is_some());
            for site in start + 1..=last {
                let (mut cross, mut square) = (0.0, 0.0);
                for tick in start..end {
                    let t = tick as f64 + 0.5;
                    let weight = if t < site as f64 {
                        (t - start as f64) / (site - start) as f64
                    } else if next.is_some() {
                        (end as f64 - t) / (end - site) as f64
                    } else {
                        1.0
                    };
                    cross += weight * residual[3 * tick + lane as usize];
                    square += weight * weight;
                }
                let gain = cross.abs() / square.sqrt();
                if gain > best_gain {
                    best_gain = gain;
                    best = Some((lane, start, site, next));
                }
            }
            start = end;
        }
    }
    let Some((lane, start, site, next)) = best else {
        return Ok(false);
    };
    if let Some(i) = next {
        layout.transitions[i].start = site as f64;
    }
    layout.transitions.push(Transition {
        lane,
        quantity: layout.initial_lanes[lane as usize]
            .as_ref()
            .unwrap()
            .quantity,
        start: start as f64,
        end: site as f64,
        to: 0.0,
        shape: SpanShape::Preset("linear"),
    });
    Ok(true)
}

fn valid_pose(pose: &Pose) -> bool {
    pose.position.iter().all(|v| v.is_finite()) && (norm(pose.rotation) - 1.0).abs() < 1e-8
}

fn validate_layout(layout: &LaneDocument, groups: &[&[usize]]) -> Result<(), String> {
    prescriptions::check_intent_capacity(layout.length as u64).map_err(|e| e.to_string())?;
    for (i, quantity) in ["normalG", "lateralG", "rollRadPerSecond"]
        .into_iter()
        .enumerate()
    {
        if layout.initial_lanes[i].as_ref().map(|s| s.quantity) != Some(quantity) {
            return Err("force fit: expected Normal, Lateral and Roll-rate lanes".into());
        }
    }
    let mut used = vec![false; layout.transitions.len()];
    for &group in groups {
        let Some(first) = group.first().and_then(|&i| layout.transitions.get(i)) else {
            return Err("force fit: invalid amplitude group".into());
        };
        for &i in group {
            let Some(span) = layout.transitions.get(i) else {
                return Err("force fit: invalid transition index".into());
            };
            if used[i] || span.lane != first.lane || span.lane as usize >= 3 {
                return Err("force fit: amplitude groups must be disjoint and each in one force or roll-rate lane".into());
            }
            used[i] = true;
        }
    }
    Ok(())
}

fn set_group(layout: &mut LaneDocument, group: &[usize], value: f64) {
    for &i in group {
        layout.transitions[i].to = value;
    }
}

fn intents(document: &LaneDocument) -> Result<Vec<Intent>, String> {
    read_shaped_prescriptions(document)?
        .resolve()
        .map_err(|e| e.to_string())
}

struct Trial<E> {
    residual: Vec<f64>,
    equality: Vec<f64>,
    errors: E,
}

type Evaluation<E> = Result<(Outcome, usize, Option<Trial<E>>), String>;

fn evaluate_march<E>(
    document: &LaneDocument,
    measure: impl FnOnce(
        &mut dyn Iterator<Item = State>,
        &[Intent],
        f64,
    ) -> Result<(Outcome, Trial<E>), String>,
) -> Evaluation<E> {
    let intents = intents(document)?;
    let source = source(&document.state, document.length, &intents);
    let (initial, dt) = (source.initial, 1.0 / source.rate);
    let prefix = motion::evaluate_prefix(source).map_err(|e| e.diagnostic().to_owned())?;
    let tick = prefix.trajectory.end_tick();
    match prefix.trajectory.verdict {
        Verdict::Stalled(reason) => return Ok((Outcome::Stalled(reason), tick, None)),
        Verdict::Unsatisfiable(reason) => return Ok((Outcome::Unsatisfiable(reason), tick, None)),
        Verdict::Complete => {}
    }
    // Replay resolved controls from entry at full precision, not publication rows.
    let (outcome, trial) = measure(
        &mut march(initial, &prefix.trajectory.inputs, dt),
        &intents,
        dt,
    )?;
    if !dot(&trial.residual, &trial.residual).is_finite()
        || !dot(&trial.equality, &trial.equality).is_finite()
    {
        return Err("force fit: residual out of numeric range".into());
    }
    Ok((outcome, tick, Some(trial)))
}

fn evaluate_rails(document: &LaneDocument, spec: &RailFitSpec<'_>) -> Evaluation<RailErrors> {
    evaluate_march(document, |states, intents, dt| {
        let (outcome, mut trial) = rail_trial(states, spec)?;
        if let Some(costs) = &spec.rate_costs {
            append_rate_costs(&mut trial.residual, intents, dt, costs)?;
        }
        Ok((outcome, trial))
    })
}

fn append_rate_costs(
    residual: &mut Vec<f64>,
    intents: &[Intent],
    dt: f64,
    costs: &RateCosts,
) -> Result<(), String> {
    let mut previous: Option<[f64; 3]> = None;
    let mut previous_rate: Option<[f64; 3]> = None;
    for intent in intents {
        let Shape::Forces {
            normal,
            lateral,
            roll,
        } = intent.shape
        else {
            return Err("rail fit: rate costs require force prescriptions throughout".into());
        };
        let sample = [normal, lateral, roll];
        if let Some(before) = previous.replace(sample) {
            let rate = std::array::from_fn(|i| (sample[i] - before[i]) / dt / costs.scales[i]);
            if costs.excess_weight != 0.0 {
                // Keep zero rows so secants align even when a rate crosses ±1.
                residual.extend(rate.map(|r| (r - r.clamp(-1.0, 1.0)) * costs.excess_weight));
            }
            if let Some(before) = previous_rate.replace(rate) {
                if costs.change_weight != 0.0 {
                    residual.extend((0..3).map(|i| (rate[i] - before[i]) * costs.change_weight));
                }
            }
        }
    }
    Ok(())
}

fn rail_trial(
    states: &mut dyn Iterator<Item = State>,
    spec: &RailFitSpec<'_>,
) -> Result<(Outcome, Trial<RailErrors>), String> {
    let pose = |s: State| Pose {
        position: s.position,
        rotation: s.rotation,
    };
    let states: Vec<_> = states.collect();
    let path: Vec<_> = states.iter().copied().map(pose).collect();
    let projections =
        project_rail_pairs(&path, spec.heart_to_rail_m, spec.pairs, spec.radius_ticks)
            .ok_or("rail fit: invalid pairs or no usable projection")?;
    let w = &spec.weights;
    let mut residual = Vec::new();
    let mut rails = RailError {
        midpoint_m: 0.0,
        axis: 0.0,
    };
    for p in projections {
        let along = dot(&p.axis_residual, &p.tangent);
        let axis = std::array::from_fn::<_, 3, _>(|i| p.axis_residual[i] - along * p.tangent[i]);
        residual.extend(p.midpoint_residual.map(|v| v * w.midpoint));
        residual.extend(axis.map(|v| v * w.axis));
        rails.midpoint_m = rails.midpoint_m.max(norm(p.midpoint_residual));
        rails.axis = rails.axis.max(norm(axis));
    }
    for sample in spec.guide {
        let state = *states
            .get(sample.tick)
            .ok_or("rail fit: guide tick outside march")?;
        pose_residual(
            state,
            &sample.pose,
            w.guide_position,
            w.guide_orientation,
            &mut residual,
        );
    }
    let end = *states.last().expect("complete march includes entry");
    let (p, q, exit) = pose_difference(end, &spec.exit.pose);
    let speed = end.speed - spec.exit.speed_mps;
    let exit_met = within(exit, spec.exit_limit) && speed.abs() <= spec.exit_speed_limit_mps;
    let mut equality = Vec::new();
    let mut handoff_met = exit_met;
    let interior_speed_mps = if let Some(h) = &spec.handoff {
        let interior = states
            .get(h.tick)
            .ok_or("rail fit: handoff tick outside march")?
            .speed
            - h.speed_mps;
        handoff_met &= interior.abs() <= h.speed_limit_mps;
        equality.push(interior);
        equality.extend(p);
        // Vector part of target⁻¹ · actual, in the target hemisphere.
        // Three rotation rows, with no redundant quaternion norm row.
        let [x, y, z, w] = spec.exit.pose.rotation;
        let [a, b, c, d] = q;
        let scale = if dot(&end.rotation, &spec.exit.pose.rotation) < 0.0 {
            -2.0
        } else {
            2.0
        };
        equality.extend([
            scale * (w * a - x * d - y * c + z * b),
            scale * (w * b - y * d - z * a + x * c),
            scale * (w * c - z * d - x * b + y * a),
        ]);
        equality.push(speed);
        Some(interior.abs())
    } else {
        residual.extend(p.map(|v| v * w.exit_position));
        residual.extend(q.map(|v| v * (2.0 * w.exit_orientation)));
        residual.push(speed * w.exit_speed);
        None
    };
    let outcome = if spec.handoff.is_some() && !handoff_met {
        Outcome::MissedHandoff
    } else if rails.midpoint_m <= spec.rail_limit.midpoint_m
        && rails.axis <= spec.rail_limit.axis
        && exit_met
    {
        Outcome::Recovered
    } else {
        Outcome::OutsideTolerance
    };
    Ok((
        outcome,
        Trial {
            residual,
            equality,
            errors: RailErrors {
                rails,
                exit,
                exit_speed_mps: speed.abs(),
                interior_speed_mps,
            },
        },
    ))
}

fn within(e: PoseError, limit: PoseError) -> bool {
    e.position_m <= limit.position_m && e.orientation_rad <= limit.orientation_rad
}

fn evaluate(
    document: &LaneDocument,
    samples: &[Sample],
    exit: &Exit,
    limits: &Limits,
) -> Evaluation<Errors> {
    evaluate_march(document, |states, _, _| {
        pose_trial(states, samples, exit, limits)
    })
}

fn pose_trial(
    states: &mut dyn Iterator<Item = State>,
    samples: &[Sample],
    exit: &Exit,
    limits: &Limits,
) -> Result<(Outcome, Trial<Errors>), String> {
    let mut march = states.enumerate();
    let mut residual = Vec::new();
    let mut path = PoseError {
        position_m: 0.0,
        orientation_rad: 0.0,
    };
    let mut last = None;
    let scale = (samples.len() as f64).sqrt().recip();
    for sample in samples {
        let (_, state) = march
            .find(|(tick, _)| *tick == sample.tick)
            .expect("complete prefix");
        let error = pose_residual(
            state,
            &sample.pose,
            scale / limits.path.position_m,
            scale / limits.path.orientation_rad,
            &mut residual,
        );
        path.position_m = path.position_m.max(error.position_m);
        path.orientation_rad = path.orientation_rad.max(error.orientation_rad);
        last = Some(state);
    }
    let state = march
        .last()
        .map(|(_, state)| state)
        .or(last)
        .expect("nonempty march");
    let exit_error = pose_residual(
        state,
        &exit.pose,
        limits.exit.position_m.recip(),
        limits.exit.orientation_rad.recip(),
        &mut residual,
    );
    let speed = state.speed - exit.speed_mps;
    residual.push(speed / limits.exit_speed_mps);
    let outcome = if within(path, limits.path)
        && within(exit_error, limits.exit)
        && speed.abs() <= limits.exit_speed_mps
    {
        Outcome::Recovered
    } else {
        Outcome::OutsideTolerance
    };
    Ok((
        outcome,
        Trial {
            residual,
            equality: Vec::new(),
            errors: Errors {
                path,
                exit: exit_error,
                exit_speed_mps: speed.abs(),
            },
        },
    ))
}

fn norm<const N: usize>(v: [f64; N]) -> f64 {
    v.into_iter().fold(0.0, f64::hypot)
}

fn pose_residual(
    state: State,
    target: &Pose,
    position_weight: f64,
    orientation_weight: f64,
    residual: &mut Vec<f64>,
) -> PoseError {
    let (p, q, error) = pose_difference(state, target);
    residual.extend(p.map(|v| v * position_weight));
    residual.extend(q.map(|v| v * (2.0 * orientation_weight)));
    error
}

fn pose_difference(state: State, target: &Pose) -> ([f64; 3], [f64; 4], PoseError) {
    let p = std::array::from_fn(|i| state.position[i] - target.position[i]);
    let sign = if dot(&state.rotation, &target.rotation) < 0.0 {
        -1.0
    } else {
        1.0
    };
    let q = std::array::from_fn(|i| state.rotation[i] - sign * target.rotation[i]);
    let sum: [f64; 4] = std::array::from_fn(|i| state.rotation[i] + sign * target.rotation[i]);
    (
        p,
        q,
        PoseError {
            position_m: norm(p),
            orientation_rad: 4.0 * norm(q).atan2(norm(sum)),
        },
    )
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

/// Solve the damped least squares step subject to CΔ = -e. The diagonal
/// scale keeps damping relative to each control's influence on the objective.
fn damped_step(
    columns: &[Vec<f64>],
    residual: &[f64],
    equality_columns: &[Vec<f64>],
    equality: &[f64],
    damping: f64,
) -> Option<Vec<f64>> {
    damped_step_with_cross(
        columns,
        |_| residual,
        equality_columns,
        equality,
        damping,
        |i, j| dot(&columns[i], &columns[j]),
    )
}

fn damped_step_with_cross<'a>(
    columns: &[Vec<f64>],
    residual: impl Fn(usize) -> &'a [f64],
    equality_columns: &[Vec<f64>],
    equality: &[f64],
    damping: f64,
    cross: impl Fn(usize, usize) -> f64,
) -> Option<Vec<f64>> {
    let n = columns.len();
    let mut lower: Vec<Vec<f64>> = Vec::with_capacity(n);
    let mut step = Vec::with_capacity(n);
    for (i, column) in columns.iter().enumerate() {
        let mut row = Vec::with_capacity(i + 1);
        for j in 0..i {
            row.push((cross(i, j) - dot(&row, &lower[j][..j])) / lower[j][j]);
        }
        let square = dot(column, column);
        let pivot = square + damping * square.max(1.0) - dot(&row, &row);
        if !pivot.is_finite() || pivot <= 0.0 {
            return None;
        }
        row.push(pivot.sqrt());
        step.push((-dot(column, residual(i)) - dot(&row[..i], &step)) / row[i]);
        lower.push(row);
    }
    // In y = Lᵀ Δ coordinates, the constrained optimum is the closest
    // point to the unconstrained step y on (C L⁻ᵀ)y = -e. Orthogonalize
    // the equality rows there rather than factor an indefinite KKT matrix.
    let mut basis: Vec<Vec<f64>> = Vec::new();
    for (k, &error) in equality.iter().enumerate() {
        let mut row = Vec::with_capacity(n);
        for i in 0..n {
            row.push((equality_columns[i][k] - dot(&lower[i][..i], &row)) / lower[i][i]);
        }
        let original_rhs = -error - dot(&row, &step);
        let original_norm = dot(&row, &row).sqrt();
        for axis in &basis {
            let projection = dot(axis, &row);
            for (v, a) in row.iter_mut().zip(axis) {
                *v -= projection * a;
            }
        }
        let length = dot(&row, &row).sqrt();
        if !length.is_finite() {
            return None;
        }
        if basis.len() == n || length <= 1e-10 * original_norm {
            // No remaining direction can correct this row independently.
            // The remarch still checks the entire handoff in physical units,
            // including pose norms that cannot be tested one row at a time.
            continue;
        }
        if !original_rhs.is_finite() {
            return None;
        }
        for (v, y) in row.iter_mut().zip(&mut step) {
            *v /= length;
            *y += original_rhs / length * *v;
        }
        basis.push(row);
    }
    for i in (0..n).rev() {
        let tail: f64 = (i + 1..n).map(|j| lower[j][i] * step[j]).sum();
        step[i] = (step[i] - tail) / lower[i][i];
    }
    Some(step)
}
