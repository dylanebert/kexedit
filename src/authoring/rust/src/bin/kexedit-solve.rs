//! Headless saved-ride solve: one JSON document in, one solved prefix out.
use kexedit_authoring::open_saved_ride;
use kexedit_trajectory_kernel::placement::{TickStations, place_asset};
use kexedit_trajectory_kernel::publication::Verdict;
use std::io::{self, BufWriter, Read, Write};

fn run(preview: bool) -> Result<(), Box<dyn std::error::Error>> {
    let mut bytes = Vec::new();
    io::stdin().read_to_end(&mut bytes)?;
    let (text, warning) = kexedit_authoring::ride_text(&bytes)?;
    let ride = open_saved_ride(&text).map_err(|message| String::from_utf16_lossy(&message))?;
    if let Some(message) = warning {
        eprintln!("{message}");
    }
    if std::env::args().nth(1).as_deref() == Some("--import") {
        io::stdout().write_all(text.as_bytes())?;
        return Ok(());
    }
    let result = ride.solve()?;
    let trajectory = &result.prefix.trajectory;
    let (end, refusal) = match &trajectory.verdict {
        Verdict::Complete => ("complete", None),
        Verdict::Stalled(r) => ("stalled", Some(r)),
        Verdict::Unsatisfiable(r) => ("unsatisfiable", Some(r)),
    };
    let execution = result.execution.as_ref();
    let path = execution
        .map(|execution| execution.raw_path())
        .transpose()?;
    let mut out = BufWriter::new(io::stdout().lock());
    write!(
        out,
        "{{\"end\":{end:?},\"tick\":{},\"reason\":",
        trajectory.end_tick()
    )?;
    serde_json::to_writer(
        &mut out,
        &refusal.map(|r| format!("{:?}: need {:?}, have {:?}", r.lane, r.need, r.have)),
    )?;
    write!(out, ",\"path\":")?;
    if let Some(path) = &path {
        write!(out, "{{\"spacing\":{},\"poses\":", path.header.spacing)?;
        serde_json::to_writer(&mut out, &path.poses)?;
        write!(out, "}}")?;
    } else {
        write!(out, "null")?;
    }
    if !preview {
        let ticks = execution.map_or(&[][..], |execution| execution.execution().ticks());
        let rows: Vec<_> = ticks
            .iter()
            .map(|t| (t.position, t.rotation, t.distance, t.speed))
            .collect();
        let cars: Vec<_> =
            path.filter(|path| path.header.length >= 1.8)
                .map_or_else(Vec::new, |path| {
                    let stations = TickStations::from_distances(ticks.len(), |i| ticks[i].distance);
                    (0..ticks.len())
                        .map(|tick| {
                            [3.675, 1.225, -1.225, -3.675].map(|offset| {
                                let (p, q) = place_asset(
                                    &path.poses,
                                    path.header.spacing,
                                    path.header.length,
                                    stations.station(tick, offset),
                                    1.8,
                                    [0., -0.5, 0.],
                                    stations.directions,
                                );
                                (p.map(|v| v as f32), q.map(|v| v as f32))
                            })
                        })
                        .collect()
                });
        write!(out, ",\"ticks\":")?;
        serde_json::to_writer(&mut out, &rows)?;
        write!(out, ",\"cars\":")?;
        serde_json::to_writer(&mut out, &cars)?;
    }
    write!(out, "}}")?;
    out.flush()?;
    Ok(())
}

fn main() -> std::process::ExitCode {
    let preview = std::env::args().nth(1).as_deref() == Some("--preview");
    match run(preview) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            std::process::ExitCode::FAILURE
        }
    }
}
