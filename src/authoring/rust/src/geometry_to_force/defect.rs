//! Local predictions about supplied guide states, not a qualified replay.

use kexedit_trajectory_kernel::{
    State,
    policy::{Constants, Energy, Shape, Stop, advance},
};

/// Position (m), quaternion (x, y, z, w), and speed (m/s). Travel is
/// accumulated by replay and does not feed back into the native step.
pub type Components = [f64; 8];

fn components(state: State) -> Components {
    let [a, b, c] = state.position;
    let [x, y, z, w] = state.rotation;
    [a, b, c, x, y, z, w, state.speed]
}

pub struct LocalStep {
    /// Native arrival minus guide arrival, in guide coordinates.
    pub defect: Components,
    frame_and_speed: [Components; 5],
    forces: [Components; 3],
}

impl LocalStep {
    /// Propagate a homogeneous sensitivity column A·state + B·forces.
    /// Force components are Normal (g), Lateral (g), and Roll (rad/s).
    pub fn propagate(&self, state: Components, forces: [f64; 3]) -> Components {
        std::array::from_fn(|i| {
            let mut value = if i < 3 { state[i] } else { 0.0 };
            for (column, delta) in self.frame_and_speed.iter().zip(&state[3..]) {
                value += column[i] * delta;
            }
            for (column, delta) in self.forces.iter().zip(forces) {
                value += column[i] * delta;
            }
            value
        })
    }

    /// Propagate a guide correction, adding the affine defect once per tick.
    pub fn correct(&self, state: Components, forces: [f64; 3]) -> Components {
        let change = self.propagate(state, forces);
        std::array::from_fn(|i| change[i] + self.defect[i])
    }
}

/// Linearize one force step using forward probes on the native policy.
/// Supply finite guide states with unit rotations in a continuous quaternion
/// hemisphere sequence (no arbitrary sign flips). The base and probes normalize
/// the incoming quaternion, and use the same fixed energy policy and constants.
/// A refusal at the base or any probe is returned unchanged; no column is filled
/// in for a refused step. The result is local to the sampled policy branch.
pub fn linearize(
    guide: State,
    next: State,
    forces: [f64; 3],
    energy: Energy,
    rate: f64,
    constants: Constants,
    tick: usize,
) -> Result<LocalStep, Stop> {
    let step = |mut state: State, [normal, lateral, roll]: [f64; 3]| {
        let [x, y, z, w] = state.rotation;
        let norm = (x * x + y * y + z * z + w * w).sqrt();
        state.rotation = state.rotation.map(|v| v / norm);
        advance(
            &state,
            Shape::Forces {
                normal,
                lateral,
                roll,
            },
            energy,
            rate,
            constants,
            tick,
        )
        .map(|(_, arrival)| components(arrival))
    };
    let base = step(guide, forces)?;
    let next = components(next);
    let mut model = LocalStep {
        defect: std::array::from_fn(|i| base[i] - next[i]),
        frame_and_speed: [[0.0; 8]; 5],
        forces: [[0.0; 8]; 3],
    };
    const H: f64 = 1e-6;
    let slope = |probe: Components| std::array::from_fn(|i| (probe[i] - base[i]) / H);
    for (i, column) in model.frame_and_speed.iter_mut().enumerate() {
        let mut probe = guide;
        if i < 4 {
            probe.rotation[i] += H;
        } else {
            probe.speed += H;
        }
        *column = slope(step(probe, forces)?);
    }
    for (i, column) in model.forces.iter_mut().enumerate() {
        let mut probe = forces;
        probe[i] += H;
        *column = slope(step(guide, probe)?);
    }
    Ok(model)
}
