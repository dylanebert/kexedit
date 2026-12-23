//! Translate private guide-fit inputs and save native v6 rides.

#![cfg(feature = "motion")]

use kexedit_authoring::{
    geometry_to_force::{
        Pose, RailPair, RateCosts,
        guide::{self, Controls, Key, Parameter, Problem, SpeedTarget, Variable, Weights},
    },
    open_saved_ride,
};
use kexedit_trajectory_kernel::{
    State, march,
    policy::{Constants, Energy},
    publication::Verdict,
};
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{self, Write},
    path::Path,
};

const LAUNCH_SPEED_LIMIT_MPS: f64 = 1e-6;
const DOWNSTREAM_COMPONENT_LIMIT: f64 = 1e-5;
const CLOSURE_LIMIT_M: f64 = 1e-3;

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap()
}
fn index(v: &Value) -> usize {
    v.as_u64().unwrap() as usize
}

fn arrivals(text: &str, ticks: usize) -> Vec<State> {
    let result = open_saved_ride(text).unwrap().solve().unwrap();
    assert!(matches!(
        result.prefix.trajectory.verdict,
        Verdict::Complete
    ));
    assert_eq!(result.prefix.trajectory.inputs.len(), ticks);
    march(
        result.execution.unwrap().execution().initial().unwrap(),
        &result.prefix.trajectory.inputs,
        0.01,
    )
    .collect()
}

fn row(s: State) -> [f64; 8] {
    let [a, b, c] = s.position;
    let [x, y, z, w] = s.rotation;
    [a, b, c, x, y, z, w, s.speed]
}

fn main() {
    let args: Vec<_> = env::args().skip(1).collect();
    let text = fs::read_to_string(&args[1]).unwrap();
    let mut doc: Value = serde_json::from_str(&text).unwrap();
    let length = index(&doc["length"]);
    let path = arrivals(&text, length);
    if args[0] == "trace" {
        let mut out = io::BufWriter::new(io::stdout().lock());
        for s in path {
            for v in row(s) {
                out.write_all(&v.to_le_bytes()).unwrap();
            }
        }
        return;
    }
    let data: Value = serde_json::from_str(&fs::read_to_string(&args[2]).unwrap()).unwrap();
    let n = data["fit_end"].as_u64().map_or(length, |n| n as usize);
    let launch = data["launch_tick"].as_u64().map(|i| i as usize);
    let reference = &path;
    let path = &reference[..=n];
    let lanes = ["pitch", "yaw", "roll"];
    let controls: Controls = lanes.map(|lane| {
        data["keys"][lane]
            .as_array()
            .unwrap()
            .iter()
            .map(|k| Key {
                tick: num(&k[0]),
                value: num(&k[1]),
                skew: num(&k[2]),
            })
            .collect()
    });
    let vars: Vec<_> = data["variables"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| Variable {
            lane: index(&v[0]),
            first: index(&v[1]),
            last: index(&v[2]),
            parameter: if index(&v[3]) == 0 {
                Parameter::Time
            } else {
                Parameter::Value
            },
            scale: num(&v[4]),
        })
        .collect();
    let rails: Vec<_> = data["fit_pairs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| RailPair {
            tick_hint: num(&r[0]),
            left: std::array::from_fn(|k| num(&r[1][k])),
            right: std::array::from_fn(|k| num(&r[2][k])),
        })
        .collect();
    let c = &doc["constants"];
    let constants = Constants {
        g: num(&c["g"]),
        heart_to_com: num(&c["heartToCom"]),
        heart_to_rail: c["heartToRail"].as_f64(),
        friction: num(&c["friction"]),
        drag: num(&c["drag"]),
        mass: num(&c["mass"]),
    };
    let energy: Vec<_> = doc["lanes"]["speed"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|r| {
            let start = index(&r["start"]);
            (0..index(&r["end"]) - start).map(move |i| match r["quantity"].as_str().unwrap() {
                "free" => Energy::Free,
                "speedMps" => Energy::Driven {
                    target: num(&r["values"][i]),
                    accel: r["accelerationLimit"]
                        .as_f64()
                        .unwrap_or_else(|| num(&r["accelerationLimit"][i])),
                },
                q => panic!("unexpected speed quantity {q}"),
            })
        })
        .take(n)
        .collect();
    let problem = Problem {
        guide: path,
        energy: &energy,
        constants,
        rails: &rails,
        rail_offset: -1.4,
        radius_ticks: 70,
        launch_speed: launch.map(|i| {
            (
                i,
                SpeedTarget {
                    mps: path[i].speed,
                    limit_mps: LAUNCH_SPEED_LIMIT_MPS,
                },
            )
        }),
        exit_speed: SpeedTarget {
            mps: path[n].speed,
            limit_mps: if launch.is_some() {
                DOWNSTREAM_COMPONENT_LIMIT
            } else {
                LAUNCH_SPEED_LIMIT_MPS
            },
        },
        exit_pose: launch.map(|_| {
            (
                Pose {
                    position: path[n].position,
                    rotation: path[n].rotation,
                },
                DOWNSTREAM_COMPONENT_LIMIT,
            )
        }),
        weights: Weights {
            midpoint: 1.0 / 0.05,
            axis: 1.0 / 0.052,
            guide_position: 1.0 / 0.65,
            guide_orientation: 1.0 / 0.08,
            guide_speed: 1.0 / 0.6,
        },
        guide_stride_ticks: 25,
        rate_costs: Some(RateCosts {
            scales: [10.0, 3.0, 5.9],
            excess_weight: 4.0,
            change_weight: 20.0,
        }),
    };
    if args[0] == "first" {
        let c = guide::correction(&problem, path, &controls, &vars, 10.).unwrap();
        println!(
            "{}",
            json!({"variables":c.variables,"arrivals":c.arrivals,"max_defect":c.max_defect})
        );
        return;
    }
    assert_eq!(args[0], "fit");
    let start = std::time::Instant::now();
    let fit = guide::fit(&problem, &controls, &vars).unwrap();
    eprintln!(
        "Rust fit seconds {:.3}; iterations (defect, fraction) {:?}",
        start.elapsed().as_secs_f64(),
        fit.corrections
    );
    let out = Path::new(&args[3]);
    let samples = guide::force_samples(&fit.controls, n).unwrap();
    let keys = json!(fit.controls.each_ref().map(|keys| {
        keys.iter()
            .map(|k| [k.tick, k.value, k.skew])
            .collect::<Vec<_>>()
    }));
    fs::write(out.join("controls.json"), keys.to_string()).unwrap();
    for (j, lane) in lanes.into_iter().enumerate() {
        let original = doc["lanes"][lane].as_array().unwrap();
        let quantity = &original[0]["quantity"];
        assert!(
            !original
                .iter()
                .any(|r| index(&r["start"]) < n && index(&r["end"]) > n)
        );
        let mut regions: Vec<_> = fit.controls[j].windows(2).take_while(|w| w[0].tick < n as f64).map(|w| {
            let a = w[0].tick as usize;
            let b = (w[1].tick as usize).min(n);
            json!({"start":a,"end":b,"quantity":quantity,"values":samples[a..b].iter().map(|s|s[j]).collect::<Vec<_>>()})
        }).collect();
        regions.extend(original.iter().filter(|r| index(&r["start"]) >= n).cloned());
        doc["lanes"][lane] = json!(regions);
    }
    let saved = out.join("fitted.kex");
    fs::write(&saved, doc.to_string()).unwrap();
    let reopened = arrivals(&fs::read_to_string(saved).unwrap(), length);
    assert_eq!(fit.arrivals.len(), n + 1);
    assert!(
        reopened
            .iter()
            .zip(fit.arrivals)
            .all(|(a, b)| row(*a) == row(b))
    );
    if launch.is_some() {
        for (tick, (actual, target)) in reopened.iter().zip(reference).enumerate().skip(n) {
            for (component, (actual, target)) in
                row(*actual).into_iter().zip(row(*target)).enumerate()
            {
                assert!(
                    (actual - target).abs() <= DOWNSTREAM_COMPONENT_LIMIT,
                    "downstream tick {tick} component {component}: {actual} vs {target}"
                );
            }
        }
        let closure = reopened[length]
            .position
            .into_iter()
            .zip(reopened[0].position)
            .map(|(a, b)| (a - b).powi(2))
            .sum::<f64>()
            .sqrt();
        assert!(closure < CLOSURE_LIMIT_M, "closure {closure} m");
    }
}
