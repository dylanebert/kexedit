//! Fit timed cubic handles jointly against the free march. Eliminate a span's
//! unknowns at its start in a backward least-squares sweep. Only the current
//! three cubics are live, regardless of the number of keys in the file.
use kexedit_trajectory_kernel::{
    State,
    policy::{Constants, Energy, Shape, advance},
};
use std::array::from_fn;

type Command = [f64; 3];
type Pose = [f64; 9];
// Pose error, four control values per lane and an affine constant.
const ONE: usize = 21;
type Row = [f64; 22];
type Cost = [Row; 22];
#[derive(Clone, Copy)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub from: Option<f64>,
    pub to: Option<f64>,
    pub hold: bool,
}
impl Span {
    fn row(&self, tick: usize, lane: usize) -> Row {
        let mut row = [0.; 22];
        let first = 9 + 4 * lane;
        if self.hold {
            row[ONE] = self.from.unwrap();
            return row;
        }
        let u = (tick - self.start) as f64 + 0.5;
        let u = u / (self.end - self.start) as f64;
        let v = 1. - u;
        row[first..first + 4].copy_from_slice(&[
            v * v * v,
            3. * u * v * v,
            3. * u * u * v,
            u * u * u,
        ]);
        for (i, known) in [(first, self.from), (first + 3, self.to)] {
            if let Some(x) = known {
                row[ONE] += x * row[i];
                row[i] = 0.;
            }
        }
        row
    }
}
fn pose(s: State) -> Pose {
    let [x, y, z] = s.position;
    let [a, b, c, d] = s.rotation;
    [x, y, z, a, b, c, d, s.speed, s.distance]
}
fn state([x, y, z, a, b, c, d, speed, distance]: Pose) -> State {
    let len = (a * a + b * b + c * c + d * d).sqrt();
    State {
        position: [x, y, z],
        rotation: [a, b, c, d].map(|q| q / len),
        speed,
        distance,
    }
}
#[derive(Clone, Copy)]
pub enum Mode {
    Coast,
    Bridge,
}
impl Mode {
    fn step(self, x: Pose, w: Command, c: Constants) -> Option<Pose> {
        let [normal, lateral, roll] = w;
        let shape = match self {
            Self::Coast => Shape::Forces {
                normal,
                lateral,
                roll,
            },
            Self::Bridge => Shape::Rates(w),
        };
        Some(pose(
            advance(&state(x), shape, Energy::Free, 100., c, 0).ok()?.1,
        ))
    }
}
fn add(dst: &mut Row, src: &Row, scale: f64) {
    for (a, b) in dst.iter_mut().zip(src) {
        *a += scale * b;
    }
}
fn dot(a: &Row, b: &Row) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}
fn square(cost: &mut Cost, row: &Row, weight: f64) {
    for (dst, &v) in cost.iter_mut().zip(row) {
        if v != 0. {
            add(dst, row, v * weight)
        }
    }
}

// Differentiate the actual one-step policy, never a whole (possibly refused)
// replay. The affine term carries the defect between adjacent trial states.
fn linear(
    mode: Mode,
    x: Pose,
    w: Command,
    base: Pose,
    next: Pose,
    controls: &[Row; 3],
    c: Constants,
) -> Option<[Row; 9]> {
    let y = mode.step(x, w, c)?;
    let mut rows = [[0.; 22]; 9];
    for i in 0..9 {
        rows[i][ONE] = y[i] - next[i];
    }
    for j in 0..11 {
        let mut a = x;
        let mut b = w;
        let eps = 1e-7;
        let mut delta = [0.; 22];
        if j < 8 {
            a[j] += eps;
            delta[j] = 1.;
            delta[ONE] = base[j] - x[j];
        } else {
            b[j - 8] += eps;
            delta = controls[j - 8];
            delta[ONE] -= w[j - 8];
        }
        let moved = mode.step(a, b, c)?;
        for i in 0..9 {
            add(&mut rows[i], &delta, (moved[i] - y[i]) / eps);
        }
    }
    rows[8][8] = 1.;
    rows[8][ONE] += base[8] - x[8];
    Some(rows)
}
// Substitute next_pose = rows * current in the remaining quadratic cost.
fn propagate(cost: &mut Cost, rows: &[Row; 9]) {
    let mut left = *cost;
    left[..9].fill([0.; 22]);
    for (i, row) in rows.iter().enumerate() {
        for (j, &v) in row.iter().enumerate() {
            if v != 0. {
                add(&mut left[j], &cost[i], v);
            }
        }
    }
    for (out, src) in cost.iter_mut().zip(left) {
        *out = src;
        out[..9].fill(0.);
        for (row, &v) in rows.iter().zip(&src) {
            if v != 0. {
                add(out, row, v);
            }
        }
    }
}
struct Choice {
    tick: usize,
    index: usize,
    rule: Row,
}
fn minimize(cost: &mut Cost, index: usize, tick: usize, choices: &mut Vec<Choice>) -> Option<()> {
    let pivot = cost[index][index];
    if !pivot.is_finite() || pivot <= 0. {
        return None;
    }
    let mut rule = cost[index].map(|v| -v / pivot);
    rule[index] = 0.;
    for row in cost.iter_mut() {
        add(row, &rule, row[index]);
        row[index] = 0.;
    }
    cost[index] = [0.; 22];
    choices.push(Choice { tick, index, rule });
    Some(())
}
fn boundary(cost: &mut Cost, choices: &mut Vec<Choice>, span: Span, l: usize) -> Option<()> {
    if span.hold {
        return Some(());
    }
    let first = 9 + 4 * l;
    for i in 1..=if span.to.is_none() { 3 } else { 2 } {
        minimize(cost, first + i, span.start, choices)?;
    }
    // An unfixed entry value is the preceding span's exit, not a new key.
    if span.from.is_none() {
        if span.start == 0 {
            minimize(cost, first, 0, choices)?;
        } else {
            cost.swap(first, first + 3);
            for row in cost {
                row.swap(first, first + 3);
            }
        }
    }
    Some(())
}
fn score(mode: Mode, cost: &mut Cost, base: Pose, next: Pose, last: bool) {
    if let Mode::Bridge = mode {
        // Follow the endpoint cubic, constraining the terminal pose but not speed.
        for (i, row) in cost.iter_mut().enumerate().take(7) {
            row[i] += match (last, i < 3) {
                (true, true) => 1e4,
                (true, false) => 2.25e6,
                (false, true) => 0.1,
                _ => 0.,
            };
        }
        return;
    }
    // Remove first-order motion along the guide before measuring pose error.
    // Express quaternion error on a 22.5 m lever arm and speed error over
    // half a second. The final station has the weight of one second of travel.
    let ds = next[8] - base[8];
    for (i, scale) in [1., 1., 1., 45., 45., 45., 45., 0.5, 1.]
        .into_iter()
        .enumerate()
    {
        let mut row = [0.; 22];
        row[i] = 1.;
        if i != 8 {
            row[8] = -(next[i] - base[i]) / ds;
        }
        square(cost, &row, scale * scale * if last { 10. } else { 0.1 });
    }
}
// Relative quaternion log over 10 ms, then invert the incoming heart load.
// This is a regularization target, not a per-tick authored control.
fn target(a: State, b: State, g: f64) -> Command {
    let [x, y, z, w] = a.rotation;
    let [i, j, k, t] = b.rotation;
    let v = [
        w * i - x * t - y * k + z * j,
        w * j - y * t - z * i + x * k,
        -w * k + z * t + x * j - y * i,
    ];
    let len = v.iter().map(|a| a * a).sum::<f64>().sqrt();
    let scale = if len == 0. {
        200.
    } else {
        200. * len.min(1.).asin() / len
    };
    let [p, q, r] = v.map(|x| x * scale);
    [
        1. - 2. * (x * x + z * z) + a.speed * p / g,
        2. * (x * y + w * z) - a.speed * q / g,
        r,
    ]
}
pub fn fit(
    mode: Mode,
    reference: &[State],
    lanes: &[Vec<Span>; 3],
    c: Constants,
) -> Option<Vec<Command>> {
    let n = reference.len() - 1;
    let base: Vec<_> = reference.iter().copied().map(pose).collect();
    let mut x = base.clone();
    let target: Vec<_> = match mode {
        Mode::Coast => reference
            .windows(2)
            .map(|s| target(s[0], s[1], c.g))
            .collect(),
        Mode::Bridge => vec![[0.; 3]; n],
    };
    let mut w = target.clone();
    let mut proposal = vec![[0.; 3]; n];
    for iteration in 0..12 {
        let mut cost = [[0.; 22]; 22];
        let mut choices = Vec::new();
        let mut at = lanes.each_ref().map(|l| l.len());
        for i in (0..n).rev() {
            score(mode, &mut cost, base[i], base[i + 1], i + 1 == n);
            let samples = from_fn(|l| lanes[l][at[l] - 1].row(i, l));
            let rows = linear(mode, x[i], w[i], base[i], base[i + 1], &samples, c)?;
            propagate(&mut cost, &rows);
            for l in 0..3 {
                let mut row = samples[l];
                row[ONE] -= target[i][l];
                square(
                    &mut cost,
                    &row,
                    match mode {
                        Mode::Coast => 0.03,
                        Mode::Bridge => 0.001,
                    },
                );
                let span = lanes[l][at[l] - 1];
                if span.start == i {
                    boundary(&mut cost, &mut choices, span, l)?;
                    at[l] -= 1;
                }
            }
        }
        let mut vars = [0.; 22];
        vars[ONE] = 1.;
        let mut change: f64 = 0.;
        // Recompute local derivatives rather than storing a dense matrix per
        // tick in browser memory. Keep the old state until its last use.
        let mut previous = x[0];
        for i in 0..n {
            let samples = from_fn(|l| lanes[l][at[l]].row(i, l));
            for l in 0..3 {
                let span = lanes[l][at[l]];
                if span.start == i {
                    let j = 9 + 4 * l;
                    vars[j] = vars[j + 3];
                }
                if span.end == i + 1 {
                    at[l] += 1;
                }
            }
            while choices.last().is_some_and(|a| a.tick == i) {
                let a = choices.pop()?;
                vars[a.index] = dot(&a.rule, &vars);
            }
            proposal[i] = samples.map(|row| dot(&row, &vars));
            let rows = linear(mode, previous, w[i], base[i], base[i + 1], &samples, c)?;
            previous = x[i + 1];
            let y = rows.map(|row| dot(&row, &vars));
            vars[..9].copy_from_slice(&y);
            let damp = if iteration == 0 { 1. } else { 0.45 };
            x[i + 1] = from_fn(|j| x[i + 1][j] + damp * (base[i + 1][j] + y[j] - x[i + 1][j]));
            for j in 0..3 {
                let diff = proposal[i][j] - w[i][j];
                change = change.max(diff.abs());
                w[i][j] += damp * diff;
            }
        }
        if change < 1e-6 {
            break;
        }
    }
    Some(proposal)
}
