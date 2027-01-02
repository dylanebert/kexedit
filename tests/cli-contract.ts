import assert from "node:assert/strict";
import { existsSync, lstatSync, mkdtempSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import expected from "./cli-contract-results.json";
import { parseObserve, parseSample, parseSolve } from "../scripts/native-inspection";

const [mode, ...options] = Bun.argv.slice(2);
const probe = options[0] === "--probe";
const readOnly = options[0] === "--read-only";
const edits = options[0] === "--edits";
const filesOnly = readOnly || edits || options[0] === "--files";
if (probe || filesOnly) options.shift();
const [separator, ...command] = options;
assert(mode === "native" && separator === "--" && command.length,
    "Usage: bun tests/cli-contract.ts native [--probe|--read-only|--edits|--files] -- EXECUTABLE [ARG...]");
assert(probe || filesOnly || process.platform !== "win32",
    "The full contract requires Unix sockets; use --files for the file contract only");
const root = join(import.meta.dir, "..");
const guide = readFileSync(join(root, "docs/cli-contract.md"), "utf8");
const examples = [...guide.matchAll(/^```console\n([\s\S]*?)^```$/gm)].flatMap(([, block]) =>
    block.split(/(?=^\$ )/m).map(entry => {
        const newline = entry.indexOf("\n");
        return { command: entry.slice(2, newline), output: entry.slice(newline + 1) };
    }));
const matched = new Set<(typeof examples)[number]>();
function lookup(argv: string[], { redirect, occurrence = 0 }: { redirect?: string; occurrence?: number } = {}) {
    // Only the inline JSON operand needs quoting in these examples. Never execute the prompt.
    const prompt = argv.map(arg => arg.startsWith("[") ? `'${arg}'` : arg).join(" ") +
        (redirect === undefined ? "" : ` > ${redirect}`);
    const entry = examples.filter(entry => entry.command === prompt)[occurrence];
    assert(entry, `Missing example: ${prompt} (${occurrence + 1})`);
    matched.add(entry);
    return entry.output;
}
const cliExample = (args: string[], options?: Parameters<typeof lookup>[1]) => lookup(["kexedit", ...args], options);

const file = ["drop.kex"], target = ["--target", "ride.sock"];
const solve = (location: string[]) => ["solve", ...location];
const trace = (location: string[]) => ["trace", ...location];
const traceHeader = "tick,time_s,x_m,y_m,z_m,qx,qy,qz,qw,speed_mps,normal_g,lateral_g,longitudinal_g";
const sampleAt324 = (location: string[]) => ["sample", ...location, "324"];
const observeAt325 = (location: string[]) => ["observe", ...location, "325"];
const editFile = "edit.json", inverseFile = "inverse.json";

const edit = lookup(["cat", editFile]).trimEnd();
const inverse = JSON.parse(lookup(["cat", inverseFile]));
const completeText = cliExample(solve(file));

const original = readFileSync(join(root, "src/authoring/first-drop.kex"), "utf8");
// Keep live fixtures within Darwin's Unix socket path limit, independent of TMPDIR.
const temp = process.platform === "darwin" && !filesOnly && !probe ? "/tmp" : tmpdir();
const cwd = mkdtempSync(join(realpathSync(temp), "kex-cli-"));
const socket = join(cwd, target[1]);
const fileLock = join(cwd, "drop.kex.kexedit-lock");
let host: ReturnType<typeof Bun.spawn> | undefined;
let hostLogs: Promise<string[]> | undefined;
let stopped = false;

function run(args: string[], status = 0) {
    const label = `${mode}: kexedit ${args.join(" ")}`;
    try {
        const result = Bun.spawnSync([...command, ...args], { cwd, stdin: "ignore", stdout: "pipe", stderr: "pipe", timeout: 3000 });
        const stdout = result.stdout.toString();
        const stderr = result.stderr.toString();
        assert.equal(result.exitCode, status, `exit status (signal ${result.signalCode}):\n${stderr || stdout}`);
        assert.equal(status ? stdout : stderr, "", status ? "failure stdout" : "success stderr");
        if (status) assert(stderr.trim(), "missing stderr diagnostic");
        return { label, output: status ? stderr : stdout };
    } catch (error) {
        throw new Error(label, { cause: error });
    }
}
function text(args: string[], output: string, status = 0) {
    const actual = run(args, status);
    assert.equal(actual.output, output, `${actual.label}: ${status ? "stderr" : "stdout"}`);
}
function inspection(args: string[], value: unknown, transcript?: string) {
    const { label, output } = run(args);
    try {
        const actual = args[0] === "solve" ? parseSolve(output) :
            args[0] === "sample" ? parseSample(output) : parseObserve(output);
        assert.deepEqual(actual, args[0] === "sample" ? { step: Number(args.at(-1)), lanes: value } : value);
        if (transcript !== undefined) assert.equal(output, transcript);
        return output;
    } catch (error) {
        throw new Error(`${label}: inspection stdout\n${output}`, { cause: error });
    }
}
function diagnostic(args: string[], status: number, pattern: RegExp) {
    const actual = run(args, status);
    assert.match(actual.output, pattern, `${actual.label}: stderr`);
}

function rejectsJson(location: string[]) {
    for (const args of [solve(location), trace(location), sampleAt324(location), observeAt325(location)]) {
        text([...args, "--json"], `${args[0]}: unexpected argument '--json'\n`, 1);
    }
}

function bytes(file: string, contents: string) {
    assert.deepEqual(readFileSync(join(cwd, file)), Buffer.from(contents), `${file}: saved bytes`);
}

function inspect(location: string[]) {
    const complete = inspection(solve(location), expected.complete, completeText);
    if (location === file) {
        const rows = complete.trimEnd().split("\n");
        assert(rows.length <= 16, `First-drop solve uses ${rows.length} rows`);
        for (const row of rows) assert([...row].length <= 80, `First-drop solve exceeds 80 columns: ${row}`);
    }
    inspection(sampleAt324(location), expected.sample, cliExample(sampleAt324(file)));
    const { length, endTick, endReason, refusal } = expected.complete;
    inspection(observeAt325(location), {
        length, endTick, endReason, refusal, tick: 325, offsetMeters: 0, observation: expected.observation,
    }, cliExample(observeAt325(target)));
    if (location === target) rejectsJson(location);
}

function checkHelp() {
    const top = run(["--help"]).output;
    for (const verb of ["solve", "trace", "sample", "observe", "get", "preview", "apply", "undo", "host", "stop", "capture"]) {
        assert.match(top, new RegExp(`\\b${verb} +`), `--help lists ${verb}`);
        assert(run([verb, "--help"]).output.startsWith(`Usage: kexedit ${verb} `), `${verb} --help shows usage`);
    }
    const previewArgs = ["preview", "--help"];
    const previewHelp = run(previewArgs).output;
    const lines = previewHelp.split("\n").map(line => line.trim());
    for (const signature of [
        "split <lane> <tick>",
        "smooth <lane> <tick>",
        "zero-lateral <start> <end>",
        "merge-normal <start> <peak-tick> <g>",
        "refit <proposal-ops-file> --exit <tick> --limits <m> <rad> <m/s>",
        "[--free <lane> <start> <min> <max>]... [--end <lane> <start> <min> <max>]",
        "[--match exit|time|distance]",
        "yaw-ramp <start> <limit> <m> <rad>",
        "level <start> <limit> <m>",
        "tapered-arc <pitch|yaw> <start> <limit> <m> <rad>",
    ]) {
        assert(lines.some(line => line === signature || line.startsWith(`${signature}  `)),
            `preview --help omits ${signature}`);
    }
    assert.equal(previewHelp, cliExample(previewArgs), "preview --help transcript");
    const retired = ["create", "describe", "energy", "key", "live", "open", "rates", "retime", "roll", "span", "target"];
    for (const args of [["describe"], ["describe", "--target", "unused.sock"], ...retired.map(verb => [verb, ...file])]) {
        text(args, `Unknown command '${args[0]}'. Run kexedit --help for available commands.\n`, 1);
    }

    const help = run(["apply", "--help"]).output.replace(/\s+/g, " ");
    for (const phrase of ["--ops-file", "nonempty JSON list", 'path "p"', '"od" + "oi" replace',
        '"oi" adds', '"od" removes', '"li" inserts', '"ld" removes', 'A mismatched "od" or "ld" refuses']) {
        assert(help.includes(phrase), `apply --help omits ${phrase}`);
    }
    const shapes = /Shapes:\s*(\w+) takes params \[c1, c2\], absolute cubic controls in the transition's units; (\w+(?:, \w+)*) take params null\./.exec(help);
    assert(shapes, "apply --help omits shape parameters");
    const [, cubic, presets] = shapes;
    const ids = [cubic, ...presets.split(", ")];
    assert.deepEqual([...ids].sort(), ["bezier", "linear", "quadIn", "quadOut", "sineInOut", "smootherstep", "smoothstep"],
        "apply --help lists every supported shape");
    if (readOnly) return;
    const { initialLanes, transitions: [first] } = JSON.parse(original);
    for (const id of ids) {
        const params = id === cubic ? [initialLanes.pitch.value, first.to] : null;
        const ops = [{ p: ["transitions", 0, "shape"], od: first.shape, oi: { id, params } }];
        const inverse = run(["apply", ...file, JSON.stringify(ops)]).output;
        assert.equal(parseSolve(run(solve(file)).output).endReason, "complete", `solve after applying ${id}`);
        text(["undo", ...file, inverse], original);
        bytes(file[0], original);
    }
}

function previewEdit(ride: string, location: string[], live: boolean) {
    const get = ["get", ...location];
    const apply = ["apply", ...location];
    const undo = (inverse: string) => run(["undo", ...location, ...(live ? [] : [inverse])]).output;
    const setup = run([...apply, '[{"p":["style"],"oi":{"rail":[-0,0.3,0.7]}},{"p":["extensions"],"oi":{"custom":{"number":0.12345678901234568,"zero":-0}}}]']).output;
    const snapshot = run(get).output;
    const opsFile = "split.json";
    const artifactPath = join(cwd, opsFile);
    const edit = ["split", "pitch", "160", "--ops-out", opsFile];
    const transcript = cliExample(["preview", ...file, ...edit]);
    text(["preview", ...location, ...edit], transcript);
    text(get, snapshot);
    bytes(ride, snapshot);

    const artifact = readFileSync(artifactPath, "utf8");
    const [{ p, od, oi }] = JSON.parse(artifact);
    const { kex, ...unmarked } = JSON.parse(snapshot);
    assert.equal(kex, 1);
    assert.deepEqual(p, []);
    assert.deepEqual(od, unmarked);
    assert.deepEqual(oi, { ...unmarked, transitions: oi.transitions });
    assert.deepEqual(oi.transitions.map(({ start, end }: { start: number; end: number }) => [start, end]),
        [[0, 160], [160, 325], [325, 650]]);
    diagnostic(["preview", ...location, ...edit], 1, /cannot export operations/);
    bytes(opsFile, artifact);

    if (!live && process.platform !== "win32") {
        // The name is occupied even if following it would find no file.
        const link = "dangling.json";
        symlinkSync("absent.json", join(cwd, link));
        diagnostic(["preview", ...location, ...edit.slice(0, -1), link], 1, /cannot export operations/);
        assert(lstatSync(join(cwd, link)).isSymbolicLink());
        assert(!existsSync(join(cwd, "absent.json")));
    }

    // A style change is unrelated to the selected pitch transition but must
    // invalidate the full snapshot. Refusal must not add an undo entry.
    const unrelated = run([...apply, '[{"p":["style","tie"],"oi":[0,0,0]}]']).output;
    const changed = run(get).output;
    const accept = [...apply, "--ops-file", opsFile];
    diagnostic(accept, 1, /stale/i);
    text(get, changed);
    bytes(ride, changed);
    assert.equal(undo(unrelated), snapshot);
    const inverse = run(accept).output;
    const applied = run(get).output;
    assert.deepEqual(JSON.parse(applied), { kex, ...oi });
    bytes(ride, applied);
    if (live) text(["get", ride], applied);
    if (!live) writeFileSync(join(cwd, "split-inverse.json"), inverse);
    text(["undo", ...location, ...(live ? [] : ["--ops-file", "split-inverse.json"])], snapshot);
    text(get, snapshot);
    bytes(ride, snapshot);
    assert.equal(undo(setup), original);
    bytes(ride, original);
    rmSync(artifactPath);
}

function drivenPreview(ride: string, location: string[], live: boolean) {
    const get = ["get", ...location];
    const preview = ["preview", ...location];
    const apply = ["apply", ...location];
    const undo = ["undo", ...location];
    const snapshot = run(get).output;
    const originalBytes = readFileSync(join(cwd, ride), "utf8");
    const yaw = ["yaw-ramp", "20", "100", "4.95", "0.5"];
    const level = ["level", "20", "100", "4.95"];
    const arc = ["tapered-arc", "yaw", "20", "100", "4.95", "-0.4"];
    const crossing = (output: string, lane: string, rate: number) => {
        assert.match(output, /Stations relative to tick 20\nRequested station \[m\]: 4\.95\nCrossing step: 69 -> 70\n/);
        assert.match(output, /Crossing station \[m\]: 5\n/);
        assert(output.includes(`Post-crossing ${lane} rate [rad/s]: ${rate} on steps [70, 140)\n`));
        assert.match(output, /Exit error at tick 70: .*\nSuffix max error at ticks 70\.\.=140:/);
    };
    if (!live) {
        for (const [edit, destination, lane] of [[level, "level.txt", "pitch"], [arc, "arc.txt", "yaw"]] as const) {
            const args = [...preview, ...edit];
            assert.equal(cliExample(args, { redirect: destination }), "");
            crossing(run(args).output, lane, 0);
        }
    }
    const opsFile = live ? "arc.json" : "yaw.json";
    const args = [...preview, ...(live ? arc : yaw), "--ops-out", opsFile];
    assert.equal(cliExample(args, { redirect: live ? "live-arc.txt" : "yaw.txt" }), "");
    crossing(run(args).output, "yaw", live ? 0 : 2);
    bytes(ride, originalBytes);
    text(get, snapshot);

    const refusalOps = "no-crossing.json";
    diagnostic([...preview, "level", "20", "69", "4.95", "--ops-out", refusalOps], 1, /not reached by the limit tick/);
    assert(!existsSync(join(cwd, refusalOps)));
    const unrelated = run([...apply, '[{"p":["style"],"oi":{"tie":[0,0,0]}}]']).output;
    const changed = run(get).output;
    const accept = [...apply, "--ops-file", opsFile];
    diagnostic(accept, 1, /stale/i);
    bytes(ride, changed);
    text([...undo, ...(live ? [] : [unrelated])], snapshot);

    const inverseFile = live ? "arc-inverse.json" : "yaw-inverse.json";
    assert.equal(cliExample(accept, { redirect: inverseFile }), "");
    writeFileSync(join(cwd, inverseFile), run(accept).output);
    const applied = run(get).output;
    const [{ p, od, oi }] = JSON.parse(readFileSync(join(cwd, opsFile), "utf8"));
    const { kex, ...unmarked } = JSON.parse(snapshot);
    assert.deepEqual(p, []);
    assert.deepEqual(od, unmarked);
    assert.deepEqual(oi, { ...unmarked, transitions: oi.transitions });
    assert.equal(oi.transitions.length, 1);
    assert.equal(oi.transitions[0].lane, "yaw");
    assert.equal(oi.transitions[0].start, 20);
    assert.equal(oi.transitions[0].end, 70);
    assert.deepEqual(JSON.parse(applied), { kex, ...oi });
    text(["get", ride], applied);
    bytes(ride, applied);
    const sample = ["sample", ...location, "70"];
    text(sample, cliExample(sample));
    const restore = [...undo, ...(live ? [] : ["--ops-file", inverseFile])];
    assert.equal(cliExample(restore, { redirect: live ? "live-restored.kex" : "restored.kex" }), "");
    text(restore, snapshot);
    bytes(ride, snapshot);
}

function refitPullout(ride: string, location: string[], live: boolean) {
    const input = readFileSync(join(cwd, ride), "utf8");
    const get = ["get", ...location];
    const snapshot = run(get).output;
    const apply = ["apply", ...location];
    const undo = (inverse: string) => ["undo", ...location, ...(live ? [] : [inverse])];
    const preview = ["preview", ...location];
    const extent = "Verdict: complete\nTicks: 220 of 220";
    const before = traceRows(run(trace(location)).output, extent, 220);
    const handFile = "pullout-hand.json";
    const out = "pullout-fitted.json";
    const destination = ["--ops-out", out];
    run([...preview, "merge-normal", "15", "95", "3.04", "--ops-out", handFile]);
    const [{ od, oi: hand }] = JSON.parse(readFileSync(join(cwd, handFile), "utf8"));
    const ordinary = "pullout-ordinary.json";
    writeFileSync(join(cwd, ordinary), JSON.stringify([
        { p: ["transitions"], od: od.transitions, oi: hand.transitions },
    ]));
    const free = ["--free", "pitch", "15", "2.5", "3.5"];
    const timing = ["--end", "pitch", "15", "80", "95"];
    const controls = ["--exit", "125", "--limits", ".03", ".004", ".015", ...free];
    const fit = [...preview, "refit", handFile, ...controls];
    const fixed = run([...fit, ...destination]).output;
    assert.match(fixed, /Search: 1 timings/);
    assert.match(fixed, /Fitted preference score: .*; within limits: false/);
    assert.match(fixed, /did not meet the exit limits; no operations exported/);
    assert(!existsSync(join(cwd, out)), "unmet limits exported operations");
    const exact = run([...preview, "refit", ordinary, "--exit", "125", "--limits", "0", "0", "0",
        ...free, ...timing, ...destination]).output;
    assert.match(exact, /Search: 16 timings/);
    assert.match(exact, /did not meet the exit limits; no operations exported/);
    assert(!existsSync(join(cwd, out)), "retiming with unmet exact limits exported operations");
    diagnostic([...preview, "refit", ordinary, "--exit", "105", "--limits", ".03", ".004", ".015", ...free, ...destination],
        1, /pitch controls at or after exit tick 105 change, including inherited values/);
    assert(!existsSync(join(cwd, out)), "invalid scope exported operations");
    if (!live) {
        const otherLane = "pullout-two-lanes.json";
        writeFileSync(join(cwd, otherLane), JSON.stringify([{ p: ["transitions"], od: od.transitions,
            oi: [{ ...hand.transitions[1], start: 0, end: 10, to: .01 }, ...hand.transitions] }]));
        const twoLanes = run([...preview, "refit", otherLane, ...controls]).output;
        assert.match(twoLanes, /yaw \(lateralG\) \[0, 60\)\nOriginal transitions:\n  \[25, 60\).*\nHand transitions:\n  \[0, 10\)/);
        for (const mode of ["time", "distance"]) {
            const report = run([...preview, "refit", ordinary, ...controls, ...timing, "--match", mode]).output;
            assert.match(report, mode === "time" ? /matching ticks through exit/ : /matching original heartline stations/);
            assert.match(report, /Fitted preference score: .*; within limits: true/);
        }
    }
    const report = run([...fit, ...timing, ...destination]).output;
    assert.match(report, /Affected steps \(Original -> Hand\):\npitch \(normalG\) \[15, 125\)/);
    assert.match(report, /Original transitions:\n  \[15, 50\).*\n  \[50, 85\).*\n  \[105, 125\)/);
    assert.match(report, /Affected steps \(Hand -> Fitted\):\npitch \(normalG\) \[15, 125\)/);
    assert.match(report, /Hand preference score: .*; within limits: false/);
    assert.match(report, /Fitted preference score: .*; within limits: true/);
    assert.match(report, /Fitted replay:\nVerdict: complete\nTicks: 220 of 220/);
    text(get, snapshot);
    bytes(ride, input);
    const [artifact] = JSON.parse(readFileSync(join(cwd, out), "utf8"));
    assert.deepEqual(artifact.p, []);
    assert.deepEqual(artifact.od, od);
    const [peak, ...rest] = artifact.oi.transitions;
    assert.deepEqual(rest, hand.transitions.slice(1), "unselected transitions fixed");
    assert.deepEqual({ ...artifact.oi, transitions: [{ ...peak, to: 3.04, end: 95 }, ...rest] }, hand);
    assert(peak.to >= 2.5 && peak.to <= 3.5 && peak.end >= 80 && peak.end < 95 && Number.isInteger(peak.end));

    const unrelated = run([...apply, '[{"p":["style"],"oi":{"tie":[0,0,0]}}]']).output;
    const changed = run(get).output;
    diagnostic([...fit, ...timing], 1, /stale old value/);
    diagnostic([...apply, "--ops-file", out], 1, /stale/i);
    text(get, changed);
    text(undo(unrelated), snapshot);
    const inverse = run([...apply, "--ops-file", out]).output;
    const after = traceRows(run(trace(location)).output, extent, 220);
    const errors = after.slice(125).map((row, i) => {
        const ref = before[125 + i];
        const norm = (q: number[]) => { const n = Math.hypot(...q); return q.map(v => v / n); };
        const a = norm(row.slice(5, 9)), b = norm(ref.slice(5, 9));
        const angle = 2 * Math.acos(Math.min(1, Math.abs(a.reduce((sum, v, j) => sum + v * b[j], 0))));
        return [Math.hypot(row[2] - ref[2], row[3] - ref[3], row[4] - ref[4]), angle, Math.abs(row[9] - ref[9])];
    });
    assert(errors[0].every((error, i) => error <= [.03, .004, .015][i]), `applied exit: ${errors[0]}`);
    const suffix = errors[0].map((_, i) => Math.max(...errors.map(error => error[i])));
    const reported = [...report.matchAll(/Suffix max error at ticks 125\.\.=220: (\S+) m, (\S+) rad, (\S+) m\/s/g)];
    assert.equal(reported.length, 2, "hand and fitted suffix reports");
    assert(suffix.every((e, i) => Math.abs(e - Number(reported[1][i + 1])) < 1e-7), `applied suffix: ${suffix}`);
    assert(suffix[0] < Number(reported[0][1]), "fitted downstream position improved over hand");
    text(["get", ride], run(get).output);
    text(undo(inverse), snapshot);
    text(get, snapshot);
    bytes(ride, snapshot);
    rmSync(join(cwd, handFile));
    rmSync(join(cwd, out));
}

function previewRefusals() {
    const ride = "preview-refusals.kex";
    const doc = JSON.parse(original);
    doc.length = 60;
    doc.constants.heartToCom = 0.1;
    doc.transitions = [[0, 10, 0.8], [10, 20, 1.1], [40, 50, 1.2]].map(([start, end, to]) =>
        ({ lane: "pitch", quantity: "normalG", start, end, to, shape: { id: "linear", params: null } }));
    doc.transitions.push(...[[4, 7, 0.2], [7, 11, 0]].map(([start, end, to]) =>
        ({ lane: "yaw", quantity: "lateralG", start, end, to, shape: { id: "linear", params: null } })));
    const input = JSON.stringify(doc);
    writeFileSync(join(cwd, ride), input);
    const smooth = run(["preview", ride, "smooth", "pitch", "10"]).output;
    assert.match(smooth, /Affected steps: \[0, 20\)/);
    assert.match(smooth, /Proposal transitions:\n  \[0, 10\) to 0\.8 bezier/);
    const zero = run(["preview", ride, "zero-lateral", "4", "11"]).output;
    assert.match(zero, /Affected lane: yaw \(lateralG\)\nAffected steps: \[4, 11\)/);
    assert.match(zero, /Proposal transitions:\n  none \(hold\)/);
    bytes(ride, input);
    const merge = ["preview", ride, "merge-normal", "0"];
    const opsFile = "refused.json";
    const destination = ["--ops-out", opsFile];
    diagnostic(["preview", ride, "split", "pitch", "10", ...destination], 1, /preview refused/);
    assert(!existsSync(join(cwd, opsFile)), "invalid selection exported operations");
    const complete = run([...merge, "25", "1.2"]).output;
    assert.match(complete, /Affected steps: \[0, 50\)/);
    const metrics = (label: string) => {
        const line = complete.split("\n").find(line => line.startsWith(`${label}: `));
        assert(line, `missing ${label}`);
        const values = /: (\S+) m, (\S+) rad, (\S+) m\/s$/.exec(line);
        assert(values, line);
        return values.slice(1).map(Number);
    };
    const exit = metrics("Exit error at tick 50");
    const suffix = metrics("Suffix max error at ticks 50..=60");
    assert(exit.every(value => Number.isFinite(value) && value > 0), "merge changes the exit pose and speed");
    assert(suffix.every((value, i) => Number.isFinite(value) && value >= exit[i]), "suffix maxima include the exit");
    assert(suffix.some((value, i) => value > exit[i]), "suffix replay finds divergence after the exit");
    for (const [end, peak, reason] of [
        ["25", "5", /Proposal replay:\nVerdict: unsatisfiable\nTicks: 43 of 60\nRefusal tick: 43\nRefusal lane: forces\nRefusal quantity: speed magnitude/],
        ["1", "1e308", /Proposal replay:\nNative evaluation error: forces: nonfinite angular rate/],
    ] as const) {
        const report = run([...merge, end, peak, ...destination]).output;
        assert.match(report, /Original replay:\nVerdict: complete\nTicks: 60 of 60/);
        assert.match(report, reason);
        assert.match(report, /Exit and suffix errors unavailable: tick 50 not retained by both replays/);
        assert.match(report, /Proposal refused; no operations exported/);
        assert(!existsSync(join(cwd, opsFile)), "incomplete proposal exported operations");
        bytes(ride, input);
    }
    writeFileSync(join(cwd, "native-refusal.json"), JSON.stringify([
        { p: ["transitions", 0, "to"], od: 0.8, oi: 5 },
    ]));
    const refit = run(["preview", ride, "refit", "native-refusal.json", "--exit", "20",
        "--limits", "1", "1", "1", "--free", "pitch", "0", "0", "10000", ...destination]).output;
    assert.match(refit, /Hand replay:\nVerdict: unsatisfiable/);
    assert.match(refit, /Original or hand replay refused; no operations exported/);
    assert(!existsSync(join(cwd, opsFile)), "native hand refusal exported operations");
    bytes(ride, input);
}

function editStyle(ride: string, location: string[], live: boolean) {
    const style = { rail: [0.12, 0.62, 0.95], spine: [0.9, 0.26, 0.07], tie: [0.14, 0.75, 0.28] };
    const apply = (ops: unknown[]) => ["apply", ...location, JSON.stringify(ops)];
    const add = apply([{ p: ["style"], oi: style }]);
    const inverse = cliExample(add);
    const solveBefore = run(solve(location)).output;
    const get = ["get", ...location];
    const read = () => JSON.parse(run(get).output);
    text(get, original);
    text(add, inverse);
    assert.deepEqual(read(), { ...JSON.parse(original), style });
    text(get, readFileSync(join(cwd, ride), "utf8"));
    text(solve(location), solveBefore);
    const saved = run(get).output;
    const reset = { p: ["style", "rail"], od: style.rail };
    for (const [op, reason] of [
        [{ p: ["style", "tie"], od: [0, 0, 0] }, /style.tie.*op 1/],
        [{ p: ["style", "ties"], oi: [0, 0, 0] }, /invalid result:.*ties/],
        [{ p: ["style", "spine"], od: style.spine, oi: [1.1, 0, 0] }, /invalid result:.*style.spine/],
    ] as const) {
        diagnostic(apply([reset, op]), 1, reason);
        text(get, saved);
        bytes(ride, saved);
    }
    const undo = (inverse: string) => ["undo", ...location, ...(live ? [] : [inverse])];
    const undoReset = run(apply([reset])).output;
    assert.deepEqual(read().style, { spine: style.spine, tie: style.tie });
    text(undo(undoReset), saved);
    text(undo(inverse), original);
    bytes(ride, original);
    if (live) diagnostic(undo(inverse), 1, /no edit in history/);
}

function editRide(ride: string, location: string[], live: boolean) {
    text(["get", ...location], original);
    const applyFromFile = (location: string[]) => ["apply", ...location, "--ops-file", editFile];
    const apply = live ? ["apply", ...location, edit] : applyFromFile(location);
    const redirect = live ? undefined : inverseFile;
    const applyOutput = cliExample(apply, { redirect });
    const applied = run(apply);
    assert.deepEqual(JSON.parse(applied.output), inverse, `${applied.label}: inverse JSON`);
    if (redirect) {
        assert.equal(applyOutput, "", "redirected apply displays no stdout");
        writeFileSync(join(cwd, redirect), applied.output);
    } else {
        assert.deepEqual(JSON.parse(applyOutput), inverse, "live example inverse JSON");
    }
    const changed = original.replace('"speed": 6.7', '"speed": 0');
    bytes(ride, changed);
    text(["get", ...location], changed);
    const staleText = cliExample(applyFromFile(file));
    text(applyFromFile(location), staleText, 1);
    bytes(ride, changed);
    inspection(solve(location), expected.refused, cliExample(solve(file), { occurrence: 1 }));
    text(trace(location), cliExample(trace(file)));
    const { length, endTick, endReason, refusal } = expected.refused;
    inspection(["observe", ...location, "0"], {
        length, endTick, endReason, refusal, tick: 0, offsetMeters: 0, observation: null,
    }, cliExample(["observe", ...file, "0"]));
    const undo = ["undo", ...location, ...(live ? [] : ["--ops-file", inverseFile])];
    assert.equal(cliExample(undo, { redirect: "/dev/null" }), "", "redirected undo displays no stdout");
    text(undo, original);
    bytes(ride, original);
    text(["get", ...location], original);
    inspection(solve(location), expected.complete, completeText);
    if (live) {
        diagnostic(undo, 1, /no edit in history|nothing to undo|history is empty/i);
        bytes(ride, original);
    }
}

function traceRows(output: string, extent: string, end: number) {
    const lines = output.trimEnd().split("\n");
    assert.equal(lines.slice(0, 2).join("\n"), extent, "trace verdict and extent");
    const rows = lines.slice(lines.indexOf(traceHeader) + 1);
    assert(lines.includes(traceHeader), "missing trace CSV header");
    assert.equal(rows.length, end + 1, "trace must contain every retained tick and no unsolved ticks");
    return rows.map((row, tick) => {
        const fields = row.split(",");
        assert.equal(fields.length, 13, `trace tick ${tick}: column count`);
        assert(fields.every(field => field !== "" && Number.isFinite(Number(field))), `trace tick ${tick}: numeric fields`);
        const values = fields.map(Number);
        assert.deepEqual(values.slice(0, 2), [tick, tick / 100], "trace tick and time");
        return values;
    });
}

function checkTraceEdit(location: string[], live: boolean) {
    const before = run(trace(location)).output;
    const extent = "Verdict: complete\nTicks: 650 of 650";
    const originalRows = traceRows(before, extent, 650);
    const { transitions: [first] } = JSON.parse(original);
    const ops = [{ p: ["transitions", 0, "to"], od: first.to, oi: first.to + 0.125 }];
    const inverse = run(["apply", ...location, JSON.stringify(ops)]).output;
    const after = run(trace(location)).output;
    const edited = traceRows(after, extent, 650);
    for (const [label, lo, hi] of [["pose", 2, 9], ["speed", 9, 10], ["loads", 10, 13]] as const) {
        assert(edited.some((row, i) => row.slice(lo, hi).some((value, j) => value !== originalRows[i][lo + j])),
            `editing a pitch target must change trace ${label}`);
    }
    text(["undo", ...location, ...(live ? [] : [inverse])], original);
    text(trace(location), before);
    return { before, after };
}

const sharp = "sharp.kex";
function writeSharp() {
    writeFileSync(join(cwd, sharp), JSON.stringify({
        kex: 1, version: 6, length: 2,
        initial: { position: [0, 0, 0], rotation: [0, 0, 0, 1], speed: 10 },
        constants: { g: 10, heartToCom: 0, mass: 500, friction: 0, drag: 0 },
        lanes: {
            pitch: [{ start: 0, end: 2, quantity: "normalG", values: [1, 2] }],
            yaw: [{ start: 0, end: 2, quantity: "lateralG", values: [0, 0] }],
            roll: [{ start: 0, end: 2, quantity: "rollRadPerSecond", values: [0, 0] }],
            speed: [{ start: 0, end: 2, quantity: "speedMps", values: [10, 10], accelerationLimit: 1 }],
        },
    }));
}
function checkSharp(location: string[]) {
    const sample = (step: number, normal: number) => inspection(["sample", ...location, String(step)], {
        pitch: { quantity: "normalG", value: normal }, yaw: { quantity: "lateralG", value: 0 },
        roll: { quantity: "rollRadPerSecond", value: 0 },
        speed: { quantity: "speedMps", value: 10, accelerationLimit: 1 },
    });
    sample(0, 1);
    const outgoing = sample(1, 2);
    text(["sample", ...location, "2"], "sample step: expected an integer in [0, 2)\n", 1);
    text(["sample", ...location, "-1"], "sample step: expected a nonnegative integer\n", 1);

    // At 10 m/s the extra 1g needs 1 rad/s for 10 ms. The arriving
    // frame denotes the angle of the packed pair, independent of norm.
    const pitch = 2 * Math.atan2(Math.fround(Math.sin(0.005)), Math.fround(Math.cos(0.005)));
    for (const [tick, expectedNormal] of [[0, 1], [1, 1], [2, 1 + Math.cos(pitch)]]) {
        const { label, output } = run(["observe", ...location, String(tick)]);
        const { observation, ...boundary } = parseObserve(output);
        assert.deepEqual(boundary, { length: 2, endTick: 2, endReason: "complete", refusal: null, tick, offsetMeters: 0 }, label);
        const matches = (normal: number) => Math.abs(normal - expectedNormal) < 5e-12;
        assert(observation && matches(observation.normal), `${label}: expected ${expectedNormal}g, got ${observation?.normal}g`);
        if (tick === 1) {
            const wrong = parseSample(outgoing).lanes.pitch.value;
            assert(!matches(wrong), `${label}: outgoing step incorrectly matches the incoming load`);
        }
    }
}

const acceleratingRoll = "accelerating-roll.kex";
function writeAcceleratingRoll() {
    // As in the accelerating-roll observation oracle, pitch and yaw stay
    // zero, so only the roll angle changes the gravity projection.
    writeFileSync(join(cwd, acceleratingRoll), JSON.stringify({
        kex: 1, version: 6, length: 2,
        initial: { position: [1.25, 3.5, -2e6], rotation: [0, 0, 0, 1], speed: 2.125 },
        constants: { g: 8, heartToCom: 0, mass: 1, friction: 0, drag: 0 },
        lanes: {
            pitch: [{ start: 0, end: 2, quantity: "pitchRadPerSecond", values: [0, 0] }],
            yaw: [{ start: 0, end: 2, quantity: "yawRadPerSecond", values: [0, 0] }],
            roll: [{ start: 0, end: 2, quantity: "rollRadPerSecond", values: [8, 0] }],
            speed: [{ start: 0, end: 2, quantity: "speedMps", values: [10, 10], accelerationLimit: [200, 425] }],
        },
    }));
}
function checkAnalyticTrace() {
    const rows = traceRows(run(trace([acceleratingRoll])).output, "Verdict: complete\nTicks: 2 of 2", 2);
    const solved = parseSolve(run(solve([acceleratingRoll])).output);
    assert.deepEqual(solved.endpoint.position, [1.25, 3.5, -2e6 - 0.09375]);
    assert.equal(solved.extremes.height.min.value, 3.5);
    // Analytic straight translation under constant acceleration, with body
    // roll about forward (-Z): 0.08 radians after step 0, then held.
    for (const [tick, z, angle, speed, accel] of [
        [0, 0, 0, 2.125, 200], [1, -0.03125, 0.08, 4.125, 200], [2, -0.09375, 0.08, 8.375, 425],
    ]) {
        const row = rows[tick];
        assert.deepEqual(row.slice(2, 10), [1.25, 3.5, -2e6 + z, 0, 0, angle ? Math.fround(-Math.sin(angle / 2)) : 0,
            Math.fround(Math.cos(angle / 2)), speed], `analytic trace pose and speed at ${tick}`);
        assert(Math.abs(row[10] - Math.cos(angle)) < 1e-9, `analytic normal load at ${tick}`);
        assert(Math.abs(row[11] + Math.sin(angle)) < 5e-9, `analytic lateral load at ${tick}`);
        assert.equal(row[12], accel / 8, `incoming acceleration load at ${tick}`);
    }
}

function checkDisplacedRoll(location: string[]) {
    // Constant acceleration: v = v0 + at and s = v0*t + a*t²/2.
    // At 5 ms in step 0: v = 3.125 m/s, s = 0.013125 m, roll = 0.04 rad.
    // At tick 2: v = 8.375 m/s and s = 0.03125 + 0.0625 = 0.09375 m.
    const offsetMeters = 0.013125 - 0.09375;
    const { label, output } = run(["observe", ...location, "2", "--offset", String(offsetMeters)]);
    const { observation, ...boundary } = parseObserve(output);
    assert.deepEqual(boundary, { length: 2, endTick: 2, endReason: "complete", refusal: null, tick: 2, offsetMeters }, label);
    assert(observation, `${label}: station must be realized`);
    assert.equal(observation.speedMps, 8.375, `${label}: speed belongs to tick 2, not the station`);
    assert.equal(observation.longitudinal, 425 / 8, `${label}: acceleration belongs to incoming step 1, not the station's step 0`);
    // Packed endpoint distances, speeds and rates are exact here. Station
    // interpolation starts at identity; only f64 arithmetic needs allowance.
    for (const [field, want] of Object.entries({
        rollRadPerSecond: 8 * 8.375 / 3.125, normal: Math.cos(0.04), lateral: -Math.sin(0.04),
    })) {
        assert(Math.abs(observation[field] - want) < 1e-12, `${label}: ${field} expected ${want}, got ${observation[field]}`);
    }
}

function checkPartial(location: string[]) {
    // Two flat driven ticks at 1 m/s, then forces requiring at least 5 m/s.
    // The published distance and position are f32; the station loads are analytic.
    const refusal = { reason: "unsatisfiable", tick: 2, lane: "forces", quantity: "speed magnitude", need: 5, have: 1 };
    const solved = { length: 4, endTick: 2, endReason: "unsatisfiable", refusal };
    const extent = (value: number) => ({ min: { value, tick: 0 }, max: { value, tick: 0 } });
    const distance = Math.fround(2 * 0.01 * 1);
    inspection(solve(location), {
        ...solved, endpoint: { position: [0, 0, -distance], rotation: [0, 0, 0, 1], omega: [0, 0, 0], speed: 1, distance, a: 0 },
        extremes: { height: extent(0), speed: extent(1), normal: extent(1), lateral: extent(0) },
    });
    inspection(["sample", ...location, "0"], {
        pitch: { quantity: "pitchRadPerSecond", value: 0 },
        yaw: { quantity: "yawRadPerSecond", value: -0 },
        roll: { quantity: "rollRadPerSecond", value: 0 },
        speed: { quantity: "speedMps", value: 1, accelerationLimit: 2 },
    });
    inspection(["sample", ...location, "3"], {
        pitch: { quantity: "normalG", value: 1 }, yaw: { quantity: "lateralG", value: 0 },
        roll: { quantity: "rollRadPerSecond", value: 0 },
        speed: { quantity: "speedMps", value: 1, accelerationLimit: 2 },
    });
    inspection(["observe", ...location, "2", "--offset", "-0"], {
        ...solved, tick: 2, offsetMeters: -0,
        observation: { lateral: 0, normal: 1, longitudinal: 0, rollRadPerSecond: 0, speedMps: 1 },
    });
    inspection(["observe", ...location, "3"], { ...solved, tick: 3, offsetMeters: 0, observation: null });
}

async function checkUnixSocket(ride: string, check: (location: string[]) => void) {
    stopped = false;
    const process = Bun.spawn([...command, "host", ride, ...target], {
        cwd, stdin: "ignore", stdout: "pipe", stderr: "pipe",
    });
    host = process;
    hostLogs = Promise.all([new Response(process.stdout).text(), new Response(process.stderr).text()]);
    const deadline = performance.now() + 3000;
    while (!existsSync(socket) && host.exitCode === null && performance.now() < deadline) await Bun.sleep(10);
    assert(existsSync(socket) && lstatSync(socket).isSocket(), "host did not bind ride.sock");
    check(target);
    text(["stop", ...target], "");
    const exit = await Promise.race([host.exited, Bun.sleep(3000).then(() => "timeout")]);
    assert.equal(exit, 0, "host exit after stop");
    const [stdout, stderr] = await hostLogs;
    assert.equal(stdout, "", "headless host stdout");
    if (stderr) assert.equal(stderr, "host listening: ride.sock\n", "headless host stderr");
    assert(!existsSync(socket), "host socket remains after stop");
    assert(!existsSync(join(cwd, `${ride}.kexedit-lock`)), "host writer lock remains after stop");
    stopped = true;
}

function checkListInsertion(ride: string, location: string[], live: boolean) {
    const get = ["get", ...location];
    const before = run(get).output;
    const document = JSON.parse(before);
    const index = document.transitions.length;
    const transition = { lane: "yaw", quantity: "lateralG", start: 649, end: 650, to: 0.2,
        shape: { id: "linear", params: null } };
    const ops = "insert-transition.json", inverseOps = "remove-transition.json";
    writeFileSync(join(cwd, ops), JSON.stringify([{ p: ["transitions", index], li: transition }]));
    const inverse = run(["apply", ...location, "--ops-file", ops]).output;
    assert.deepEqual(JSON.parse(inverse), [{ p: ["transitions", index], ld: transition }]);
    const after = run(get).output;
    document.transitions.push(transition);
    assert.deepEqual(JSON.parse(after), document);
    bytes(ride, after);

    if (!live) writeFileSync(join(cwd, inverseOps), inverse);
    text(["undo", ...location, ...(live ? [] : ["--ops-file", inverseOps])], before);
    text(get, before);
    bytes(ride, before);
}

function checkFileReads() {
    for (const name of ["straight", "retime", "body-rates", "geometric-handoff", "first-drop", "manual"]) {
        const pin = readFileSync(join(root, `tests/canonical/${name}.kex`), "utf8");
        const doc = JSON.parse(pin);
        delete doc.kex;
        const shuffled = JSON.stringify(doc, (_, v) => v && typeof v === "object" && !Array.isArray(v)
            ? Object.fromEntries(Object.entries(v).reverse()) : v);
        writeFileSync(join(cwd, "unordered.kex"), shuffled);
        text(["get", "unordered.kex"], pin);
        bytes("unordered.kex", shuffled);
    }
    const at = ["observe", sharp, String(Number.MAX_SAFE_INTEGER), "--offset"];
    // Compare binary64, including signed zero, at an unavailable station.
    // Round exact integers once: Bun's direct hex parser overflows early.
    const overflow = (1n << 1024n) - (1n << 970n); // halfway from MAX_VALUE to 2^1024
    const values = ["\ufeff\u00a0+1.e0\u2029", "-.125", "010", "-1e-999", "5e-324", "0O17", "0B01",
        "0x" + "0".repeat(1100) + "1", `0x${(overflow - 1n).toString(16)}`];
    for (const delta of [-1n, 0n, 1n]) {
        // Halfway between adjacent doubles above 2^100, even and odd lower significands.
        for (const half of [1n, 3n]) values.push(`0b${((1n << 100n) + (half << 47n) + delta).toString(2)}`);
    }
    for (const value of values) {
        const { label, output } = run([...at, value]);
        const result = parseObserve(output);
        assert.equal(result.tick, Number.MAX_SAFE_INTEGER, label);
        assert.equal(result.observation, null, label);
        assert.equal(result.offsetMeters, /^0[box]/i.test(value) ? Number(BigInt(value)) : Number(value), label);
    }
    for (const value of ["", " \ufeff", "\u00851", "NaN", "Infinity", "1e999", "-0x1", "0b2", "0o8", "0x", "1_0",
        `0x${overflow.toString(16)}`]) {
        text(["observe", "missing", "0", "--offset", value], "offset: expected finite meters\n", 1);
    }
    text(["observe", "missing", "9007199254740992"], "observe tick: expected a nonnegative integer\n", 1);
    text(["sample", "missing", "+1"], "sample step: expected a nonnegative integer\n", 1);
}

async function checkContract() {
    writeFileSync(join(cwd, file[0]), original);
    const discovery = (args: string[], status = 0) => text(args, cliExample(args), status);
    writeSharp();
    checkSharp([sharp]);
    writeAcceleratingRoll();
    checkDisplacedRoll([acceleratingRoll]);
    checkAnalyticTrace();
    const nonfiniteLoads = "nonfinite-loads.kex";
    const tinyGravity = JSON.parse(readFileSync(join(cwd, acceleratingRoll), "utf8"));
    tinyGravity.constants.g = 1e-308;
    // Keep the first two rows finite: an error on the last row must not
    // publish those rows or even the verdict. run() requires empty stdout.
    tinyGravity.lanes.speed[0].accelerationLimit[0] = 1;
    writeFileSync(join(cwd, nonfiniteLoads), JSON.stringify(tinyGravity));
    const checkNonfiniteLoads = (location: string[]) => {
        run(["observe", ...location, "1", "--offset", "0"]);
        diagnostic(["observe", ...location, "2", "--offset", "0"], 1, /invalid inspection result/);
        diagnostic(trace(location), 1, /nonfinite longitudinal load at tick 2/);
    };
    checkNonfiniteLoads([nonfiniteLoads]);
    const partial = "partial.kex";
    const sampleDocument = `{
        "kex":1,"version":6,"length":4,
        "initial":{"position":[0,0,0],"rotation":[0,0,0,1],"speed":1},
        "constants":{"g":9.81,"heartToCom":0,"mass":500,"friction":0,"drag":0},
        "lanes":{
            "pitch":[{"start":0,"end":2,"quantity":"pitchRadPerSecond","values":[0,0]},
                     {"start":2,"end":4,"quantity":"normalG","values":[1,1]}],
            "yaw":[{"start":0,"end":2,"quantity":"yawRadPerSecond","values":[-0,0]},
                   {"start":2,"end":4,"quantity":"lateralG","values":[0,0]}],
            "roll":[{"start":0,"end":4,"quantity":"rollRadPerSecond","values":[0,0,0,0]}],
            "speed":[{"start":0,"end":4,"quantity":"speedMps","values":[1,1,1,1],"accelerationLimit":2}]
        }
    }`;
    writeFileSync(join(cwd, partial), sampleDocument);
    checkPartial([partial]);
    const prefix = run(trace([partial])).output;
    assert.match(prefix, /\nRefusal tick: 2\n/);
    for (const [tick, row] of traceRows(prefix, "Verdict: unsatisfiable\nTicks: 2 of 4", 2).entries()) {
        assert.deepEqual(row.slice(2), [0, 0, tick ? Math.fround(-tick / 100) : 0, 0, 0, 0, 1, 1, 1, 0, 0]);
    }
    const dwell = JSON.parse(sampleDocument);
    dwell.length = 2;
    dwell.initial.speed = 0;
    dwell.lanes.pitch.pop();
    dwell.lanes.yaw.pop();
    dwell.lanes.roll[0].end = dwell.lanes.speed[0].end = 2;
    dwell.lanes.roll[0].values = [0, 0];
    dwell.lanes.speed[0].values = [0, 0];
    writeFileSync(join(cwd, "dwell.kex"), JSON.stringify(dwell));
    assert.match(run(trace(["dwell.kex"])).output,
        /^Verdict: stalled\nTicks: 0 of 2\nRefusal tick: 0\nRefusal lane: energy\nNeed \[m\/s\]: 0\nHave \[m\/s\]: 0\n[^\n]+\n0,[^\n]+,,,\n$/);

    // Straight travel needs only two display poses, regardless of length.
    dwell.initial.speed = 1e10;
    dwell.lanes.speed[0].values = [1e10, 1e10];
    writeFileSync(join(cwd, "long-travel.kex"), JSON.stringify(dwell));
    const travel = traceRows(run(trace(["long-travel.kex"])).output, "Verdict: complete\nTicks: 2 of 2", 2);
    assert.equal(travel[2][4], -2e8, "trace retains the endpoint without a spatial path");
    assert.match(run(solve(["long-travel.kex"])).output, /Verdict: complete\nTicks: 2 of 2/);
    // Two one-radian turns of radius 10^11 m exceed the adaptive pose
    // budget. Tick inspection still does not require display geometry.
    const curved = structuredClone(dwell);
    curved.initial.speed = 1e13;
    curved.lanes.speed[0].values = [1e13, 1e13];
    curved.lanes.yaw[0].values = [100, 100];
    writeFileSync(join(cwd, "long-arc.kex"), JSON.stringify(curved));
    traceRows(run(trace(["long-arc.kex"])).output, "Verdict: complete\nTicks: 2 of 2", 2);
    diagnostic(solve(["long-arc.kex"]), 2, /ride capacity/);
    if (probe) {
        inspection(sampleAt324(file), expected.sample);
        rejectsJson(file);
    } else {
        discovery(["--help"]);
        discovery(["slove"], 1);
        for (const verb of ["solve", "trace", "sample", "observe", "apply"]) discovery([verb, "--help"]);
        checkHelp();
        rejectsJson(file);
        writeFileSync(join(cwd, editFile), `${edit}\n`);
        inspect(file);
        checkFileReads();

        writeFileSync(join(cwd, "bad.kex"), "{");
        diagnostic(["solve", "bad.kex"], 1, /malformed JSON/i);
        const broken = JSON.parse(readFileSync(join(root, "tests/canonical/straight.kex"), "utf8"));
        broken.spans[0].normal.push({ tick: 25, value: -1e308, ease: "hold" });
        writeFileSync(join(cwd, "evaluation-error.kex"), JSON.stringify(broken));
        diagnostic(["solve", "evaluation-error.kex"], 2, /forces: nonfinite angular rate/i);
        diagnostic(trace(["evaluation-error.kex"]), 2, /forces: nonfinite angular rate/i);

        const bodyRates = {
            kex: 1, version: 5, length: 18,
            initial: { position: [0, 0, 0], rotation: [0, 0, 0, 1], speed: 2 },
            constants: { g: 9.81, heartToCom: 0, mass: 1, friction: 0, drag: 0 },
            initialLanes: { pitch: { quantity: "pitchRadPerSecond", value: 0 },
                yaw: { quantity: "yawRadPerSecond", value: 0 }, roll: { quantity: "rollRadPerSecond", value: 0 } },
            transitions: [],
        };
        writeFileSync(join(cwd, "free-body-rates.kex"), JSON.stringify({
            ...bodyRates, energy: { kind: "free" },
        }));
        diagnostic(solve(["free-body-rates.kex"]), 2, /unsupported lane combination/);
        writeFileSync(join(cwd, "driven-mixed-lanes.kex"), JSON.stringify({
            ...bodyRates,
            initialLanes: { ...bodyRates.initialLanes, pitch: { quantity: "normalG", value: 1 } },
            energy: { kind: "driven", target: 2, accel: 2 },
        }));
        diagnostic(solve(["driven-mixed-lanes.kex"]), 2, /unsupported lane combination/);

        const stalled = JSON.parse(sampleDocument);
        stalled.initial.speed = 0;
        stalled.length = 1;
        for (const lane of ["pitch", "yaw", "roll"]) {
            stalled.lanes[lane] = [{ start: 0, end: 1, quantity: `${lane}RadPerSecond`, values: [0] }];
        }
        stalled.lanes.speed = [{ start: 0, end: 1, quantity: "free" }];
        writeFileSync(join(cwd, "stalled.kex"), JSON.stringify(stalled));
        inspection(["solve", "stalled.kex"], {
            ...expected.refused, length: 1, endReason: "stalled",
            refusal: { reason: "stalled", tick: 0, lane: "energy", need: 0, have: 0 },
        });
        const initial = run(trace(["stalled.kex"])).output.split(`${traceHeader}\n`)[1];
        assert.deepEqual(initial.trimEnd().split(",").slice(10), ["", "", ""], "no loads before the first accepted step");
        if (readOnly) return;
        editRide(file[0], file, false);
        const fileTraces = checkTraceEdit(file, false);
        editStyle(file[0], file, false);
        checkListInsertion(file[0], file, false);
        if (edits) {
            assert(!existsSync(fileLock), "file writer lock remains after undo");
            return;
        }
        previewEdit(file[0], file, false);
        previewRefusals();
        const driven = readFileSync(join(root, "docs/driven-preview.kex"));
        writeFileSync(join(cwd, "driven.kex"), driven);
        drivenPreview("driven.kex", ["driven.kex"], false);
        const pullout = "pullout.kex";
        writeFileSync(join(cwd, pullout), readFileSync(join(root, "src/authoring/pullout.kex")));
        refitPullout(pullout, [pullout], false);
        assert(!existsSync(fileLock), "file writer lock remains after undo");
        const mixed = "mixed-refit.kex";
        const mixedOps = "mixed-refit.json";
        const mixedOut = "mixed-fitted.json";
        writeFileSync(join(cwd, mixed), JSON.stringify({
            ...bodyRates, length: 20, initial: { ...bodyRates.initial, speed: 6.7 },
            initialLanes: { ...bodyRates.initialLanes, speed: { quantity: "speedMps", value: 6.7 } },
            transitions: [
                { lane: "pitch", quantity: "pitchRadPerSecond", start: 0, end: 10, to: .8, shape: { id: "linear", params: null } },
                { lane: "speed", quantity: "speedMps", start: 0, end: 10, to: 6.7, shape: { id: "linear", params: null } },
            ],
            energy: { kind: "driven", target: 6.7, accel: 400 },
        }));
        writeFileSync(join(cwd, mixedOps), '[{"p":["transitions",1,"to"],"od":6.7,"oi":3.5}]');
        const mixedFit = ["preview", mixed, "refit", mixedOps, "--exit", "20", "--limits", "10", "10", "10",
            "--free", "pitch", "0", "0", "100000", "--free", "speed", "0", "3.5", "3.5", "--match"];
        const distanceFail = run([...mixedFit, "distance", "--ops-out", mixedOut]).output;
        assert.match(distanceFail, /Native evaluation failures: [1-9]\d*[\s\S]*Native evaluation error: tick 0: combined rotation must be less than 180 degrees per tick/);
        assert.match(distanceFail, /Correspondence failures: [1-9]\d*[\s\S]*Correspondence refused: .*exit station/);
        assert.match(distanceFail, /No candidate could be scored; no operations exported/);
        assert(!existsSync(join(cwd, mixedOut)));
        const timeFit = run([...mixedFit, "time", "--ops-out", mixedOut]).output;
        assert.match(timeFit, /Native evaluation failures: [1-9]\d*/);
        assert.match(timeFit, /Correspondence failures: 0/);
        assert.match(timeFit, /Fitted preference score: .*; within limits: true/);
        assert(existsSync(join(cwd, mixedOut)));
        const stationarySuffix = "stationary-suffix.kex";
        const linear = { id: "linear", params: null };
        writeFileSync(join(cwd, stationarySuffix), JSON.stringify({
            ...bodyRates,
            initialLanes: { ...bodyRates.initialLanes, speed: { quantity: "speedMps", value: 2 } },
            transitions: [
                { lane: "yaw", quantity: "yawRadPerSecond", start: 0, end: 2, to: 0, shape: linear },
                { lane: "yaw", quantity: "yawRadPerSecond", start: 3, end: 5, to: 0, shape: linear },
                { lane: "speed", quantity: "speedMps", start: 10, end: 11, to: 0, shape: linear },
            ],
            energy: { kind: "driven", target: 2, accel: 400 },
        }));
        writeFileSync(join(cwd, "stationary-suffix-hand.json"), '[{"p":["transitions",0,"to"],"od":0,"oi":0.1}]');
        const stoppedTail = traceRows(run(trace([stationarySuffix])).output, "Verdict: stalled\nTicks: 12 of 18", 12);
        assert.equal(stoppedTail[12][9], 0, "retain the stopping pose after the exit");
        const stationFit = run(["preview", stationarySuffix, "refit", "stationary-suffix-hand.json",
            "--exit", "5", "--limits", ".1", ".1", ".1", "--free", "yaw", "0", "0", ".2", "--match", "distance"]).output;
        assert.match(stationFit, /Original or hand replay refused; no operations exported\./, "refit cannot export an unsolved suffix");

        if (!filesOnly) {
            writeFileSync(join(cwd, "live.kex"), original);
            await checkUnixSocket("live.kex", location => {
                inspect(location);
                editRide("live.kex", location, true);
                assert.deepEqual(checkTraceEdit(location, true), fileTraces, "file and live trace bytes before and after edit");
                editStyle("live.kex", location, true);
                checkListInsertion("live.kex", location, true);
                previewEdit("live.kex", location, true);
                bytes("drop.kex", original);
            });
            await checkUnixSocket(pullout, location => refitPullout(pullout, location, true));
            const drivenLive = "driven-live.kex";
            writeFileSync(join(cwd, drivenLive), driven);
            await checkUnixSocket(drivenLive, location => drivenPreview(drivenLive, location, true));
            await checkUnixSocket(partial, location => {
                checkPartial(location);
                text(trace(location), prefix);
            });
            await checkUnixSocket(sharp, checkSharp);
            await checkUnixSocket(acceleratingRoll, checkDisplacedRoll);
            await checkUnixSocket(nonfiniteLoads, checkNonfiniteLoads);
        }
        const unchecked = examples.filter(entry => !matched.has(entry) &&
            !(filesOnly && entry.command.split(" ").includes("--target")));
        assert.deepEqual(unchecked.map(entry => entry.command), [],
            "Unchecked console prompts");
    }
}

try {
    await checkContract();
} finally {
    if (host && !stopped) {
        if (host.exitCode === null) host.kill("SIGKILL");
        await host.exited;
        const [, stderr] = (await hostLogs) ?? [];
        if (stderr) console.error(stderr.trimEnd());
    }
    rmSync(cwd, { recursive: true, force: true });
    assert(!existsSync(cwd), `temporary session remains: ${cwd}`);
}
const cases = edits ? "file reads and edits" : readOnly ? "read-only files and help" : probe ? "boundary, displaced observation and exact sample probe" : filesOnly ? "file cases only (Unix sockets not run)" :
    "file and Unix socket cases; host stopped, socket and locks removed";
console.log(`${mode} (${process.platform}): ${cases}; temporary directory removed`);
