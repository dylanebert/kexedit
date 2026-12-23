//! Local amplitude fitting on a supplied force-authoring layout.

use crate::{LaneDocument, read_shaped_prescriptions, ride::source};
use kexedit_trajectory_kernel::{
    State, march, motion, policy::Refusal, prescriptions, publication::Verdict,
};

/// Heartline pose in the motion core's world frame: meters and a unit
/// quaternion in (x, y, z, w) order, with local -Z forward and +Y up.
#[derive(Clone, Copy)]
pub struct Pose {
    pub position: [f64; 3],
    pub rotation: [f64; 4],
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
    Stalled(Refusal),
    Unsatisfiable(Refusal),
}

pub struct Fit {
    pub controls: LaneDocument,
    pub outcome: Outcome,
    pub end_tick: usize,
    /// Present only for complete marches.
    pub seed_errors: Option<Errors>,
    pub errors: Option<Errors>,
    pub iterations: usize,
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
    prescriptions::check_intent_capacity(seed.length as u64).map_err(|e| e.to_string())?;
    for (i, quantity) in ["normalG", "lateralG", "rollRadPerSecond"]
        .into_iter()
        .enumerate()
    {
        if seed.initial_lanes[i].as_ref().map(|s| s.quantity) != Some(quantity) {
            return Err("force fit: expected Normal, Lateral and Roll-rate lanes".into());
        }
    }
    let valid_pose = |pose: &Pose| {
        pose.position.iter().all(|v| v.is_finite()) && (norm(pose.rotation) - 1.0).abs() < 1e-8
    };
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
    let mut used = vec![false; seed.transitions.len()];
    let mut values = Vec::with_capacity(groups.len());
    for group in groups {
        let first = group.first().and_then(|&i| seed.transitions.get(i));
        let Some(first) = first else {
            return Err("force fit: invalid amplitude group".into());
        };
        for &i in *group {
            let Some(span) = seed.transitions.get(i) else {
                return Err("force fit: invalid transition index".into());
            };
            if used[i] || span.lane != first.lane || span.lane as usize >= 3 || span.to != first.to
            {
                return Err("force fit: amplitude groups must be disjoint, with equal seeds in one force or roll-rate lane".into());
            }
            used[i] = true;
        }
        values.push(first.to);
    }

    let controls = |values: &[f64]| {
        let mut doc = seed.clone();
        for (&value, group) in values.iter().zip(groups) {
            for &i in *group {
                doc.transitions[i].to = value;
            }
        }
        doc
    };
    let evaluate = |values: &[f64]| evaluate(&controls(values), samples, exit, limits);
    let (mut outcome, mut end_tick, seed_trial) = evaluate(&values)?;
    let mut iterations = 0;
    let mut errors = None;
    let seed_errors = if let Some(mut trial) = seed_trial {
        let seed_errors = trial.errors;
        let mut damping = 1e-3;
        while !matches!(outcome, Outcome::Recovered)
            && iterations < limits.iterations
            && !values.is_empty()
        {
            iterations += 1;
            let mut columns = Vec::with_capacity(values.len());
            for (i, &value) in values.iter().enumerate() {
                let h = 1e-5 * value.abs().max(1.0);
                let mut probe = values.clone();
                let mut column = None;
                for step in [h, -h] {
                    probe[i] = value + step;
                    if let Ok((_, _, Some(probe))) = evaluate(&probe) {
                        column = Some(
                            probe
                                .residual
                                .iter()
                                .zip(&trial.residual)
                                .map(|(p, r)| (p - r) / step)
                                .collect::<Vec<_>>(),
                        );
                        break;
                    }
                }
                // No usable local linearization in this direction.
                columns.push(column.unwrap_or_else(|| vec![0.0; trial.residual.len()]));
            }
            if let Some(delta) = damped_step(&columns, &trial.residual, damping) {
                let candidate: Vec<_> = values.iter().zip(delta).map(|(v, d)| v + d).collect();
                if candidate.iter().all(|v| v.is_finite())
                    && let Ok((verdict, tick, Some(next))) = evaluate(&candidate)
                    && (matches!(verdict, Outcome::Recovered)
                        || dot(&next.residual, &next.residual)
                            < dot(&trial.residual, &trial.residual))
                {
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
    Ok(Fit {
        controls: controls(&values),
        outcome,
        end_tick,
        seed_errors,
        errors,
        iterations,
    })
}

struct Trial {
    residual: Vec<f64>,
    errors: Errors,
}

fn evaluate(
    document: &LaneDocument,
    samples: &[Sample],
    exit: &Exit,
    limits: &Limits,
) -> Result<(Outcome, usize, Option<Trial>), String> {
    let intents = read_shaped_prescriptions(document)?
        .resolve()
        .map_err(|e| e.to_string())?;
    let source = source(&document.state, document.length, &intents);
    let (initial, dt) = (source.initial, 1.0 / source.rate);
    let prefix = motion::evaluate_prefix(source).map_err(|e| e.diagnostic().to_owned())?;
    let tick = prefix.trajectory.end_tick();
    match prefix.trajectory.verdict {
        Verdict::Stalled(reason) => return Ok((Outcome::Stalled(reason), tick, None)),
        Verdict::Unsatisfiable(reason) => return Ok((Outcome::Unsatisfiable(reason), tick, None)),
        Verdict::Complete => {}
    }
    // Replay the resolved controls from entry at full precision, not the packed
    // publication rows or any states used by the optimizer as decision variables.
    let mut march = march(initial, &prefix.trajectory.inputs, dt).enumerate();
    let mut residual = Vec::new();
    let mut path = PoseError {
        position_m: 0.0,
        orientation_rad: 0.0,
    };
    let mut last = None;
    for sample in samples {
        let (_, state) = march
            .find(|(tick, _)| *tick == sample.tick)
            .expect("complete prefix");
        let error = pose_residual(
            state,
            &sample.pose,
            limits.path,
            &mut residual,
            (samples.len() as f64).sqrt().recip(),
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
    let exit_error = pose_residual(state, &exit.pose, limits.exit, &mut residual, 1.0);
    let speed = state.speed - exit.speed_mps;
    residual.push(speed / limits.exit_speed_mps);
    if !residual.iter().all(|v| v.is_finite()) || !dot(&residual, &residual).is_finite() {
        return Err("force fit: residual out of numeric range".into());
    }
    let within = |e: PoseError, limit: PoseError| {
        e.position_m <= limit.position_m && e.orientation_rad <= limit.orientation_rad
    };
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
        tick,
        Some(Trial {
            residual,
            errors: Errors {
                path,
                exit: exit_error,
                exit_speed_mps: speed.abs(),
            },
        }),
    ))
}

fn norm<const N: usize>(v: [f64; N]) -> f64 {
    v.into_iter().fold(0.0, f64::hypot)
}

fn pose_residual(
    state: State,
    target: &Pose,
    limit: PoseError,
    residual: &mut Vec<f64>,
    weight: f64,
) -> PoseError {
    let p = std::array::from_fn::<_, 3, _>(|i| state.position[i] - target.position[i]);
    let sign = if dot(&state.rotation, &target.rotation) < 0.0 {
        -1.0
    } else {
        1.0
    };
    let q = std::array::from_fn::<_, 4, _>(|i| state.rotation[i] - sign * target.rotation[i]);
    let sum = std::array::from_fn::<_, 4, _>(|i| state.rotation[i] + sign * target.rotation[i]);
    residual.extend(p.map(|v| (v / limit.position_m) * weight));
    residual.extend(q.map(|v| (v / limit.orientation_rad) * (2.0 * weight)));
    PoseError {
        position_m: norm(p),
        orientation_rad: 4.0 * norm(q).atan2(norm(sum)),
    }
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

/// Solve the damped normal equations by Cholesky. The diagonal scale keeps
/// damping relative to each amplitude's influence on the measured residual.
fn damped_step(columns: &[Vec<f64>], residual: &[f64], damping: f64) -> Option<Vec<f64>> {
    let n = columns.len();
    let mut lower: Vec<Vec<f64>> = Vec::with_capacity(n);
    let mut step = Vec::with_capacity(n);
    for (i, column) in columns.iter().enumerate() {
        let mut row = Vec::with_capacity(i + 1);
        for j in 0..i {
            row.push((dot(column, &columns[j]) - dot(&row, &lower[j][..j])) / lower[j][j]);
        }
        let square = dot(column, column);
        let pivot = square + damping * square.max(1.0) - dot(&row, &row);
        if !pivot.is_finite() || pivot <= 0.0 {
            return None;
        }
        row.push(pivot.sqrt());
        step.push((-dot(column, residual) - dot(&row[..i], &step)) / row[i]);
        lower.push(row);
    }
    for i in (0..n).rev() {
        let tail: f64 = (i + 1..n).map(|j| lower[j][i] * step[j]).sum();
        step[i] = (step[i] - tail) / lower[i][i];
    }
    Some(step)
}
