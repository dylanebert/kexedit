//! Evaluate an authored alternative, without changing the reference or proposal.

use crate::{LaneDocument, solve_shaped_ride};
use kexedit_trajectory_kernel::{
    motion::{Evaluation, Prefix},
    publication::{Publication, Verdict},
};

pub enum Rejection<E> {
    Build(E),
    Solve(String),
    /// The native verdict and its original last good prefix.
    Refused(Box<Prefix>),
}

/// Build a validated v5 document (for example using `apply_lane_batch_detailed`)
/// and measure a complete native replay once. The same caller-owned parameters
/// are available to both callbacks, including values not written to the ride.
pub fn evaluate<P, T, E>(
    parameters: &P,
    build: impl FnOnce(&P) -> Result<LaneDocument, E>,
    measure: impl FnOnce(&P, &Evaluation) -> T,
) -> Result<(LaneDocument, T), Rejection<E>> {
    let document = build(parameters).map_err(Rejection::Build)?;
    let replay = solve_shaped_ride(&document).map_err(Rejection::Solve)?;
    if !matches!(replay.prefix.trajectory.verdict, Verdict::Complete) {
        return Err(Rejection::Refused(Box::new(replay.prefix)));
    }
    let measurements = measure(parameters, &replay);
    Ok((document, measurements))
}

#[derive(Clone, Copy, Debug)]
pub struct Pose {
    pub position: [f64; 3],
    pub rotation: [f64; 4],
    pub speed: f64,
}

/// Take a pose at a retained native tick, not a spatial sample or an unsolved tick.
pub fn pose_at(replay: &Publication, tick: usize) -> Option<Pose> {
    replay.rows.get(tick).map(|row| Pose {
        position: row.position.map(f64::from),
        rotation: row.rotation.map(f64::from),
        speed: f64::from(row.speed),
    })
}

#[derive(Clone, Copy, Debug)]
pub struct PoseError {
    pub meters: f64,
    pub radians: f64,
    pub meters_per_second: f64,
}

/// Compare the heartline position, shortest quaternion angle and speed.
/// Rotations must be finite, nonzero quaternions (packed native poses qualify).
pub fn pose_error(reference: Pose, actual: Pose) -> PoseError {
    fn norm(v: [f64; 4]) -> f64 {
        v.into_iter().fold(0.0, f64::hypot)
    }
    fn unit(v: [f64; 4]) -> [f64; 4] {
        let scale = v.into_iter().map(f64::abs).fold(0.0, f64::max);
        // Divide directly: the reciprocal can overflow for subnormal scales.
        let scaled = v.map(|x| x / scale);
        let length = norm(scaled);
        scaled.map(|x| x / length)
    }
    let a = unit(reference.rotation);
    let b = unit(actual.rotation);
    let difference = norm(std::array::from_fn(|i| a[i] - b[i]));
    let sum = norm(std::array::from_fn(|i| a[i] + b[i]));
    PoseError {
        meters: reference
            .position
            .into_iter()
            .zip(actual.position)
            .fold(0.0, |length, (a, b)| length.hypot(a - b)),
        radians: 4.0 * difference.min(sum).atan2(difference.max(sum)),
        meters_per_second: (reference.speed - actual.speed).abs(),
    }
}

impl PoseError {
    /// Check physical limits independently of the objective and search stop.
    pub fn within(self, limits: Self) -> bool {
        self.meters <= limits.meters
            && self.radians <= limits.radians
            && self.meters_per_second <= limits.meters_per_second
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extreme_quaternions_preserve_shortest_angle() {
        let pose = |rotation| Pose {
            position: [0.0; 3],
            rotation,
            speed: 1.0,
        };
        let limits = PoseError {
            meters: 0.03,
            radians: 0.004,
            meters_per_second: 0.015,
        };
        for scale in [f64::MAX, f64::from_bits(1)] {
            let a = pose([scale, scale, 0.0, 0.0]);
            let orthogonal = pose([0.0, 0.0, scale, scale]);
            let opposite = pose([-scale, -scale, 0.0, 0.0]);
            let error = pose_error(a, orthogonal);
            assert!(
                (error.radians - std::f64::consts::PI).abs() <= 4.0 * f64::EPSILON,
                "{scale:e}: {error:?}"
            );
            assert!(!error.within(limits));
            let error = pose_error(a, pose([1.0, 1.0, 0.0, 0.0]));
            assert_eq!(
                error.radians, 0.0,
                "{scale:e}: same rotation at a different scale"
            );
            assert_eq!(pose_error(a, opposite).radians, 0.0);
        }
    }
}
