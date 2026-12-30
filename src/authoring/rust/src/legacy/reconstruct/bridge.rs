//! BuildBridgeSystem uses a cubic between two poses with tangent lengths
//! 0.3 times their separation. Fit one time cubic per body rate, coasting.
use super::fit::{Mode, Span, fit};
use kexedit_trajectory_kernel::{
    State,
    policy::{Constants, Energy, Shape, advance},
};
use std::array::from_fn;

fn forward([x, y, z, w]: [f64; 4]) -> [f64; 3] {
    [
        -2. * (x * z + w * y),
        2. * (w * x - y * z),
        2. * (x * x + y * y) - 1.,
    ]
}
pub(super) fn distance<const N: usize>(a: [f64; N], b: [f64; N]) -> f64 {
    a.iter()
        .zip(b)
        .map(|(x, y)| (x - y).powi(2))
        .sum::<f64>()
        .sqrt()
}

pub(super) fn lanes(end: usize) -> [Vec<Span>; 3] {
    from_fn(|_| {
        vec![Span {
            start: 0,
            end,
            from: None,
            to: None,
            hold: false,
        }]
    })
}

pub(super) fn close(
    start: State,
    mut end: State,
    c: Constants,
    remaining: usize,
) -> Option<Vec<[f64; 3]>> {
    if distance(start.rotation, end.rotation) > 2_f64.sqrt() {
        end.rotation = end.rotation.map(|x| -x);
    }
    let a = start.position;
    let b = end.position;
    let d = distance(a, b);
    let f = forward(start.rotation);
    let g = forward(end.rotation);
    let position = |u: f64| -> [f64; 3] {
        let v = 1. - u;
        from_fn(|i| {
            a[i] * v * v * (1. + 2. * u)
                + b[i] * u * u * (1. + 2. * v)
                + 0.9 * d * u * v * (v * f[i] - u * g[i])
        })
    };
    // Estimate time from height and travel; only an actual free replay can close.
    let mut schedule = vec![0.];
    let mut speed = start.speed;
    let mut travel = 0.;
    let mut previous = a;
    for i in 1..=100 {
        let p = position(i as f64 / 100.);
        let ds = distance(previous, p);
        travel += ds;
        let v = (start.speed.powi(2) - 2. * c.g * (p[1] - a[1] + c.friction * travel)).sqrt();
        schedule.push(schedule.last()? + 2. * ds / (v + speed));
        previous = p;
        speed = v;
    }
    let duration = *schedule.last()?;
    let estimate = (duration * 100.).round() as usize;
    if !(4..=remaining).contains(&estimate) {
        return None;
    }
    let mut best = None;
    let mut error = f64::INFINITY;
    for n in (estimate - 2).max(4)..=(estimate + 2).min(remaining) {
        let reference: Vec<_> = (0..=n)
            .map(|i| {
                let time = duration * i as f64 / n as f64;
                let j = schedule.partition_point(|t| *t < time).clamp(1, 100);
                let u = ((j - 1) as f64
                    + (time - schedule[j - 1]) / (schedule[j] - schedule[j - 1]))
                    / 100.;
                State {
                    position: position(u),
                    rotation: from_fn(|k| start.rotation[k] * (1. - u) + end.rotation[k] * u),
                    speed: start.speed * (1. - u) + speed * u,
                    distance: start.distance + travel * u,
                }
            })
            .collect();
        let Some(w) = fit(Mode::Bridge, &reference, &lanes(n), c) else {
            continue;
        };
        let mut state = start;
        let mut cost = 0.;
        for (i, &omega) in w.iter().enumerate() {
            let Ok((_, next)) = advance(&state, Shape::Rates(omega), Energy::Free, 100., c, i)
            else {
                cost = f64::INFINITY;
                break;
            };
            state = next;
            cost += distance(state.position, reference[i + 1].position).powi(2);
        }
        let gap = distance(state.position, end.position);
        let turn = distance(state.rotation, end.rotation);
        // Check numerical closure in the replay, not in the linear model.
        if gap < 0.001 && turn < 0.0001 && cost < error {
            best = Some(w);
            error = cost;
        }
    }
    best
}
