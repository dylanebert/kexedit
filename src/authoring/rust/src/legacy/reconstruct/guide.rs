//! Offline travel and frame changes for a time-keyed free force section.
//! The legacy heart chord sets pitch speed; the rail chord sets rolling loss.
//! Only the import guide uses these chords, never the motion solver.
use crate::legacy::{G, MAX_TICKS, Node, number};
use kexedit_trajectory_kernel::{
    State,
    policy::{Constants, Energy, FORCE_FLOOR, Intent, Shape, advance},
};
use std::array::from_fn;

type V = [f64; 3];
fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross([x, y, z]: V, [a, b, c]: V) -> V {
    [y * c - z * b, z * a - x * c, x * b - y * a]
}
fn unit(a: V) -> V {
    let d = dot(a, a).sqrt();
    a.map(|x| x / d)
}
fn turn(v: V, axis: V, angle: f64) -> V {
    let (s, c) = angle.sin_cos();
    let t = cross(axis, v);
    let k = dot(v, axis) * (1. - c);
    from_fn(|i| v[i] * c + t[i] * s + axis[i] * k)
}
fn basis(up: V, forward: V) -> [V; 3] {
    [unit(cross(forward, up)), up, forward.map(|x| -x)]
}

// Log of the relative frame, in local +X, +Y, -Z order.
fn rates(prev: [V; 3], next: [V; 3]) -> V {
    let m = prev.map(|a| next.map(|b| dot(a, b)));
    let v = [m[2][1] - m[1][2], m[0][2] - m[2][0], m[0][1] - m[1][0]];
    let len = dot(v, v).sqrt();
    let angle = len.atan2(m[0][0] + m[1][1] + m[2][2] - 1.);
    if len == 0. {
        [0.; 3]
    } else {
        v.map(|x| x * 100. * angle / len)
    }
}

pub(super) struct Guide {
    pub distance: Vec<f64>,
    rates: Vec<V>,
}
impl Guide {
    pub fn read(node: &Node, coast: &[Intent]) -> Option<Self> {
        let p = |i| number(node.point, i);
        let mut forward = [-p(12), p(16), p(20)];
        let mut right = [p(24), -p(28), -p(32)];
        let mut up = [p(36), -p(40), -p(44)];
        let h = p(104);
        let mut v = p(52);
        let mut heart = if p(72) > 0. { p(72) * 100. } else { v };
        // Stored specific energy can differ from the velocity at the driven handoff.
        let mut energy = p(56) - G * (p(4) - 0.9 * h * up[1] + (p(92) - p(100)) * p(108));
        let mut distance = vec![0.];
        let mut rotations = Vec::with_capacity(coast.len());
        for intent in coast {
            let Shape::Forces {
                normal,
                lateral,
                roll,
            } = intent.shape
            else {
                return None;
            };
            // v0.10.1 UpdateForcePoint yaws and pitches before applying the
            // change of rail offset. Roll then moves the rail, not the heart.
            let old = basis(up, forward);
            let pitch = G * (normal - up[1]) / heart / 100.;
            let yaw = G * (right[1] - lateral) / v / 100.;
            let f = turn(turn(forward, up, yaw), right, pitch);
            let r = turn(right, up, yaw);
            let u = unit(cross(r, f));
            let advance: V = from_fn(|i| (forward[i] + f[i]) * v / 200. + h * (u[i] - up[i]));
            right = unit(turn(r, f, roll / 100.));
            let rolled = unit(cross(right, f));
            let rail: V = from_fn(|i| advance[i] - h * (rolled[i] - up[i]));
            energy -= G
                * (advance[1] - 0.9 * h * (rolled[1] - up[1]) + p(108) * dot(rail, rail).sqrt())
                + p(112) * v * v * v / 100.;
            v = (2. * energy).sqrt();
            heart = 100. * dot(advance, advance).sqrt();
            if !(v > 0. && heart > 0. && v.is_finite() && heart.is_finite()) {
                return None;
            }
            forward = f;
            up = rolled;
            rotations.push(rates(old, basis(up, forward)));
            distance.push(distance.last()? + heart / 100.);
        }
        Some(Self {
            distance,
            rates: rotations,
        })
    }
    // Integrate the legacy change of frame over the modern step's travel.
    fn angular(&self, from: f64, to: f64) -> V {
        let mut w = [0.; 3];
        let first = self.distance.partition_point(|s| *s <= from) - 1;
        for i in first..self.rates.len() {
            let start = self.distance[i];
            if start >= to {
                break;
            }
            let end = self.distance[i + 1];
            let fraction = (end.min(to) - start.max(from)) / (end - start);
            for (a, b) in w.iter_mut().zip(self.rates[i]) {
                *a += fraction * b;
            }
        }
        w
    }
    pub fn replay(&self, initial: State, c: Constants) -> Option<Vec<State>> {
        let mut trace = vec![initial];
        let end = *self.distance.last()?;
        while trace.last()?.distance < end {
            let s = trace.last()?;
            if !s.speed.is_finite() || s.speed < FORCE_FLOOR || trace.len() >= MAX_TICKS {
                return None;
            }
            // Travel depends on the rates through free energy. Iterate that
            // estimate locally; the published motion still has a 100 Hz clock.
            let mut to = s.distance + s.speed / 100.;
            let mut next = *s;
            for _ in 0..3 {
                let w = self.angular(s.distance, to);
                next = advance(s, Shape::Rates(w), Energy::Free, 100., c, trace.len() - 1)
                    .ok()?
                    .1;
                to = next.distance;
            }
            if !to.is_finite() || to <= s.distance {
                return None;
            }
            trace.push(next);
        }
        Some(trace)
    }
}
