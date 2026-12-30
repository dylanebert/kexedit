//! Explicit correspondence against retained native heartline poses.
//! Readers expect a validated native publication.

use crate::candidate::{Pose, pose_at};
use kexedit_trajectory_kernel::publication::{Publication, Verdict};

/// Sample at elapsed seconds from replay start. Returns `None` for a nonfinite
/// or uncovered time. Only the retained prefix is readable, including its last
/// tick (but not an initial-only refusal).
///
/// Between rows, position and speed are linear, and rotation uses normalized
/// linear interpolation on the shortest quaternion hemisphere. This measures
/// the published path; it does not reintegrate the motion at sub-tick resolution.
pub fn at_time(replay: &Publication, seconds: f64) -> Option<Pose> {
    let time = |i: usize| i as f64 / replay.rate;
    let last = replay.rows.len().checked_sub(1)?;
    if !readable(replay) || !(0.0..=time(last)).contains(&seconds) {
        return None;
    }
    let tick = ((seconds * replay.rate) as usize).min(last);
    let hi = tick + usize::from(time(tick) < seconds);
    Some(sample(replay, hi, seconds, time))
}

/// A single-valued station map for a strictly increasing published distance
/// lane. Stations are meters of native heartline travel from the initial row
/// (not a fraction of total length or a nearest-point projection).
pub struct Stations<'a> {
    replay: &'a Publication,
    end: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StationError {
    NoRetainedPath,
    NonIncreasingDistance,
}

impl<'a> Stations<'a> {
    /// Reject repeated or decreasing distances rather than choosing a pose at
    /// an ambiguous station. Timed queries are still available for such paths.
    pub fn new(replay: &'a Publication) -> Result<Self, StationError> {
        Self::through_tick(replay, replay.end_tick())
    }

    /// Compare only stations in the retained interval from entry through `end`.
    /// A later stationary suffix does not make this interval ambiguous.
    pub fn through_tick(replay: &'a Publication, end: usize) -> Result<Self, StationError> {
        let rows = replay
            .rows
            .get(..=end)
            .ok_or(StationError::NoRetainedPath)?;
        if !readable(replay) {
            return Err(StationError::NoRetainedPath);
        }
        if rows.windows(2).any(|w| w[0].distance >= w[1].distance) {
            return Err(StationError::NonIncreasingDistance);
        }
        Ok(Self { replay, end })
    }

    pub fn length(&self) -> f64 {
        self.station(self.end)
    }

    /// Sample at a caller-supplied station, without clamping or extrapolating.
    /// Interpolates as in [`at_time`], but by distance between rows. For shape
    /// comparisons use only position and rotation; speed can change on retiming.
    pub fn at(&self, meters: f64) -> Option<Pose> {
        if !(0.0..=self.length()).contains(&meters) {
            return None;
        }
        let origin = f64::from(self.replay.rows[0].distance);
        let hi = self.replay.rows[..=self.end]
            .partition_point(|r| f64::from(r.distance) - origin < meters);
        Some(sample(self.replay, hi, meters, |i| self.station(i)))
    }

    fn station(&self, i: usize) -> f64 {
        f64::from(self.replay.rows[i].distance) - f64::from(self.replay.rows[0].distance)
    }
}

fn readable(replay: &Publication) -> bool {
    replay.rows.len() > 1 || (replay.rows.len() == 1 && matches!(replay.verdict, Verdict::Complete))
}

fn sample(replay: &Publication, hi: usize, x: f64, coordinate: impl Fn(usize) -> f64) -> Pose {
    let b = pose_at(replay, hi).unwrap();
    if hi == 0 || coordinate(hi) == x {
        return b;
    }
    let lo = hi - 1;
    let a = pose_at(replay, lo).unwrap();
    let u = (x - coordinate(lo)) / (coordinate(hi) - coordinate(lo));
    let lerp = |a, b| a * (1.0 - u) + b * u;
    let dot: f64 = a
        .rotation
        .into_iter()
        .zip(b.rotation)
        .map(|(a, b)| a * b)
        .sum();
    let sign = if dot < 0.0 { -1.0 } else { 1.0 };
    let rotation = std::array::from_fn(|i| lerp(a.rotation[i], b.rotation[i] * sign));
    let norm = rotation.into_iter().map(|x| x * x).sum::<f64>().sqrt();
    Pose {
        position: std::array::from_fn(|i| lerp(a.position[i], b.position[i])),
        rotation: rotation.map(|x| x / norm),
        speed: lerp(a.speed, b.speed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kexedit_trajectory_kernel::{State, policy::*, publication::publish};

    #[test]
    fn interpolate_accelerating_rows_with_antipodal_rotations() {
        let mut replay = publish(
            State {
                position: [0.0; 3],
                rotation: [0.0, 0.0, 0.0, 1.0],
                speed: 2.0,
                distance: 0.0,
            },
            &[
                Intent {
                    shape: Shape::Rates([0.0; 3]),
                    energy: Energy::Driven {
                        target: 4.0,
                        accel: 4.0,
                    },
                },
                Intent {
                    shape: Shape::Rates([0.0; 3]),
                    energy: Energy::Driven {
                        target: 0.0,
                        accel: 8.0,
                    },
                },
                Intent {
                    shape: Shape::Rates([0.0; 3]),
                    energy: Energy::Driven {
                        target: 0.0,
                        accel: 8.0,
                    },
                },
            ],
            2.0,
            Constants {
                g: 9.81,
                heart_to_com: 0.0,
                heart_to_rail: None,
                friction: 0.0,
                drag: 0.0,
                mass: 500.0,
            },
        )
        .unwrap();
        assert!(matches!(replay.verdict, Verdict::Complete));
        replay.rows[1].rotation = [0.0, 0.0, 0.0, -1.0];
        assert!(matches!(
            Stations::new(&replay),
            Err(StationError::NonIncreasingDistance)
        ));
        let stations = Stations::through_tick(&replay, 1).unwrap();
        assert_eq!(stations.length(), 1.5);
        assert!(stations.at(1.6).is_none());
        // The rows bracket 1.5 m, not entry speed × 0.5 s = 1 m.
        for pose in [at_time(&replay, 0.25), stations.at(0.75)] {
            let pose = pose.unwrap();
            assert_eq!(pose.position, [0.0, 0.0, -0.75]);
            assert_eq!(pose.speed, 3.0);
            assert_eq!(pose.rotation, [0.0, 0.0, 0.0, 1.0]);
        }
        for pose in [at_time(&replay, 0.5), stations.at(1.5)] {
            let pose = pose.unwrap();
            assert_eq!(pose.position, [0.0, 0.0, -1.5]);
            assert_eq!(pose.speed, 4.0);
            assert_eq!(pose.rotation, [0.0, 0.0, 0.0, -1.0]);
        }
    }
}
