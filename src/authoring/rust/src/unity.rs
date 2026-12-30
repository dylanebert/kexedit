//! Unity GraphSerializer (v0.11.1). Read the little-endian records in place;
//! entity handles and editor state are not graph connections.
use crate::{
    AccelerationLimit, InitialState, RegionSamples, RideConstants, RideState, SampledDocument,
    SampledRegion,
};
use std::collections::HashMap;

type Result<T> = std::result::Result<T, &'static str>;
const INVALID: &str = "Invalid Unity ride";
const BRIDGE: &str = "Motion approximated. Closing bridge omitted.";
const PARTIAL: &str = "Only part of the Unity ride was imported.";

struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let (bytes, rest) = self.0.split_at_checked(n).ok_or(INVALID)?;
        self.0 = rest;
        Ok(bytes)
    }
    fn word(&mut self) -> Result<usize> {
        Ok(word(self.take(4)?, 0) as usize)
    }
    fn array(&mut self, size: usize) -> Result<&'a [u8]> {
        let n = self.word()?;
        self.take(n.checked_mul(size).ok_or(INVALID)?)
    }
}
fn word(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}
fn number(bytes: &[u8], offset: usize) -> f64 {
    f32::from_bits(word(bytes, offset)) as f64
}

struct Node<'a> {
    kind: u32,
    point: &'a [u8],
    overrides: u8,
    duration: Option<&'a [u8]>,
    ports: [&'a [u8]; 2],
    keys: [&'a [u8]; 6],
}
impl<'a> Node<'a> {
    fn read(r: &mut Reader<'a>, version: u8) -> Result<Self> {
        if version >= 6 {
            r.take(4)?;
        }
        let kind = word(r.take(36)?, 8);
        let point = r.take(120)?;
        let flags = r.word()?;
        if flags > 255 {
            return Err(INVALID);
        }
        if flags & 0x83 != 0 {
            r.take(1)?;
        }
        let overrides = if flags & 4 != 0 { r.take(1)?[0] } else { 0 };
        if flags & 8 != 0 {
            r.take(4)?;
        }
        if flags & 16 != 0 {
            r.take(20)?;
        }
        let duration = (flags & 32 != 0).then(|| r.take(8)).transpose()?;
        if flags & 64 != 0 {
            r.take(512)?;
        }
        let ports = [r.array(132)?, r.array(132)?];
        let mut keys = [&[][..]; 6];
        for lane in &mut keys {
            *lane = r.array(48)?;
        }
        for _ in 0..if version >= 4 { 4 } else { 3 } {
            r.array(48)?;
        }
        Ok(Self {
            kind,
            point,
            overrides,
            duration,
            ports,
            keys,
        })
    }
}

fn sample(keys: &[u8], time: f64, default: f64) -> f64 {
    if keys.is_empty() {
        return default;
    }
    let (keys, _) = keys.as_chunks::<48>();
    let i = keys.partition_point(|key| number(key, 4) < time);
    if i == 0 {
        return number(&keys[0], 8);
    }
    let a = &keys[i - 1];
    let y = number(a, 8);
    let Some(b) = keys.get(i) else { return y };
    let z = number(b, 8);
    let dt = number(b, 4) - number(a, 4);
    let x = (time - number(a, 4)) / dt;
    match (word(a, 16), word(b, 12)) {
        (_, _) if x >= 1.0 => z,
        (0, _) => y,
        (_, 0) => z,
        (1, 1) => y + (z - y) * x,
        _ => {
            let out = number(a, 40);
            let input = number(b, 36);
            let cubic = |t: f64, a, b, c, d| {
                let u = 1.0 - t;
                u * u * u * a + 3.0 * u * t * (u * b + t * c) + t * t * t * d
            };
            let (mut left, mut right) = (0., 1.);
            for _ in 0..24 {
                let t = (left + right) * 0.5;
                if cubic(t, 0., out, 1. - input, 1.) < x {
                    left = t;
                } else {
                    right = t;
                }
            }
            cubic(
                (left + right) * 0.5,
                y,
                y + dt * out * number(a, 32),
                z - dt * input * number(b, 28),
                z,
            )
        }
    }
}

// Unity bends at rail speed but resolves normal force at heart speed. The
// vertical components alone suffice to recover its coast energy; never build
// a second path. See BuildForceSectionSystem.UpdateForcePoint at v0.11.1.
const G: f64 = 9.80665;
struct Coast {
    vertical: [f64; 3], // right, up, back
    heart_speed: f64,
    heart: f64,
    friction: f64,
    resistance: f64,
}
impl Coast {
    fn step(&mut self, v: f64, normal: f64, lateral: f64, roll: f64) -> (f64, f64, f64) {
        let [x, u, z] = self.vertical;
        let pitch = G * (normal - u) / self.heart_speed;
        let yaw = G * (x - lateral) / v;
        let (sp, cp) = (pitch / 100.).sin_cos();
        let (sy, cy) = (yaw / 100.).sin_cos();
        let (sr, cr) = (-roll / 100.).sin_cos();
        let right = x * cy - z * sy;
        let back = x * sy + (z * cp - u * sp) * cy;
        let up = (x * sy + z * cy) * sp * cy + u * (cp * cy * cy + sy * sy);
        let rolled = up * cr - right * sr;
        self.vertical = [right * cr + up * sr, rolled, back];
        // Squared chord speeds before and after the heart offset and roll.
        let h = 100. * self.heart;
        let chord = v * v * (1. + cp * cy) * 0.5;
        self.heart_speed =
            (chord - v * h * sp * cy * (1. + cy) + 2. * h * h * (1. - cp) * cy * cy).sqrt();
        let rail =
            (chord - v * h * ((1. - cr) * sp * cy * cy - sr * sy) + 2. * h * h * (1. - cr)).sqrt();
        let rise = -v * (z + back) * 0.5 + h * ((up - u) - 0.9 * (rolled - u));
        let loss = G * (rise + self.friction * rail) + self.resistance * v * v * v;
        (u + pitch * v / G, (v * v - 0.02 * loss).sqrt(), rail / 100.)
    }
}

fn append(doc: &mut SampledDocument, node: &Node) -> Result<()> {
    let duration = node.duration.ok_or(INVALID)?;
    let distance = word(duration, 0) == 1;
    let length = number(duration, 4);
    let driven = node.overrides & 1 != 0;
    if !(length.is_finite() && length > 0.) || word(duration, 0) > 1 {
        return Err(INVALID);
    }
    let p = node.point;
    let mut speed = number(p, 52);
    let mut coast = Coast {
        vertical: [number(p, 28), -number(p, 40), -number(p, 16)],
        heart_speed: speed,
        heart: number(p, 104),
        friction: number(p, 108),
        resistance: number(p, 112),
    };
    let mut lanes = [vec![], vec![], vec![], vec![]];
    let mut d = 0.;
    let start = doc.length;
    let force = node.kind == 0;
    // Midpoints map each authored control to its nearest tick, in the
    // section's own units. A section is not an editing boundary within a lane.
    let mut midpoints = Vec::new();
    while if distance {
        d < length
    } else {
        midpoints.len() + 1 < (length as f32 * 100.) as usize
    } {
        if doc.length >= 1_000_000. {
            return Err("Unity ride exceeds one million ticks");
        }
        let tick = midpoints.len() as f64;
        let t = if distance {
            d + speed / 100.
        } else {
            (tick + 1.) / 100.
        };
        let previous = d;
        if driven {
            speed = sample(node.keys[5], t, number(node.point, 52));
        }
        if !speed.is_finite() || speed <= 0. {
            return Err(INVALID);
        }
        let rate = if distance { speed } else { 1. };
        let roll = -sample(node.keys[0], t, 0.) * rate;
        if force {
            let lateral = -sample(node.keys[2], t, 0.);
            let (normal, next, travel) =
                coast.step(speed, sample(node.keys[1], t, 1.), lateral, roll);
            lanes[0].push(normal);
            lanes[1].push(lateral);
            d += travel;
            if !driven {
                speed = next;
            }
        } else {
            lanes[0].push(sample(node.keys[3], t, 0.) * rate);
            lanes[1].push(sample(node.keys[4], t, 0.) * rate);
            d += speed / 100.;
        }
        lanes[2].push(roll);
        if driven || force {
            lanes[3].push(speed);
        }
        midpoints.push(if distance {
            (previous + d) * 0.5
        } else {
            (tick + 0.5) / 100.
        });
        doc.length += 1.;
    }
    if midpoints.is_empty() {
        return Err(INVALID);
    }
    let quantities = [
        if force {
            "normalG"
        } else {
            "pitchRadPerSecond"
        },
        if force { "lateralG" } else { "yawRadPerSecond" },
        "rollRadPerSecond",
    ];
    let source = if force { [1, 2, 0, 5] } else { [3, 4, 0, 5] };
    for (i, values) in lanes.into_iter().enumerate() {
        let lane = &mut doc.lanes[i];
        if values.is_empty() {
            lane.push(SampledRegion {
                start,
                end: doc.length,
                samples: RegionSamples::Free,
            });
            continue;
        }
        if values.iter().any(|x| !x.is_finite()) {
            return Err(INVALID);
        }
        let mut from = 0;
        let mut split = |to: usize| {
            if to <= from {
                return;
            }
            let values = values[from..to].to_vec();
            let samples = if i < 3 {
                RegionSamples::Values {
                    quantity: quantities[i],
                    values,
                }
            } else {
                RegionSamples::Driven {
                    values,
                    acceleration_limit: AccelerationLimit::Scalar(f64::MAX),
                }
            };
            lane.push(SampledRegion {
                start: start + from as f64,
                end: start + to as f64,
                samples,
            });
            from = to;
        };
        if i == 3 && !driven {
            // A baked coast has no speed keys. Separate acceleration from braking.
            for (j, v) in values.windows(3).enumerate() {
                if (v[1] - v[0]) * (v[2] - v[1]) < 0. {
                    split(j + 2);
                }
            }
        } else {
            for key in node.keys[source[i]].chunks_exact(48) {
                let at = number(key, 4);
                split(midpoints.partition_point(|&t| t < at));
            }
        }
        split(values.len());
    }
    Ok(())
}

// Columns of the initial frame: lateral, -normal, -direction. Choose the largest
// quaternion component so an upside-down or backward start is well conditioned.
fn rotation(p: &[u8]) -> Result<[f64; 4]> {
    let col = |i| [number(p, i), number(p, i + 4), number(p, i + 8)];
    let [a, b, c] = col(24);
    let [d, e, f] = col(36).map(|v| -v);
    let [g, h, i] = col(12).map(|v| -v);
    let mut q = if a + e + i > 0. {
        [f - h, g - c, b - d, 1. + a + e + i]
    } else if a > e && a > i {
        [1. + a - e - i, b + d, c + g, f - h]
    } else if e > i {
        [b + d, 1. - a + e - i, f + h, g - c]
    } else {
        [c + g, f + h, 1. - a - e + i, b - d]
    };
    let norm = q.iter().map(|v| v * v).sum::<f64>().sqrt();
    if !norm.is_finite() || norm < 1.99 {
        return Err(INVALID);
    }
    for v in &mut q {
        *v /= norm;
    }
    Ok(q)
}

pub(super) fn convert(bytes: &[u8]) -> Result<(SampledDocument, &'static str)> {
    let mut r = Reader(bytes);
    let version = r.word()? as u8;
    if version >= 3 {
        r.take(48)?;
    }
    let mut nodes = Vec::new();
    let mut inputs = HashMap::new();
    for index in 0..r.word()? {
        let node = Node::read(&mut r, version)?;
        for port in node.ports[0].chunks_exact(132) {
            if word(port, 4) == 0 && inputs.insert(word(port, 0), index).is_some() {
                return Err(INVALID);
            }
        }
        nodes.push(node);
    }
    let mut edges = HashMap::new();
    for edge in r.array(16)?.chunks_exact(16) {
        if let Some(&target) = inputs.get(&word(edge, 8)) {
            // A reverse or copy branch can precede the forward route on disk.
            let to = edges.entry(word(edge, 4)).or_insert(target);
            if nodes[*to].kind > 1 {
                *to = target;
            }
        }
    }
    if !r.0.is_empty() {
        return Err(INVALID);
    }
    let next = |node: &Node| {
        node.ports[1]
            .chunks_exact(132)
            .find(|p| word(p, 4) == 0)
            .and_then(|p| edges.get(&word(p, 0)).copied())
    };
    let mut index = nodes
        .iter()
        .filter(|n| n.kind == 4)
        .filter_map(next)
        .find(|&i| nodes[i].kind <= 1)
        .ok_or("No supported Unity route starts at an anchor")?;
    let p = nodes[index].point;
    if [0, 4, 8, 52, 104, 108, 112]
        .iter()
        .any(|&offset| !number(p, offset).is_finite())
    {
        return Err(INVALID);
    }
    let state = RideState {
        initial: InitialState {
            position: [number(p, 0), number(p, 4), number(p, 8)],
            rotation: rotation(p)?,
            speed: number(p, 52),
        },
        constants: RideConstants {
            g: G,
            heart_to_com: 0.,
            mass: 500.,
            friction: number(p, 108),
            drag: number(p, 112) * 500.,
            heart_to_rail: Some(-number(p, 104)),
        },
    };
    let mut doc = SampledDocument {
        state,
        length: 0.,
        lanes: Default::default(),
        extensions: None,
    };
    let mut seen = vec![false; nodes.len()];
    let mut warning = "Motion approximated from Unity samples.";
    loop {
        let node = &nodes[index];
        if seen[index] || node.kind > 1 {
            warning = if node.kind == 7 && next(node).is_none() {
                BRIDGE
            } else {
                PARTIAL
            };
            break;
        }
        seen[index] = true;
        append(&mut doc, node)?;
        let Some(to) = next(node) else { break };
        index = to;
    }
    if nodes.iter().zip(seen).any(|(n, s)| !s && n.kind <= 1) {
        warning = PARTIAL;
    }
    Ok((doc, warning))
}

#[cfg(all(test, feature = "motion"))]
#[test]
fn shuttle_follows_the_forward_branch_and_reaches_the_saved_coast_exit() {
    // v0.11.1:Assets/Tracks/shuttle.kex. The next node's saved anchor is an
    // independent measurement, not an output of the modern solver.
    let bytes = include_bytes!("../tests/shuttle.kex");
    let (text, warning) = crate::ride_text(bytes).unwrap();
    assert_eq!(warning, Some(PARTIAL));
    let crate::SavedRide::Sampled(doc) = crate::open_saved_ride(&text).unwrap() else {
        panic!()
    };
    // The first roll key after launch is at 0.9 s; Normal changes at 1.4994 s.
    for (lane, boundary) in [(2, 339.), (0, 399.)] {
        assert!(
            doc.lanes[lane]
                .iter()
                .any(|r| r.start == 249. && r.end == boundary),
            "lane {lane} lost its first control at {boundary}"
        );
    }
    let coast = doc.lanes[3]
        .iter()
        .find(|r| r.end == 908.)
        .expect("forward coast after the launch");
    let RegionSamples::Driven { values, .. } = &coast.samples else {
        panic!()
    };
    assert!((values.last().unwrap() - 26.13647).abs() < 0.01);
    assert!(crate::ride_text(&bytes[..bytes.len() - 1]).is_err());
}
