//! Evaluate any resolved saved ride without a scene.

use crate::{Energy, RideState};
use kexedit_trajectory_kernel::{State, motion, policy};

pub(crate) const SAVED_RIDE_RATE: f64 = 100.0;

impl From<&Energy> for policy::Energy {
    fn from(energy: &Energy) -> Self {
        match *energy {
            Energy::Free => Self::Free,
            Energy::Driven { target, accel } => Self::Driven { target, accel },
        }
    }
}

pub(crate) fn source<'a>(
    state: &RideState,
    length: f64,
    intents: &'a [policy::Intent],
) -> motion::Source<'a> {
    let c = &state.constants;
    motion::Source {
        length,
        intents,
        initial: State {
            position: state.initial.position,
            rotation: state.initial.rotation,
            speed: state.initial.speed,
            distance: 0.0,
        },
        rate: SAVED_RIDE_RATE,
        constants: policy::Constants {
            g: c.g,
            heart_to_com: c.heart_to_com,
            heart_to_rail: c.heart_to_rail,
            mass: c.mass,
            friction: c.friction,
            drag: c.drag,
        },
    }
}

pub(crate) fn evaluate_ride(
    state: &RideState,
    length: f64,
    intents: &[policy::Intent],
) -> Result<motion::Evaluation, String> {
    motion::evaluate(source(state, length, intents), None)
        .map_err(|error| error.diagnostic().to_owned())
}
