//! Standalone saved-ride viewer binding. The browser supplies the module bytes.

fn main() {}

#[cfg(target_arch = "wasm32")]
mod binding {
    use kexedit_authoring::open_saved_ride;
    use kexedit_trajectory_kernel::{
        observation::StationReader,
        path_execution::{PathExecution, PublishedPath},
        placement::{TickStations, place_asset},
        policy::Lane,
        prescriptions::{Lanes, Samples, Speed},
        publication::{Row, VERSION, Verdict},
    };
    use serde::Serialize;
    use serde_json::{Value, json};

    struct Published {
        header: Vec<u8>,
        lanes: Vec<u8>,
        execution: Option<PathExecution>,
        initial: Vec<Row>,
        verdict: Verdict,
        gravity: f64,
        rate: f64,
        stations: Option<TickStations>,
        car_pose: [f64; 7],
    }

    impl Published {
        fn ticks(&self) -> &[Row] {
            self.execution.as_ref().map_or_else(
                || self.initial.as_slice(),
                |execution| execution.execution().ticks(),
            )
        }
    }

    fn path_header(path: &PublishedPath) -> Value {
        let h = &path.header;
        json!({"generation": path.generation, "header": {
            "version": h.version, "count": h.count, "spacing": h.spacing,
            "length": h.length, "aux": [],
        }})
    }

    #[derive(Serialize)]
    #[serde(untagged)]
    enum Values<'a> {
        Hold {
            value: f64,
        },
        Series {
            values: &'a [f64],
            #[serde(skip_serializing_if = "Option::is_none")]
            transition: Option<bool>,
        },
        Free {},
    }

    #[derive(Serialize)]
    #[serde(untagged)]
    enum Limit<'a> {
        Scalar(f64),
        PerTick(&'a [f64]),
    }

    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct LaneRegion<'a> {
        start: usize,
        end: usize,
        quantity: &'static str,
        #[serde(flatten)]
        values: Values<'a>,
        #[serde(skip_serializing_if = "Option::is_none")]
        acceleration_limit: Option<Limit<'a>>,
    }

    fn lane_values(samples: Samples<'_>, transition: Option<bool>) -> Values<'_> {
        match samples {
            Samples::Scalar(value) => Values::Hold { value },
            Samples::PerTick(values) => Values::Series { values, transition },
        }
    }

    fn encode_lanes(lanes: Lanes<'_>, version: u8) -> Vec<u8> {
        // For legacy and shaped lanes, only interpolated regions have arrays.
        // v6 arrays are authored samples, even when all values are equal.
        let transition = (version != 6).then_some(true);
        let [pitch, yaw, roll] = [lanes.pitch, lanes.yaw, lanes.roll].map(|regions| {
            regions
                .iter()
                .map(|r| LaneRegion {
                    start: r.start,
                    end: r.end,
                    quantity: r.prescription.0.label(),
                    values: lane_values(r.prescription.1, transition),
                    acceleration_limit: None,
                })
                .collect::<Vec<_>>()
        });
        let speed = lanes
            .speed
            .iter()
            .map(|r| {
                let (quantity, values, acceleration_limit) = match r.prescription {
                    Speed::Free => ("free", Values::Free {}, None),
                    Speed::Driven { target, accel } => (
                        "speedMps",
                        lane_values(target, transition),
                        Some(match accel {
                            Samples::Scalar(value) => Limit::Scalar(value),
                            Samples::PerTick(values) => Limit::PerTick(values),
                        }),
                    ),
                };
                LaneRegion {
                    start: r.start,
                    end: r.end,
                    quantity,
                    values,
                    acceleration_limit,
                }
            })
            .collect::<Vec<_>>();
        #[derive(Serialize)]
        struct AuthoredLanes<'a> {
            pitch: Vec<LaneRegion<'a>>,
            yaw: Vec<LaneRegion<'a>>,
            roll: Vec<LaneRegion<'a>>,
            speed: Vec<LaneRegion<'a>>,
        }
        serde_json::to_vec(&AuthoredLanes {
            pitch,
            yaw,
            roll,
            speed,
        })
        .unwrap()
    }

    fn publish(input: &[u8]) -> Result<Published, Vec<u16>> {
        let diagnostic = |message: &str| message.encode_utf16().collect::<Vec<_>>();
        let (text, warning) = kexedit_authoring::ride_text(input).map_err(diagnostic)?;
        let saved = open_saved_ride(&text)?;
        let version = saved.version() as u8;
        let (solved, lanes) = saved
            .solve_with_lanes(|lanes| encode_lanes(lanes, version))
            .map_err(|error| diagnostic(&error))?;
        let t = &solved.prefix.trajectory;
        let (reason, refusal) = match &t.verdict {
            Verdict::Complete => ("complete", None),
            Verdict::Stalled(r) => ("stalled", Some(r)),
            Verdict::Unsatisfiable(r) => ("unsatisfiable", Some(r)),
        };
        let refusal = refusal.map(|r| {
            let mut value = json!({"reason": reason, "tick": r.tick,
                // JSON numbers cannot carry nonfinite refusal values. Rust's
                // round-tripping spelling also preserves the sign of zero.
                "need": format!("{:?}", r.need), "have": format!("{:?}", r.have),
            });
            match &r.lane {
                Lane::Forces(quantity) => {
                    value["lane"] = json!("forces");
                    value["quantity"] = json!(quantity.label());
                }
                Lane::Energy => value["lane"] = json!("energy"),
            }
            value
        });
        let path = solved
            .execution
            .as_ref()
            .map(|execution| {
                execution
                    .path()
                    .map(path_header)
                    .map_err(|error| diagnostic(&error))
            })
            .transpose()?;
        let c = &t.constants;
        let mut constants = json!({"g": c.g, "heartToCom": c.heart_to_com,
            "mass": c.mass, "friction": c.friction, "drag": c.drag});
        if let Some(rail) = c.heart_to_rail {
            constants["heartToRail"] = json!(rail);
        }
        let header = json!({"converted": matches!(text, std::borrow::Cow::Owned(_)),
            "warning": warning, "version": version, "length": solved.prefix.length,
            "trajectory": {"version": VERSION, "count": t.rows.len(), "rate": t.rate,
                "endTick": t.end_tick(), "endReason": reason, "constants": constants},
            "path": path, "refusal": refusal,
        });
        let stations = solved.execution.as_ref().map(|execution| {
            let ticks = execution.execution().ticks();
            TickStations::from_distances(ticks.len(), |i| ticks[i].distance)
        });
        Ok(Published {
            header: serde_json::to_vec(&header).unwrap(),
            lanes,
            // Only an immediate refusal has no execution ticks to publish.
            initial: if solved.execution.is_none() {
                solved.prefix.trajectory.rows
            } else {
                Vec::new()
            },
            execution: solved.execution,
            verdict: solved.prefix.trajectory.verdict,
            gravity: solved.prefix.trajectory.constants.g,
            rate: solved.prefix.trajectory.rate,
            stations,
            car_pose: [0.0; 7],
        })
    }

    type Response = Result<Published, Vec<u16>>;

    // Trusted JS owns each allocation until its matching free. No export
    // retains the input; result spans borrow their response until result_free.
    #[unsafe(no_mangle)]
    extern "C" fn view_input_alloc(len: usize) -> *mut u8 {
        let layout = std::alloc::Layout::array::<u8>(len.max(1)).unwrap();
        // SAFETY: the layout is nonzero. The caller initializes len bytes.
        let ptr = unsafe { std::alloc::alloc(layout) };
        if ptr.is_null() {
            std::alloc::handle_alloc_error(layout);
        }
        ptr
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn view_input_free(ptr: *mut u8, len: usize) {
        // SAFETY: the caller returns the original pointer and length once.
        unsafe { std::alloc::dealloc(ptr, std::alloc::Layout::array::<u8>(len.max(1)).unwrap()) };
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn view_solve(ptr: *const u8, len: usize) -> *mut Response {
        // SAFETY: the caller supplies its live input allocation.
        let input = unsafe { std::slice::from_raw_parts(ptr, len) };
        Box::into_raw(Box::new(publish(input)))
    }

    fn span<T>(data: &[T]) -> u64 {
        (std::mem::size_of_val(data) as u64) << 32 | data.as_ptr() as u64
    }

    /// Low word: byte address. High word: byte length. Zero means absent.
    /// Streams: UTF-8 header, packed ticks, packed poses, UTF-16 diagnostic, UTF-8 lanes.
    #[unsafe(no_mangle)]
    unsafe extern "C" fn view_result_span(response: *const Response, stream: u32) -> u64 {
        // SAFETY: the caller supplies a live response handle.
        match (unsafe { &*response }, stream) {
            (Ok(result), 0) => span(&result.header),
            (Ok(result), 1) => span(result.ticks()),
            (Ok(result), 2) => result.execution.as_ref().map_or(0, |execution| {
                // Validated before the handle was published; no mutation API.
                span(&execution.raw_path().unwrap().poses)
            }),
            (Err(error), 3) => span(error),
            (Ok(result), 4) => span(&result.lanes),
            _ => 0,
        }
    }

    /// Borrow seven f64s (xyz/xyzw) until the next placement on this response.
    /// A missing path or unsolved tick returns a null pointer.
    #[unsafe(no_mangle)]
    unsafe extern "C" fn view_car_pose(
        response: *mut Response,
        tick: usize,
        noseward: f64,
        wheelbase: f64,
        x: f64,
        y: f64,
        z: f64,
    ) -> *const f64 {
        // SAFETY: the caller supplies a live response; queries are synchronous.
        let result = unsafe { &mut *response }.as_mut().unwrap();
        let Some(stations) = result.stations.as_ref().filter(|s| tick < s.stations.len()) else {
            return std::ptr::null();
        };
        // Already validated at publication; do not scan the packed frames again.
        let path = result.execution.as_ref().unwrap().raw_path().unwrap();
        let (p, q) = place_asset(
            &path.poses,
            path.header.spacing,
            path.header.length,
            stations.station(tick, noseward),
            wheelbase,
            [x, y, z],
            stations.directions,
        );
        result.car_pose = [p[0], p[1], p[2], q[0], q[1], q[2], q[3]];
        result.car_pose.as_ptr()
    }

    /// Write five f64s per retained tick into the caller's buffer. A NaN speed
    /// denotes no sample; a published speed is finite. Return a UTF-8 diagnostic
    /// span on query error, or zero on success.
    #[unsafe(no_mangle)]
    unsafe extern "C" fn view_observations(
        response: *const Response,
        offset: f64,
        output: *mut [f64; 5],
    ) -> u64 {
        // SAFETY: the caller supplies a successful live response and space for
        // one output row per retained tick. The byte allocation need not be aligned.
        let result = unsafe { &*response }.as_ref().unwrap();
        let rows = result.ticks();
        let reader =
            match StationReader::new(rows, &result.verdict, result.gravity, result.rate, offset) {
                Ok(reader) => reader,
                Err(error) => return span(error.message().as_bytes()),
            };
        for tick in 0..rows.len() {
            let row = reader
                .read(tick as f64)
                .map_or([0.0, 0.0, 0.0, 0.0, f64::NAN], |o| {
                    [
                        o.lateral,
                        o.normal,
                        o.longitudinal,
                        o.roll_rad_per_second,
                        o.speed_mps,
                    ]
                });
            unsafe { output.add(tick).write_unaligned(row) };
        }
        0
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn view_result_free(response: *mut Response) {
        // SAFETY: the caller returns the handle once.
        drop(unsafe { Box::from_raw(response) });
    }
}
