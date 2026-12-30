//! Reconstruct a single free, time-keyed force coast between straight drives.
//! Keep the direct import intact until the complete proposal has replayed.
mod bridge;
mod fit;
mod guide;

use super::{MAX_TICKS, Node, RegionSamples, SampledDocument, SampledRegion, append, number, word};
use crate::{resolve_sampled_ride, ride::source};
use bridge::distance;
use fit::{Mode, Span, fit};
use guide::Guide;
use kexedit_trajectory_kernel::{
    State,
    policy::{Constants, Energy, Intent, Shape, advance},
};

// The second bridge input is its target anchor. A terminal bridge can also
// connect to a different pose; do not close it just because the route ends.
pub(super) fn closes(bridge: &Node, launch: &Node, nodes: &[Node], edges: &[u8]) -> bool {
    let Some(port) = bridge.ports[0].as_chunks::<132>().0.get(1) else {
        return false;
    };
    let Some(edge) = edges
        .as_chunks::<16>()
        .0
        .iter()
        .find(|&e| word(e, 8) == word(port, 0))
    else {
        return false;
    };
    bridge.overrides == 0
        && bridge.keys.iter().all(|k| k.is_empty())
        && nodes.iter().any(|node| {
            node.kind == 4
                && node.point[..48] == launch.point[..48]
                && node.ports[1]
                    .as_chunks::<132>()
                    .0
                    .iter()
                    .any(|out| word(out, 0) == word(edge, 4))
        })
}

fn straight(node: &Node) -> bool {
    node.kind == 1 && node.overrides == 1 && [0, 3, 4].iter().all(|&l| node.keys[l].is_empty())
}

// Retiming moves shared knots, not samples. Only flat-tangent keys with
// equal values define a hold. Fix both its endpoints during the fit.
fn controls(keys: &[u8], default: f64, guide: &Guide, trace: &[State]) -> Option<Vec<Span>> {
    let last = trace.len() - 1;
    let mut knots = vec![];
    for k in keys.as_chunks::<48>().0 {
        let time = number(k, 4);
        let old = (time * 100.).round() as usize;
        let d = *guide.distance.get(old)?;
        let t = trace.partition_point(|s| s.distance < d).min(last);
        let t = if t > 0 && d - trace[t - 1].distance < trace[t].distance - d {
            t - 1
        } else {
            t
        };
        let v = number(k, 8);
        if knots.is_empty() && t != 0 {
            knots.push((0, v));
        }
        if !time.is_finite()
            || time < 0.
            || !v.is_finite()
            || knots.last().is_some_and(|&(i, _)| t <= i)
            || number(k, 28) != 0.
            || number(k, 32) != 0.
        {
            return None;
        }
        knots.push((t, v));
    }
    if knots.is_empty() {
        knots.push((0, default));
    }
    let &(t, v) = knots.last()?;
    if t < last {
        knots.push((last, v));
    }
    let fixed = |i: usize| {
        let v = knots[i].1;
        (i == 0 || i + 1 == knots.len() || knots[i - 1].1 == v || knots[i + 1].1 == v).then_some(v)
    };
    Some(
        knots
            .windows(2)
            .enumerate()
            .map(|(i, p)| Span {
                start: p[0].0,
                end: p[1].0,
                from: fixed(i),
                to: fixed(i + 1),
                hold: p[0].1 == p[1].1,
            })
            .collect(),
    )
}

// Fit a single rolling-loss coefficient to the saved brake-entry speed.
// Search only between lossless rolling and the file's coefficient: legacy
// friction acts per meter, modern friction is also scaled by transverse load.
fn calibrate(guide: &Guide, start: State, c: &mut Constants, exit: f64) -> Option<Vec<State>> {
    if !exit.is_finite() || exit <= 0. || c.friction < 0. {
        return None;
    }
    let mut lo = 0.;
    let mut hi = c.friction;
    if let Some(trace) = guide.replay(start, *c)
        && trace.last()?.speed >= exit
    {
        return Some(trace);
    }
    let mut best = None;
    for _ in 0..16 {
        c.friction = (lo + hi) * 0.5;
        if let Some(trace) = guide.replay(start, *c)
            && trace.last()?.speed >= exit
        {
            lo = c.friction;
            best = Some(trace);
        } else {
            hi = c.friction;
        }
    }
    c.friction = lo;
    best
}

fn march(mut s: State, commands: &[Intent], c: Constants) -> Option<State> {
    for i in commands {
        s = advance(&s, i.shape, i.energy, 100., c, 0).ok()?.1;
    }
    Some(s)
}

fn free_section(
    out: &mut SampledDocument,
    lanes: &[Vec<Span>; 3],
    samples: &[[f64; 3]],
    quantities: [&'static str; 3],
) {
    let start = out.length;
    for (l, quantity) in quantities.into_iter().enumerate() {
        for span in &lanes[l] {
            out.lanes[l].push(SampledRegion {
                start: start + span.start as f64,
                end: start + span.end as f64,
                samples: RegionSamples::Values {
                    quantity,
                    values: samples[span.start..span.end].iter().map(|x| x[l]).collect(),
                },
            });
        }
    }
    out.length += samples.len() as f64;
    out.lanes[3].push(SampledRegion {
        start,
        end: out.length,
        samples: RegionSamples::Free,
    });
}

pub(super) fn convert(
    doc: &SampledDocument,
    launch: &Node,
    coast: &Node,
    brake: &Node,
) -> Option<SampledDocument> {
    if !straight(launch)
        || !straight(brake)
        || coast.kind != 0
        || coast.overrides != 0
        || word(coast.duration?, 0) != 0
        || [launch, coast, brake].iter().any(|n| {
            n.point[104..116] != launch.point[104..116] || n.keys[6..].iter().any(|k| !k.is_empty())
        })
    {
        return None;
    }
    let intents = resolve_sampled_ride(doc).ok()?;
    let src = source(&doc.state, doc.length, &intents);
    let mut c = src.constants;
    let free = doc.lanes[3]
        .iter()
        .find(|r| matches!(r.samples, RegionSamples::Free))?;
    let (drive, rest) = intents.split_at(free.start as usize);
    let (original, braking) = rest.split_at((free.end - free.start) as usize);
    let mut start = march(src.initial, drive, c)?;
    start.distance = 0.;
    let guide = Guide::read(coast, original)?;
    let reference = calibrate(&guide, start, &mut c, number(brake.point, 52))?;
    let lanes = [
        controls(coast.keys[1], 1., &guide, &reference)?,
        controls(coast.keys[2], 0., &guide, &reference)?,
        controls(coast.keys[0], 0., &guide, &reference)?,
    ];
    let w = fit(Mode::Coast, &reference, &lanes, c)?;
    let mut s = start;
    for (i, &[normal, lateral, roll]) in w.iter().enumerate() {
        s = advance(
            &s,
            Shape::Forces {
                normal,
                lateral,
                roll,
            },
            Energy::Free,
            100.,
            c,
            i,
        )
        .ok()?
        .1;
    }
    // An approximation that moves farther from the stored downstream anchor
    // cannot justify changing the author's timing and loss coefficient.
    let p = brake.point;
    let anchor = [-number(p, 0), number(p, 4), number(p, 8)];
    let miss = distance(s.position, anchor);
    if !miss.is_finite()
        || march(start, original, src.constants)
            .is_some_and(|old| distance(old.position, anchor) < miss)
    {
        return None;
    }
    let brake_end = march(s, braking, c)?;
    let remaining = MAX_TICKS.checked_sub(drive.len() + w.len() + braking.len())?;
    let closure = bridge::close(brake_end, src.initial, c, remaining)?;
    let mut out = SampledDocument {
        state: doc.state.clone(),
        lanes: Default::default(),
        length: 0.,
        extensions: None,
    };
    out.state.constants.friction = c.friction;
    append(&mut out, launch).ok()?;
    free_section(
        &mut out,
        &lanes,
        &w,
        ["normalG", "lateralG", "rollRadPerSecond"],
    );
    append(&mut out, brake).ok()?;
    free_section(
        &mut out,
        &bridge::lanes(closure.len()),
        &closure,
        ["pitchRadPerSecond", "yawRadPerSecond", "rollRadPerSecond"],
    );
    Some(out)
}
