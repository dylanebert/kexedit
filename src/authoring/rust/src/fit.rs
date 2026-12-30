//! Bounded derivative-free search, independent of motion and residual units.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    Resolution,
    PollLimit,
}

pub struct Search<T, E> {
    pub best: Option<(Vec<f64>, f64, T)>,
    pub stop: Stop,
    pub evaluations: usize,
    pub rejected: usize,
    pub first_rejection: Option<(Vec<f64>, E)>,
}

/// Start at `initial` and poll both directions along each continuous axis.
/// Move on strict cost improvement; otherwise halve the step (initially a
/// quarter of each range). `resolution` is a fraction of each range, not a
/// residual tolerance. Equal bounds fix a coordinate. Equal costs keep the
/// earlier sample. Budget: at most `1 + 2*bounds.len()*max_polls` evaluations.
/// Local search only: narrow feasible islands and coupled directions can be
/// missed. Enumerate discrete alternatives outside this function.
pub fn search<T, E>(
    bounds: &[(f64, f64)],
    initial: &[f64],
    resolution: f64,
    max_polls: usize,
    mut evaluate: impl FnMut(&[f64]) -> Result<(f64, T), E>,
) -> Result<Search<T, E>, &'static str> {
    if initial.len() != bounds.len()
        || !(0.0 < resolution && resolution <= 0.25)
        || max_polls == 0
        || bounds
            .iter()
            .zip(initial)
            .any(|(&(lo, hi), x)| !(lo..=hi).contains(x) || !(hi - lo).is_finite())
    {
        return Err("invalid search bounds, seed, resolution or poll limit");
    }
    let mut result = Search {
        best: None,
        stop: Stop::Resolution,
        evaluations: 0,
        rejected: 0,
        first_rejection: None,
    };
    let mut sample = |values: &[f64]| {
        result.evaluations += 1;
        match evaluate(values) {
            Ok((cost, value)) if cost.is_finite() => {
                if result.best.as_ref().is_none_or(|(_, best, _)| cost < *best) {
                    result.best = Some((values.to_vec(), cost, value));
                }
                Ok(cost)
            }
            Ok(_) => Err("non-finite objective cost"),
            Err(error) => {
                result.rejected += 1;
                if result.first_rejection.is_none() {
                    result.first_rejection = Some((values.to_vec(), error));
                }
                Ok(f64::INFINITY)
            }
        }
    };
    let mut center = initial.to_vec();
    let mut next = center.clone();
    let mut trial = center.clone();
    let mut cost = sample(&center)?;
    let mut step: f64 = 0.25;
    for _ in 0..max_polls {
        next.copy_from_slice(&center);
        trial.copy_from_slice(&center);
        for (i, &(lo, hi)) in bounds.iter().enumerate() {
            for direction in [-step, step] {
                trial[i] = (center[i] + direction * (hi - lo)).clamp(lo, hi);
                if trial[i] != center[i] {
                    let score = sample(&trial)?;
                    if score < cost {
                        next.copy_from_slice(&trial);
                        cost = score;
                    }
                }
            }
            trial[i] = center[i];
        }
        if next == center {
            if step <= resolution {
                return Ok(result);
            }
            step = (step * 0.5).max(resolution);
        } else {
            std::mem::swap(&mut center, &mut next);
        }
    }
    result.stop = Stop::PollLimit;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seed_fixed_coordinate_and_exact_endpoint() {
        let bounds = [(-1.0, 0.1), (2.0, 2.0)];
        let seed = [-0.75, 2.0];
        let mut samples = 0;
        let result = search(&bounds, &seed, 1e-5, 32, |x| {
            if samples == 0 {
                assert_eq!(x, seed);
            }
            samples += 1;
            assert_eq!(x[1], 2.0);
            assert!((bounds[0].0..=bounds[0].1).contains(&x[0]));
            Ok::<_, ()>((-x[0], ()))
        })
        .unwrap();
        assert_eq!(result.stop, Stop::Resolution);
        assert_eq!(result.best.unwrap().0, [0.1, 2.0]);
        assert_eq!(result.evaluations, samples);
        assert!(search(&bounds, &[0.2, 2.0], 1e-5, 32, |_| Ok::<_, ()>((0.0, ()))).is_err());
    }
}
