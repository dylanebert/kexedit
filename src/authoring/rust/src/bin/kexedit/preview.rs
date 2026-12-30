use std::{
    fmt::Write as _,
    fs::{self, File},
    io::{self, Write as _},
    path::Path,
    process,
};

use kexedit_authoring::{
    FileRevision::Unmarked,
    Lane, LaneDocument, SavedRide, Shape, Transition,
    candidate::{PoseError, pose_at, pose_error},
    pullout::{PulloutError, merge_normal_rises},
    save_lane_document,
    structural::{EditError, smooth_join, split_transition, zero_lateral_hold},
};
use kexedit_trajectory_kernel::{motion::Prefix, publication::Verdict};

use super::{Failure, input_error, inspect, load, tick};

mod driven;

#[derive(Debug, PartialEq)]
pub(super) enum Source<'a> {
    File(&'a str),
    Target(&'a str),
}

#[derive(Debug, PartialEq)]
pub(super) struct Request<'a> {
    edit: Edit<'a>,
    ops_out: Option<&'a str>,
}

#[derive(Debug, PartialEq)]
enum Edit<'a> {
    Split(Lane, u64),
    Smooth(Lane, u64),
    ZeroLateral(u64, u64),
    MergeNormal(u32, u32, f64),
    Refit(super::refit::Request<'a>),
    Driven(driven::Request),
}

pub(super) fn parse<'a>(args: &[&'a str]) -> Option<(Source<'a>, Request<'a>)> {
    let path = |p: &str| !p.is_empty() && !p.starts_with("--");
    let (source, args) = match args {
        ["--target", socket, rest @ ..] if path(socket) => (Source::Target(socket), rest),
        [file, rest @ ..] if path(file) => (Source::File(file), rest),
        _ => return None,
    };
    let (args, ops_out) = match args {
        [rest @ .., "--ops-out", file] if path(file) => (rest, Some(*file)),
        _ => (args, None),
    };
    let tick = |s| tick("preview", Some(s)).ok().map(|t| t as u64);
    let edit = match args {
        [verb @ ("split" | "smooth"), lane, at] => {
            let lane = Lane::ALL.into_iter().find(|l| l.name() == *lane)?;
            let at = tick(at)?;
            if *verb == "split" {
                Edit::Split(lane, at)
            } else {
                Edit::Smooth(lane, at)
            }
        }
        ["zero-lateral", start, end] => Edit::ZeroLateral(tick(start)?, tick(end)?),
        ["merge-normal", start, end, peak] => Edit::MergeNormal(
            tick(start)?.try_into().ok()?,
            tick(end)?.try_into().ok()?,
            super::offset::parse(peak)?,
        ),
        ["refit", proposal, options @ ..] if path(proposal) => {
            Edit::Refit(super::refit::parse(proposal, options)?)
        }
        _ => Edit::Driven(driven::parse(args)?),
    };
    Some((source, Request { edit, ops_out }))
}

impl Source<'_> {
    fn snapshot(self) -> Result<SavedRide, Failure> {
        match self {
            Self::File(path) => load(Path::new(path)).map_err(input_error),
            #[cfg(unix)]
            Self::Target(socket) => {
                let document = super::live::client(socket, super::Live::Read(super::Read::Get))?;
                kexedit_authoring::open_saved_ride(&document)
                    .map_err(|err| input_error(String::from_utf16_lossy(&err)))
            }
            #[cfg(not(unix))]
            Self::Target(_) => Err(input_error("Live targets require Unix sockets.")),
        }
    }
}

#[derive(Debug, PartialEq)]
pub(super) struct Window {
    pub lane: Lane,
    pub start: usize,
    pub end: usize,
}

impl Window {
    fn commands<'a>(&'a self, doc: &'a LaneDocument) -> impl Iterator<Item = &'a Transition> {
        doc.transitions.iter().filter(|t| {
            t.lane == self.lane && (t.start as usize) < self.end && t.end as usize > self.start
        })
    }
}

impl Edit<'_> {
    fn propose(&self, doc: &LaneDocument) -> Result<(LaneDocument, Window), String> {
        let lane_commands = |lane| doc.transitions.iter().filter(move |t| t.lane == lane);
        let (proposal, lane, start, end) = match *self {
            Self::Split(lane, at) => {
                let proposal = split_transition(doc, lane, at).map_err(structural_error)?;
                let at = at as f64;
                let t = lane_commands(lane)
                    .find(|t| t.start < at && at < t.end)
                    .unwrap();
                (proposal, lane, t.start, t.end)
            }
            Self::Smooth(lane, at) => {
                let proposal = smooth_join(doc, lane, at).map_err(structural_error)?;
                let at = at as f64;
                let mut commands = lane_commands(lane).skip_while(|t| t.end != at);
                let left = commands.next().unwrap();
                let right = commands.next().unwrap();
                (proposal, lane, left.start, right.end)
            }
            Self::ZeroLateral(start, end) => (
                zero_lateral_hold(doc, start, end).map_err(structural_error)?,
                Lane::Yaw,
                start as f64,
                end as f64,
            ),
            Self::MergeNormal(start, peak_tick, peak) => {
                let proposal =
                    merge_normal_rises(doc, start, peak_tick, peak).map_err(|err| match err {
                        PulloutError::NotTwoNormalRises => {
                            "expected two consecutive rising Normal transitions".into()
                        }
                        PulloutError::InvalidPeak => {
                            "peak must exceed the incoming Normal value".into()
                        }
                        PulloutError::InvalidDocument(err) => {
                            String::from_utf16_lossy(err.diagnostic())
                        }
                    })?;
                let lane = Lane::Pitch;
                let start = f64::from(start);
                let mut commands = lane_commands(lane).skip_while(|t| t.start != start);
                let second = commands.nth(1).unwrap();
                // A changed peak also changes the hold and the next span's entry.
                let end = if peak.to_bits() != second.to.to_bits() {
                    commands.next().map_or(doc.length, |t| t.end)
                } else {
                    second.end.max(f64::from(peak_tick))
                };
                (proposal, lane, start, end)
            }
            Self::Refit(_) | Self::Driven(_) => unreachable!(),
        };
        Ok((
            proposal,
            Window {
                lane,
                start: start as usize,
                end: end as usize,
            },
        ))
    }
}

fn structural_error(err: EditError) -> String {
    match err {
        EditError::InvalidSelection => "invalid transition or window selection".into(),
        EditError::UnsupportedShape => "selected transition is not cubic".into(),
        EditError::NonFiniteControl => "proposal has nonfinite controls".into(),
        EditError::NotLateral => "yaw lane must author Lateral (lateralG)".into(),
        EditError::NonzeroBoundary => "both Lateral boundaries must be zero".into(),
        EditError::InvalidDocument(err) => String::from_utf16_lossy(err.diagnostic()),
    }
}

fn commands(out: &mut String, label: &str, window: &Window, doc: &LaneDocument) {
    report_commands(out, label, window.commands(doc));
}

pub(super) fn report_commands<'a>(
    out: &mut String,
    label: &str,
    commands: impl Iterator<Item = &'a Transition>,
) {
    writeln!(out, "{label} transitions:").unwrap();
    let mut commands = commands.peekable();
    if commands.peek().is_none() {
        out.push_str("  none (hold)\n");
    }
    for t in commands {
        write!(out, "  [{}, {}) to {:?} ", t.start, t.end, t.to).unwrap();
        match t.shape {
            Shape::Preset(id) => writeln!(out, "{id}"),
            Shape::Bezier(controls) => writeln!(out, "bezier {controls:?}"),
        }
        .unwrap();
    }
}

pub(super) fn replay(out: &mut String, label: &str, result: &Result<Prefix, String>) {
    replay_prefix(out, label, result.as_ref().map_err(String::as_str));
}

pub(super) fn replay_prefix(out: &mut String, label: &str, result: Result<&Prefix, &str>) {
    writeln!(out, "{label} replay:").unwrap();
    match result {
        Ok(prefix) => match inspect::prefix_verdict(prefix) {
            Ok(text) => out.push_str(&text),
            Err((_, error)) => {
                writeln!(
                    out,
                    "Ticks: {} of {}\nNative {error}",
                    prefix.trajectory.end_tick(),
                    prefix.length
                )
                .unwrap();
            }
        },
        Err(error) => writeln!(out, "Native evaluation error: {error}").unwrap(),
    }
}

pub(super) fn errors(
    out: &mut String,
    exit: usize,
    original: &Result<Prefix, String>,
    proposal: &Result<Prefix, String>,
) {
    let compare = |tick| {
        let a = pose_at(&original.as_ref().ok()?.trajectory, tick)?;
        let b = pose_at(&proposal.as_ref().ok()?.trajectory, tick)?;
        Some(pose_error(a, b))
    };
    let report = |out: &mut String, label: &str, error: PoseError| {
        writeln!(
            out,
            "{label}: {} m, {} rad, {} m/s",
            error.meters, error.radians, error.meters_per_second
        )
        .unwrap();
    };
    let last = original
        .as_ref()
        .ok()
        .zip(proposal.as_ref().ok())
        .map(|(a, b)| a.trajectory.end_tick().min(b.trajectory.end_tick()));
    if let (Some(at_exit), Some(last)) = (compare(exit), last) {
        report(out, &format!("Exit error at tick {exit}"), at_exit);
        let mut max = at_exit;
        for error in (exit + 1..=last).filter_map(compare) {
            max.meters = max.meters.max(error.meters);
            max.radians = max.radians.max(error.radians);
            max.meters_per_second = max.meters_per_second.max(error.meters_per_second);
        }
        report(
            out,
            &format!("Suffix max error at ticks {exit}..={last}"),
            max,
        );
    } else {
        writeln!(
            out,
            "Exit and suffix errors unavailable: tick {exit} not retained by both replays."
        )
        .unwrap();
    }
}

pub(super) fn run(source: Source<'_>, request: Request<'_>) -> Result<String, Failure> {
    let original = source.snapshot()?;
    let SavedRide::Shaped(doc) = &original else {
        return Err(input_error("preview requires a version 5 ride"));
    };
    if let Edit::Refit(refit) = request.edit {
        return super::refit::run(doc, refit, request.ops_out);
    }
    if let Edit::Driven(driven) = request.edit {
        return driven::run(&original, doc, driven, request.ops_out);
    }
    let (next, window) = request
        .edit
        .propose(doc)
        .map_err(|error| input_error(format!("preview refused: {error}")))?;
    let exit = window.end;
    report(
        &original,
        doc,
        next,
        window,
        exit,
        String::new(),
        request.ops_out,
    )
}

fn report(
    original: &SavedRide,
    doc: &LaneDocument,
    next: LaneDocument,
    window: Window,
    exit: usize,
    mut out: String,
    ops_out: Option<&str>,
) -> Result<String, Failure> {
    let quantity = doc.initial_lanes[window.lane as usize]
        .as_ref()
        .unwrap()
        .quantity;
    writeln!(
        out,
        "Affected lane: {} ({quantity})\nAffected steps: [{}, {})",
        window.lane.name(),
        window.start,
        window.end
    )
    .unwrap();
    commands(&mut out, "Original", &window, doc);
    commands(&mut out, "Proposal", &window, &next);
    let proposal = SavedRide::Shaped(next);
    let before = original.solve_prefix();
    let after = proposal.solve_prefix();
    replay(&mut out, "Original", &before);
    replay(&mut out, "Proposal", &after);
    errors(&mut out, exit, &before, &after);
    if !matches!(&after, Ok(prefix) if matches!(prefix.trajectory.verdict, Verdict::Complete)) {
        out.push_str("Proposal refused; no operations exported.\n");
    } else if let Some(path) = ops_out {
        let SavedRide::Shaped(next) = &proposal else {
            unreachable!()
        };
        export(path, doc, next)?;
        writeln!(out, "Operations written: {path}").unwrap();
    }
    Ok(out)
}

pub(super) fn export(
    path: &str,
    original: &LaneDocument,
    proposal: &LaneDocument,
) -> Result<(), Failure> {
    // Apply compares the entire unmarked document. Embed canonical JSON
    // directly to retain signed zero and avoid another numeric decoder.
    let old = save_lane_document(original, Unmarked);
    let new = save_lane_document(proposal, Unmarked);
    let ops = format!(
        "[{{\"p\":[],\"od\":{},\"oi\":{}}}]\n",
        old.trim_end(),
        new.trim_end()
    );
    publish_ops(Path::new(path), |file| file.write_all(ops.as_bytes()))
        .map_err(|err| input_error(format!("{path}: cannot export operations: {err}")))
}

fn publish_ops(path: &Path, write: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<()> {
    let destination = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    let mut candidates = (0_u64..).map(|i| format!(".kexedit-preview-{}-{i}.tmp", process::id()));
    let dir = loop {
        let name = candidates.next().unwrap();
        if destination.eq_ignore_ascii_case(&name) {
            continue;
        }
        let dir = path.with_file_name(name);
        match builder.create(&dir) {
            Ok(()) => break dir,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    };
    let staged = dir.join("ops.json");
    let written = (|| {
        let mut file = File::create_new(&staged)?;
        write(&mut file)?;
        file.sync_all()
    })();
    // Like a capture without --replace, publish in one step without replacing
    // any destination created while the artifact was being written.
    let published = written.and_then(|()| fs::hard_link(&staged, path));
    let _ = fs::remove_file(staged);
    let _ = fs::remove_dir(dir);
    published
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::run;

    #[test]
    fn preview_export_does_not_publish_partial_bytes_or_replace_a_late_destination() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("kexedit-preview-{}-{stamp}", process::id()));
        fs::create_dir(&dir).unwrap();
        let destination = dir.join(format!(".KEXEDIT-PREVIEW-{}-0.TMP", process::id()));
        let failed = publish_ops(&destination, |file| {
            file.write_all(b"partial")?;
            assert!(!destination.exists());
            Err(io::Error::other("injected write failure"))
        });
        assert_eq!(failed.unwrap_err().to_string(), "injected write failure");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);

        let raced = publish_ops(&destination, |file| {
            fs::write(&destination, b"keep me")?;
            file.write_all(b"replacement")
        });
        assert_eq!(raced.unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&destination).unwrap(), b"keep me");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_file(&destination).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn preview_parser_checks_operands_before_opening_source() {
        assert_eq!(
            parse(&[
                "--target",
                "ride.sock",
                "merge-normal",
                "1",
                "12",
                "2.5",
                "--ops-out",
                "ops.json"
            ]),
            Some((
                Source::Target("ride.sock"),
                Request {
                    edit: Edit::MergeNormal(1, 12, 2.5),
                    ops_out: Some("ops.json")
                }
            ))
        );
        assert_eq!(
            parse(&["ride.kex", "zero-lateral", "0", "6"]),
            Some((
                Source::File("ride.kex"),
                Request {
                    edit: Edit::ZeroLateral(0, 6),
                    ops_out: None
                }
            ))
        );
        for args in [
            &[][..],
            &["--target", "--ops-out", "split", "yaw", "4"],
            &["missing", "split", "lateral", "3"],
            &["missing", "split", "yaw", "-1"],
            &["missing", "smooth", "pitch", "9007199254740992"],
            &["missing", "zero-lateral", "0"],
            &["missing", "merge-normal", "0", "4294967296", "3"],
            &["missing", "merge-normal", "0", "2", "NaN"],
            &["missing", "split", "yaw", "4", "--ops-out"],
            &[
                "missing",
                "smooth",
                "yaw",
                "4",
                "--ops-out",
                "a",
                "--ops-out",
                "b",
            ],
        ] {
            let argv: Vec<_> = std::iter::once("preview")
                .chain(args.iter().copied())
                .collect();
            let (code, error) = run(&argv).unwrap_err();
            assert_eq!(code, 1, "{argv:?}");
            assert!(
                error.starts_with("Usage: kexedit preview"),
                "{argv:?}: {error}"
            );
        }
    }

    #[test]
    fn preview_controls_select_spans_and_include_changed_downstream_entries() {
        let fixture = include_str!("../../../../first-drop.kex");
        let SavedRide::Shaped(mut doc) = kexedit_authoring::open_saved_ride(fixture).unwrap()
        else {
            panic!("expected v5 fixture");
        };
        let (split, split_window) = Edit::Split(Lane::Pitch, 160).propose(&doc).unwrap();
        assert_eq!(
            split_window,
            Window {
                lane: Lane::Pitch,
                start: 0,
                end: 325
            }
        );
        assert_eq!(
            split_window
                .commands(&split)
                .map(|t| (t.start, t.end))
                .collect::<Vec<_>>(),
            [(0.0, 160.0), (160.0, 325.0)]
        );
        doc.transitions[1].shape = Shape::Preset("linear");
        let (smooth, smooth_window) = Edit::Smooth(Lane::Pitch, 325).propose(&doc).unwrap();
        assert_eq!(
            smooth_window,
            Window {
                lane: Lane::Pitch,
                start: 0,
                end: 650
            }
        );
        assert!(
            matches!(smooth.transitions[0].shape, Shape::Bezier([_, b]) if b != -1.4692829768566478)
        );
        assert!(Edit::Smooth(Lane::Pitch, 160).propose(&doc).is_err());

        let command = |lane, start, end, to| Transition {
            lane,
            start,
            end,
            to,
            quantity: if lane == Lane::Pitch {
                "normalG"
            } else {
                "lateralG"
            },
            shape: Shape::Preset("linear"),
        };
        doc.transitions = vec![
            command(Lane::Pitch, 0., 10., 0.8),
            command(Lane::Yaw, 4., 7., 0.2),
            command(Lane::Yaw, 7., 11., 0.),
            command(Lane::Pitch, 10., 20., 1.1),
            command(Lane::Pitch, 40., 50., 1.2),
        ];
        let (zero, window) = Edit::ZeroLateral(4, 11).propose(&doc).unwrap();
        assert_eq!(
            window,
            Window {
                lane: Lane::Yaw,
                start: 4,
                end: 11
            }
        );
        assert_eq!(window.commands(&doc).count(), 2);
        assert_eq!(window.commands(&zero).count(), 0);
        assert_eq!(zero.transitions.len(), 3);
        assert!(Edit::ZeroLateral(4, 7).propose(&doc).is_err());

        let (merge, window) = Edit::MergeNormal(0, 25, 1.15).propose(&doc).unwrap();
        assert_eq!(
            window,
            Window {
                lane: Lane::Pitch,
                start: 0,
                end: 50
            }
        );
        assert_eq!(
            window
                .commands(&merge)
                .map(|t| (t.start, t.end, t.to))
                .collect::<Vec<_>>(),
            [(0., 25., 1.15), (40., 50., 1.2)]
        );
        assert_eq!(
            merge
                .transitions
                .iter()
                .filter(|t| t.lane == Lane::Yaw)
                .count(),
            2
        );
        let (_, same_peak_window) = Edit::MergeNormal(0, 25, 1.1).propose(&doc).unwrap();
        assert_eq!(same_peak_window.end, 25);
    }
}
