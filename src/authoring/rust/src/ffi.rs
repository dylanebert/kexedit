//! Native saved-ride ABI v1. No file I/O or presentation geometry.

use crate::{SavedRide, open_saved_ride};
use kexedit_trajectory_kernel::{policy::Lane, publication::Verdict, spatial::PackedPose};
use serde_json::{Value, json};
use std::{collections::BTreeMap, mem::size_of_val, panic::catch_unwind, ptr, slice};

struct Response {
    metadata: Vec<u8>,
    poses: Vec<PackedPose>,
}

fn publish(input: &[u8]) -> Result<Response, String> {
    let text = std::str::from_utf8(input).map_err(|_| "ride text: expected UTF-8")?;
    let saved = open_saved_ride(text).map_err(|error| String::from_utf16_lossy(&error))?;
    let solved = saved.solve()?;
    let trajectory = &solved.prefix.trajectory;
    let (reason, refusal) = match &trajectory.verdict {
        Verdict::Complete => ("complete", None),
        Verdict::Stalled(r) => ("stalled", Some(r)),
        Verdict::Unsatisfiable(r) => ("unsatisfiable", Some(r)),
    };
    let refusal = refusal.map(|r| {
        // String scalars also preserve nonfinite values and signed zero.
        let mut value = json!({"tick": r.tick, "need": format!("{:?}", r.need),
            "have": format!("{:?}", r.have)});
        match &r.lane {
            Lane::Forces(quantity) => {
                value["lane"] = json!("forces");
                value["quantity"] = json!(quantity.label());
            }
            Lane::Energy => value["lane"] = json!("energy"),
        }
        value
    });
    let (path, poses) = match &solved.execution {
        Some(execution) => {
            let path = execution.path()?;
            (
                json!({"spacing": path.header.spacing, "length": path.header.length}),
                path.poses.clone(),
            )
        }
        None => (Value::Null, Vec::new()),
    };
    let transitions = match &saved {
        SavedRide::Shaped(document) => {
            let end = trajectory.end_tick() as u64;
            let intervals = document.transitions.iter().map(|t| {
                let (start, stop) = (t.start as u64, t.end as u64);
                (start < end).then_some((start as usize, stop.min(end) as usize))
            });
            let mut boundaries: BTreeMap<_, _> = intervals
                .clone()
                .flatten()
                .flat_map(|(start, stop)| [(start, 0.0), (stop, 0.0)])
                .collect();
            if let Some(execution) = &solved.execution {
                // Use the same packed distances and cumulative absolute travel as
                // spatial sampling, including reversals and stationary steps.
                let mut steps = execution.execution().ticks().windows(2);
                let mut travel = 0.0;
                let mut previous = 0;
                for (&tick, at) in &mut boundaries {
                    for pair in steps.by_ref().take(tick - previous) {
                        travel += (f64::from(pair[1].distance) - f64::from(pair[0].distance)).abs();
                    }
                    *at = travel;
                    previous = tick;
                }
            }
            Some(
                document
                    .transitions
                    .iter()
                    .zip(intervals)
                    .map(|(t, interval)| {
                        let travel =
                            interval.map(|(start, stop)| [boundaries[&start], boundaries[&stop]]);
                        json!({"lane": t.lane.name(), "quantity": t.quantity,
                    "start": t.start as u64, "end": t.end as u64, "to": t.to, "travel": travel})
                    })
                    .collect::<Vec<_>>(),
            )
        }
        _ => None,
    };
    Ok(Response {
        metadata: json!({"endReason": reason, "endTick": trajectory.end_tick(),
            "refusal": refusal, "path": path, "transitions": transitions})
        .to_string()
        .into_bytes(),
        poses,
    })
}

/// Borrow `len` initialized input bytes for the call (null allowed for zero).
/// Returns one owned handle even on parse, solve or path failure.
#[unsafe(no_mangle)]
unsafe extern "C" fn kex_ride_v1_solve(input: *const u8, len: usize) -> *mut Response {
    let result = catch_unwind(|| {
        let input = if len == 0 {
            &[]
        } else {
            // SAFETY: the caller supplies readable input for the duration of the call.
            unsafe { slice::from_raw_parts(input, len) }
        };
        publish(input)
    });
    let response = match result {
        Ok(Ok(response)) => response,
        failure => {
            let error = match failure {
                Ok(Err(error)) => error,
                _ => "ride publication: unexpected native panic".into(),
            };
            Response {
                metadata: json!({"error": error}).to_string().into_bytes(),
                poses: Vec::new(),
            }
        }
    };
    Box::into_raw(Box::new(response))
}

/// Borrow stream 0 (UTF-8 JSON) or 1 (native-endian f32 poses, [px, py, pz, pad, qx, qy, qz, qw]).
/// The caller supplies a live handle and a writable `len` (in bytes).
/// Empty or unknown streams return null and zero. No borrow survives free.
#[unsafe(no_mangle)]
unsafe extern "C" fn kex_ride_v1_bytes(
    response: *const Response,
    stream: u32,
    len: *mut usize,
) -> *const u8 {
    // SAFETY: the caller keeps the handle live and provides writable length storage.
    let response = unsafe { &*response };
    let (data, size) = match stream {
        0 => (response.metadata.as_ptr(), response.metadata.len()),
        1 => (
            response.poses.as_ptr().cast(),
            size_of_val(response.poses.as_slice()),
        ),
        _ => (ptr::null(), 0),
    };
    unsafe { len.write(size) };
    if size == 0 { ptr::null() } else { data }
}

/// Release a handle exactly once, with no outstanding readers. Null is a no-op.
#[unsafe(no_mangle)]
unsafe extern "C" fn kex_ride_v1_free(response: *mut Response) {
    if !response.is_null() {
        // SAFETY: the caller returns ownership of the exact pointer from solve.
        drop(unsafe { Box::from_raw(response) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transition_targets_follow_canonical_order_at_authored_precision() {
        let text = include_str!("../../first-drop.kex");
        let mut ride: Value = serde_json::from_str(text).unwrap();
        ride["transitions"].as_array_mut().unwrap().reverse();
        let metadata = publish(ride.to_string().as_bytes()).unwrap().metadata;
        let mut metadata: Value = serde_json::from_slice(&metadata).unwrap();
        let transitions = metadata["transitions"].as_array_mut().unwrap();
        let travel: Vec<_> = transitions
            .iter_mut()
            .map(|t| t.as_object_mut().unwrap().remove("travel").unwrap())
            .collect();
        assert_eq!(travel[0][0], 0.0);
        assert_eq!(travel[0][1], travel[1][0]);
        assert_eq!(travel[1][1], metadata["path"]["length"]);
        assert_eq!(
            metadata["transitions"],
            json!([
                {"lane":"pitch", "quantity":"normalG", "start":0, "end":325, "to":-0.2497659112738484},
                {"lane":"pitch", "quantity":"normalG", "start":325, "end":650, "to":3.5477512392044126}
            ])
        );
    }

    #[test]
    fn transition_travel_stops_at_the_solved_boundary() {
        let mut ride: Value = serde_json::from_str(include_str!("../../first-drop.kex")).unwrap();
        ride["initial"]["speed"] = json!(6.0);
        ride["constants"]["g"] = json!(10.0);
        ride["constants"]["friction"] = json!(0.1);
        ride["initialLanes"]["pitch"]["value"] = json!(1);
        for transition in ride["transitions"].as_array_mut().unwrap() {
            transition["to"] = json!(1);
            transition["shape"]["params"] = json!([1, 1]);
        }
        let metadata = publish(ride.to_string().as_bytes()).unwrap().metadata;
        let metadata: Value = serde_json::from_slice(&metadata).unwrap();
        assert_ne!(metadata["endReason"], "complete");
        assert!(
            (1..325).contains(&metadata["endTick"].as_u64().unwrap()),
            "{metadata}"
        );
        assert!(metadata["path"]["length"].as_f64().unwrap() > 0.0);
        assert_eq!(
            metadata["transitions"][0]["travel"],
            json!([0.0, metadata["path"]["length"]])
        );
        assert!(metadata["transitions"][1]["travel"].is_null());
    }

    #[test]
    fn handles_have_independent_streams_and_own_their_diagnostics() {
        // SAFETY: inputs live through solve, length outputs are writable, and each
        // response is freed once after its last read.
        unsafe {
            let input =
                include_bytes!("../../../../oracle/rust-core/canonical/straight.kex").to_vec();
            let good = kex_ride_v1_solve(input.as_ptr(), input.len());
            drop(input);
            let mut len = 0;
            let poses = kex_ride_v1_bytes(good, 1, &mut len);
            assert!(!poses.is_null() && len >= 2 * size_of::<PackedPose>());
            let before = slice::from_raw_parts(poses, len).to_vec();
            for (input, expected) in [
                (&b"\xff"[..], "ride text: expected UTF-8"),
                (&b"{}"[..], "version"),
            ] {
                let bad = kex_ride_v1_solve(input.as_ptr(), input.len());
                assert!(kex_ride_v1_bytes(bad, 1, &mut len).is_null());
                assert_eq!(len, 0);
                let diagnostic = kex_ride_v1_bytes(bad, 0, &mut len);
                let metadata: Value =
                    serde_json::from_slice(slice::from_raw_parts(diagnostic, len)).unwrap();
                assert!(
                    metadata["error"].as_str().unwrap().contains(expected),
                    "{metadata}"
                );
                kex_ride_v1_free(bad);
            }
            let current = kex_ride_v1_bytes(good, 1, &mut len);
            assert_eq!(current, poses);
            assert_eq!(slice::from_raw_parts(current, len), before);
            kex_ride_v1_free(good);
        }
    }
}
