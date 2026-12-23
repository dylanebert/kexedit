//! Fit sparse parameters along proposed arrivals, then qualify by native replay.

use super::{
    Pose, RailPair, RateCosts, damped_step_with_cross,
    defect::{Components, linearize},
    dot, norm, project_rail_pairs,
};
use kexedit_trajectory_kernel::{
    State,
    policy::{Constants, Energy, Shape, Stop, advance},
};

#[derive(Clone, Copy)]
pub struct Key {
    pub tick: f64,
    pub value: f64,
    /// Positive skew of the archived polynomial transition starting here.
    pub skew: f64,
}

pub type Controls = [Vec<Key>; 3];

#[derive(Clone, Copy, PartialEq)]
pub enum Parameter {
    Time,
    Value,
}

/// One scaled direction in key space. A held value uses the same direction at
/// both ends. Omitted fields stay fixed. Lane order is normal, lateral, roll.
#[derive(Clone, Copy)]
pub struct Variable {
    pub lane: usize,
    pub first: usize,
    pub last: usize,
    pub parameter: Parameter,
    pub scale: f64,
}

/// Inverse residual scales. The guide orientation residual uses quaternion
/// components in a continuous hemisphere; guide speed is in m/s.
#[derive(Clone, Copy)]
pub struct Weights {
    pub midpoint: f64,
    pub axis: f64,
    pub guide_position: f64,
    pub guide_orientation: f64,
    pub guide_speed: f64,
}

#[derive(Clone, Copy)]
pub struct SpeedTarget {
    pub mps: f64,
    /// The replay error must be strictly below this limit in m/s.
    pub limit_mps: f64,
}

impl SpeedTarget {
    fn valid(self) -> bool {
        self.mps.is_finite() && positive_limit(self.limit_mps)
    }
}

pub struct Problem<'a> {
    /// Reference arrivals, starting at the immutable native entry state.
    pub guide: &'a [State],
    pub energy: &'a [Energy],
    pub constants: Constants,
    pub rails: &'a [RailPair],
    pub rail_offset: f64,
    pub radius_ticks: usize,
    /// Optional interior arrival tick and required speed.
    pub launch_speed: Option<(usize, SpeedTarget)>,
    pub exit_speed: SpeedTarget,
    /// Terminal position and unit rotation with an inclusive component limit.
    pub exit_pose: Option<(Pose, f64)>,
    pub weights: Weights,
    pub guide_stride_ticks: usize,
    pub rate_costs: Option<RateCosts>,
}

#[derive(Debug)]
pub enum Failure {
    InvalidInput,
    Local(Stop),
    Replay(Stop),
    Singular,
    CollapsedSpan,
    LaunchSpeed {
        tick: usize,
        actual: f64,
        target: f64,
    },
    ExitSpeed {
        actual: f64,
        target: f64,
    },
    ExitPose {
        position: f64,
        orientation: f64,
    },
}

pub struct Correction {
    /// Unscaled-by-step change in the dimensionless variable coordinates.
    pub variables: Vec<f64>,
    /// Affine state correction before limiting or quaternion normalization.
    pub arrivals: Vec<Components>,
    pub max_defect: f64,
}

pub struct Fit {
    pub controls: Controls,
    pub arrivals: Vec<State>,
    pub corrections: Vec<(f64, f64)>, // (max local defect, applied fraction)
}

fn components(s: State) -> Components {
    [
        s.position[0],
        s.position[1],
        s.position[2],
        s.rotation[0],
        s.rotation[1],
        s.rotation[2],
        s.rotation[3],
        s.speed,
    ]
}

fn valid_controls(keys: &Controls, ticks: usize, gap: f64) -> bool {
    keys.iter().all(|a| {
        a.len() >= 2
            && a[0].tick == 0.0
            && a.last().unwrap().tick >= ticks as f64
            && a.windows(2).all(|w| w[1].tick - w[0].tick >= gap)
            && a.iter().all(|k| {
                k.tick.is_finite() && k.value.is_finite() && k.skew.is_finite() && k.skew > 0.0
            })
    })
}

fn samples(keys: &Controls, vars: &[Variable], ticks: usize) -> (Vec<[f64; 3]>, Vec<f64>) {
    let mut values = vec![[0.0; 3]; ticks];
    // Each variable affects only its own lane.
    let mut jac = vec![0.0; ticks * vars.len()];
    for (lane, keys) in keys.iter().enumerate() {
        let mut i = 0;
        for tick in 0..ticks {
            let clock = tick as f64 + 0.5;
            while clock >= keys[i + 1].tick {
                i += 1;
            }
            let (l, r) = (keys[i], keys[i + 1]);
            let width = r.tick - l.tick;
            let q = (clock - l.tick) / width;
            let p = 2.0 * l.skew.max(l.skew.recip());
            let t = if l.skew >= 1.0 { q } else { 1.0 - q };
            let w = t.powf(p) * (1.0 + p * (1.0 - t));
            let w = if l.skew >= 1.0 { w } else { 1.0 - w };
            values[tick][lane] = l.value + (r.value - l.value) * w;
            let slope = (r.value - l.value) * p * (p + 1.0) * t.powf(p - 1.0) * (1.0 - t) / width;
            for (j, v) in vars.iter().enumerate().filter(|(_, v)| v.lane == lane) {
                let (f, scale) = match v.parameter {
                    Parameter::Time => (q, -slope * v.scale),
                    Parameter::Value => (w, v.scale),
                };
                let affected = |k| (v.first..=v.last).contains(&k) as u8 as f64;
                jac[tick * vars.len() + j] =
                    scale * (affected(i) * (1.0 - f) + affected(i + 1) * f);
            }
        }
    }
    (values, jac)
}

/// Derive v6 force samples without cutting or retiming a span at the exit.
pub fn force_samples(keys: &Controls, ticks: usize) -> Result<Vec<[f64; 3]>, Failure> {
    if !valid_controls(keys, ticks, 1.0) || keys.iter().flatten().any(|k| k.tick.fract() != 0.0) {
        return Err(Failure::InvalidInput);
    }
    Ok(samples(keys, &[], ticks).0)
}

pub fn replay(problem: &Problem<'_>, keys: &Controls) -> Result<Vec<State>, Failure> {
    let mut state = *problem.guide.first().ok_or(Failure::InvalidInput)?;
    let mut path = vec![state];
    for (i, ([normal, lateral, roll], &energy)) in force_samples(keys, problem.energy.len())?
        .into_iter()
        .zip(problem.energy)
        .enumerate()
    {
        (_, state) = advance(
            &state,
            Shape::Forces {
                normal,
                lateral,
                roll,
            },
            energy,
            100.0,
            problem.constants,
            i,
        )
        .map_err(Failure::Replay)?;
        path.push(state);
    }
    Ok(path)
}

fn rail_frame(q: [f64; 4], offset: f64) -> [[f64; 3]; 2] {
    let [x, y, z, w] = q.map(|v| v / norm(q));
    [
        [
            2.0 * (x * y - z * w),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z + x * w),
        ]
        .map(|v| v * offset),
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y + z * w),
            2.0 * (x * z - y * w),
        ],
    ]
}

/// The caller's rail, guide and rate objective with arrival equalities.
/// This computes a local model, not a qualified motion.
pub fn correction(
    problem: &Problem<'_>,
    path: &[State],
    keys: &Controls,
    vars: &[Variable],
    drag: f64,
) -> Result<Correction, Failure> {
    let n = problem.energy.len();
    let m = vars.len();
    let w = problem.weights;
    let nonnegative = |v: f64| v.is_finite() && v >= 0.0;
    if problem.guide_stride_ticks == 0
        || ![
            w.midpoint,
            w.axis,
            w.guide_position,
            w.guide_orientation,
            w.guide_speed,
        ]
        .into_iter()
        .all(nonnegative)
        || problem.rate_costs.as_ref().is_some_and(|c| {
            !c.scales.iter().all(|&v| v.is_finite() && v > 0.0)
                || !nonnegative(c.excess_weight)
                || !nonnegative(c.change_weight)
        })
        || n == 0
        || m == 0
        || path.len() != n + 1
        || problem.guide.len() != n + 1
        || components(path[0]) != components(problem.guide[0])
        || problem
            .launch_speed
            .is_some_and(|(tick, speed)| tick == 0 || tick >= n || !speed.valid())
        || problem.exit_pose.is_some_and(|(pose, limit)| {
            !positive_limit(limit)
                || !pose.position.iter().all(|v| v.is_finite())
                || (norm(pose.rotation) - 1.0).abs() > 1e-6
                || !pose.rotation.iter().all(|v| v.is_finite())
        })
        || !problem.exit_speed.valid()
        || !drag.is_finite()
        || drag <= 0.0
        || !valid_controls(keys, n, 0.99)
        || vars.iter().any(|v| {
            v.lane >= 3
                || v.first == 0
                || v.first > v.last
                || v.last >= keys[v.lane].len()
                || (v.parameter == Parameter::Time && v.last == keys[v.lane].len() - 1)
                || !v.scale.is_finite()
                || v.scale <= 0.0
        })
    {
        return Err(Failure::InvalidInput);
    }
    let (u, jac) = samples(keys, vars, n);
    let stride = m + 1;
    let mut d = vec![[0.0; 8]; (n + 1) * stride];
    let mut max_defect: f64 = 0.0;
    for i in 0..n {
        let model = linearize(
            path[i],
            path[i + 1],
            u[i],
            problem.energy[i],
            100.0,
            problem.constants,
            i,
        )
        .map_err(Failure::Local)?;
        max_defect = max_defect.max(model.defect.into_iter().map(f64::abs).fold(0.0, f64::max));
        for (j, var) in vars.iter().enumerate() {
            let mut forces = [0.0; 3];
            forces[var.lane] = jac[i * m + j];
            d[(i + 1) * stride + j] = model.propagate(d[i * stride + j], forces);
        }
        d[(i + 2) * stride - 1] = model.correct(d[(i + 1) * stride - 1], [0.0; 3]);
    }
    let poses: Vec<_> = path
        .iter()
        .map(|s| Pose {
            position: s.position,
            rotation: s.rotation,
        })
        .collect();
    let projections = project_rail_pairs(
        &poses,
        problem.rail_offset,
        problem.rails,
        problem.radius_ticks,
    )
    .ok_or(Failure::InvalidInput)?;
    let mut rows = vec![Vec::new(); stride];
    for p in projections {
        let i = p.segment;
        let f = p.fraction;
        let q = std::array::from_fn(|k| {
            path[i].rotation[k] + f * (path[i + 1].rotation[k] - path[i].rotation[k])
        });
        let frame = rail_frame(q, problem.rail_offset);
        let derivatives: [_; 4] = std::array::from_fn(|k| {
            let mut q = q;
            q[k] += 1e-6;
            let next = rail_frame(q, problem.rail_offset);
            std::array::from_fn::<_, 2, _>(|a| {
                std::array::from_fn::<_, 3, _>(|b| (next[a][b] - frame[a][b]) / 1e-6)
            })
        });
        for (j, col) in rows.iter_mut().enumerate() {
            let a = d[i * stride + j];
            let b = d[(i + 1) * stride + j];
            let dx: Components = std::array::from_fn(|k| a[k] + f * (b[k] - a[k]));
            let delta = |kind: usize, k: usize| {
                (0..4)
                    .map(|l| derivatives[l][kind][k] * dx[l + 3])
                    .sum::<f64>()
            };
            let mut center: [f64; 3] = std::array::from_fn(|k| dx[k] + delta(0, k));
            let mut edge: [f64; 3] = std::array::from_fn(|k| delta(1, k));
            let along = dot(&center, &p.tangent);
            for (k, val) in center.iter_mut().enumerate() {
                *val -= along * p.tangent[k];
                if j == m {
                    *val += p.midpoint_residual[k];
                }
            }
            if j == m {
                for (k, val) in edge.iter_mut().enumerate() {
                    *val += p.axis_residual[k];
                }
            }
            let along = dot(&edge, &p.tangent);
            col.extend(center.map(|v| v * w.midpoint));
            col.extend(std::array::from_fn::<_, 3, _>(|k| {
                (edge[k] - along * p.tangent[k]) * w.axis
            }));
        }
    }
    let guide_weights = [
        w.guide_position,
        w.guide_position,
        w.guide_position,
        w.guide_orientation,
        w.guide_orientation,
        w.guide_orientation,
        w.guide_orientation,
        w.guide_speed,
    ];
    for i in (0..=n).step_by(problem.guide_stride_ticks) {
        let state = components(path[i]);
        let prior = components(problem.guide[i]);
        for (j, col) in rows.iter_mut().enumerate() {
            for (k, weight) in guide_weights.into_iter().enumerate() {
                col.push(
                    (d[i * stride + j][k] + if j == m { state[k] - prior[k] } else { 0.0 })
                        * weight,
                );
            }
        }
    }
    // Each variable shares the rail and guide rows, then pairs only with
    // its own lane's rate residuals (including that lane's excess rows).
    let residual = rows.pop().unwrap();
    let shared = residual.len();
    let mut residuals = [residual.clone(), residual.clone(), residual];
    if let Some(costs) = &problem.rate_costs {
        for (lane, scale) in costs.scales.into_iter().enumerate() {
            let mut columns: Vec<_> = rows
                .iter_mut()
                .enumerate()
                .filter(|(j, _)| vars[*j].lane == lane)
                .collect();
            columns.push((m, &mut residuals[lane]));
            let rate = |i: usize, j: usize| {
                let value = |t: usize| if j == m { u[t][lane] } else { jac[t * m + j] } / scale;
                (value(i + 1) - value(i)) * 100.0
            };
            for i in 0..n - 1 {
                let actual = rate(i, m);
                if actual.abs() > 1.0 {
                    for (j, col) in &mut columns {
                        col.push(
                            (rate(i, *j) - if *j == m { actual.signum() } else { 0.0 })
                                * costs.excess_weight,
                        );
                    }
                }
                if i + 2 < n {
                    for (j, col) in &mut columns {
                        col.push((rate(i + 1, *j) - rate(i, *j)) * costs.change_weight);
                    }
                }
            }
        }
    }
    for (j, col) in rows.iter_mut().enumerate() {
        col.extend((0..m).map(|k| if k == j { drag } else { 0.0 }));
    }
    for residual in &mut residuals {
        // A lane without variables never enters the step's dot products.
        if residual.iter().any(|v| !v.is_finite()) {
            return Err(Failure::Singular);
        }
        residual.extend(std::iter::repeat_n(0.0, m));
    }
    let mut equalities = Vec::new();
    if let Some((tick, target)) = problem.launch_speed {
        equalities.push((tick, 7, target.mps, target.limit_mps));
    }
    if let Some((pose, limit)) = problem.exit_pose {
        let q = aligned(pose.rotation, path[n].rotation);
        // The remaining component follows from unit length on this hemisphere.
        let dependent = (0..4)
            .max_by(|&a, &b| q[a].abs().total_cmp(&q[b].abs()))
            .unwrap()
            + 3;
        for (k, target) in pose.position.into_iter().chain(q).enumerate() {
            if k != dependent {
                equalities.push((n, k, target, limit));
            }
        }
    }
    equalities.push((n, 7, problem.exit_speed.mps, problem.exit_speed.limit_mps));
    let mut equality = vec![Vec::new(); m];
    let mut errors = Vec::new();
    for (tick, k, target, tolerance) in equalities {
        let block = &d[tick * stride..(tick + 1) * stride];
        let error = components(path[tick])[k] - target + block[m][k];
        let misses = if k == 7 {
            speed_misses(error, tolerance)
        } else {
            pose_misses(error, tolerance)
        };
        if misses && block[..m].iter().all(|v| v[k] == 0.0) {
            return Err(Failure::Singular);
        }
        for (col, v) in equality.iter_mut().zip(block) {
            col.push(v[k]);
        }
        errors.push(error);
    }
    let cross = |i: usize, j: usize| {
        if vars[i].lane == vars[j].lane {
            dot(&rows[i], &rows[j])
        } else {
            dot(&rows[i][..shared], &rows[j][..shared])
        }
    };
    let variables = damped_step_with_cross(
        &rows,
        |i| &residuals[vars[i].lane],
        &equality,
        &errors,
        0.0,
        cross,
    )
    .ok_or(Failure::Singular)?;
    let arrivals = d
        .chunks_exact(stride)
        .map(|block| {
            std::array::from_fn(|k| {
                block[..m]
                    .iter()
                    .zip(&variables)
                    .map(|(v, z)| v[k] * z)
                    .sum::<f64>()
                    + block[m][k]
            })
        })
        .collect();
    Ok(Correction {
        variables,
        arrivals,
        max_defect,
    })
}

fn aligned(target: [f64; 4], actual: [f64; 4]) -> [f64; 4] {
    if dot(&target, &actual) < 0.0 {
        target.map(|v| -v)
    } else {
        target
    }
}

fn positive_limit(limit: f64) -> bool {
    limit.is_finite() && limit > 0.0
}

fn speed_misses(error: f64, limit: f64) -> bool {
    error.abs() >= limit
}

fn pose_misses(error: f64, limit: f64) -> bool {
    error.abs() > limit
}

fn check_handoffs(problem: &Problem<'_>, arrivals: &[State]) -> Result<(), Failure> {
    if let Some((tick, target)) = problem.launch_speed {
        let actual = arrivals[tick].speed;
        if speed_misses(actual - target.mps, target.limit_mps) {
            return Err(Failure::LaunchSpeed {
                tick,
                actual,
                target: target.mps,
            });
        }
    }
    let end = arrivals.last().unwrap();
    let target = problem.exit_speed;
    if speed_misses(end.speed - target.mps, target.limit_mps) {
        return Err(Failure::ExitSpeed {
            actual: end.speed,
            target: target.mps,
        });
    }
    if let Some((pose, limit)) = problem.exit_pose {
        let max_error = |a: &[f64], b: &[f64]| {
            a.iter()
                .zip(b)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f64::max)
        };
        let position = max_error(&end.position, &pose.position);
        let orientation = max_error(&end.rotation, &aligned(pose.rotation, end.rotation));
        if pose_misses(position, limit) || pose_misses(orientation, limit) {
            return Err(Failure::ExitPose {
                position,
                orientation,
            });
        }
    }
    Ok(())
}

/// First move times and values, then round and refit values. Only the final
/// uninterrupted native replay determines whether the handoffs were met.
pub fn fit(problem: &Problem<'_>, seed: &Controls, vars: &[Variable]) -> Result<Fit, Failure> {
    let mut path = problem.guide.to_vec();
    let mut controls = seed.clone();
    let mut corrections = Vec::new();
    let amplitudes: Vec<_> = vars
        .iter()
        .copied()
        .filter(|v| v.parameter == Parameter::Value)
        .collect();
    for (active, budget) in [(vars, 12), (amplitudes.as_slice(), 10)] {
        for iteration in 0..budget {
            let c = correction(
                problem,
                &path,
                &controls,
                active,
                if iteration < 4 { 10.0 } else { 3.0 },
            )?;
            let max_z = c.variables.iter().map(|v| v.abs()).fold(0.01, f64::max);
            let max_pos = c
                .arrivals
                .iter()
                .flat_map(|v| &v[..3])
                .map(|v| v.abs())
                .fold(0.01, f64::max);
            let mut step = 1.0_f64.min(0.75 / max_z).min(0.6 / max_pos);
            loop {
                let mut trial = controls.clone();
                for (v, z) in active.iter().zip(&c.variables) {
                    for key in &mut trial[v.lane][v.first..=v.last] {
                        match v.parameter {
                            Parameter::Time => key.tick += step * z * v.scale,
                            Parameter::Value => key.value += step * z * v.scale,
                        }
                    }
                }
                if valid_controls(&trial, problem.energy.len(), 0.99) {
                    controls = trial;
                    break;
                }
                step *= 0.5;
                if step < 1e-7 {
                    return Err(Failure::CollapsedSpan);
                }
            }
            for (s, dx) in path.iter_mut().zip(&c.arrivals).skip(1) {
                for (v, x) in s
                    .position
                    .iter_mut()
                    .chain(&mut s.rotation)
                    .chain([&mut s.speed])
                    .zip(dx)
                {
                    *v += step * x;
                }
                let length = norm(s.rotation);
                s.rotation = s.rotation.map(|v| v / length);
            }
            corrections.push((c.max_defect, step));
        }
        for key in controls.iter_mut().flatten() {
            key.tick = key.tick.round_ties_even();
        }
    }
    let arrivals = replay(problem, &controls)?;
    check_handoffs(problem, &arrivals)?;
    Ok(Fit {
        controls,
        arrivals,
        corrections,
    })
}
