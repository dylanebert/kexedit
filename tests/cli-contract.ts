import assert from "node:assert/strict";
import { existsSync, lstatSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import expected from "./cli-contract-results.json";
import { parseObserve, parseSample, parseSolve } from "../scripts/native-inspection";

const [mode, ...options] = Bun.argv.slice(2);
const probe = options[0] === "--probe";
const filesOnly = options[0] === "--files";
const distanceOnly = options[0] === "--distance";
if (probe || filesOnly || distanceOnly) options.shift();
const [separator, ...command] = options;
assert(mode === "native" && separator === "--" && command.length,
    "Usage: bun tests/cli-contract.ts native [--probe|--files|--distance] -- EXECUTABLE [ARG...]");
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
    for (const verb of ["solve", "trace", "sample", "observe", "get", "distance-preview", "apply", "undo", "host", "stop", "capture"]) {
        assert.match(top, new RegExp(`\\b${verb} +`), `--help lists ${verb}`);
        assert(run([verb, "--help"]).output.startsWith(`Usage: kexedit ${verb} `), `${verb} --help shows usage`);
    }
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

    for (const [tick, expectedNormal] of [[0, 1], [1, 1], [2, 1 + Math.cos(0.01)]]) {
        // Flat 1g needs no pitch. At the start of step 1, 2g needs an extra
        // 10 m/s² at 10 m/s: 1 rad/s for 10 ms. At arrival the centripetal
        // term is still 1g, but the gravity projection is cos(0.01) g.
        // Speed and rate are exact in f32. In 1 - 2*qx² the f32 packing
        // error of qx = sin(0.005) is at most 2^-32, giving < 5e-12 in g.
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
        initial: { position: [0, 0, 0], rotation: [0, 0, 0, 1], speed: 2.125 },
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
    // Analytic straight translation under constant acceleration, with body
    // roll about forward (-Z): 0.08 radians after step 0, then held.
    for (const [tick, z, angle, speed, accel] of [
        [0, 0, 0, 2.125, 200], [1, -0.03125, 0.08, 4.125, 200], [2, -0.09375, 0.08, 8.375, 425],
    ]) {
        const row = rows[tick];
        assert.deepEqual(row.slice(2, 10), [0, 0, z, 0, 0, angle ? Math.fround(-Math.sin(angle / 2)) : 0,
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

async function checkDistance() {
    const start = 5, end = 62, meters = 5, curvature = 0.05;
    const turn = "turn.kex", plan = "distance.json", prefix = "distance-prefix.kex";
    const span = (lane: string, quantity: string, start: number, end: number, to: number) =>
        ({ lane, quantity, start, end, to, shape: { id: "linear", params: null } });
    const fixture = {
        kex: 1, version: 5, length: end,
        initial: { position: [0, 0, 0], rotation: [0, 0, 0, 1], speed: 10.1 },
        constants: { g: 9.81, heartToCom: 0, heartToRail: -1.2, mass: 1, friction: 0, drag: 0 },
        initialLanes: { pitch: { quantity: "normalG", value: 1 }, yaw: { quantity: "lateralG", value: 0 },
            roll: { quantity: "rollRadPerSecond", value: 0 } },
        transitions: [span("yaw", "lateralG", 0, 2, 0), span("pitch", "normalG", 20, 24, 1)],
        energy: { kind: "driven", target: 1, accel: 2 } as { kind: string; target?: number; accel?: number },
    };
    const path = join(cwd, turn);
    const write = (doc: typeof fixture) => writeFileSync(path, JSON.stringify(doc).replace('"position":[0', '"position":[-0'));
    const preview = (location: string[], a = start, b = end, m = meters, k = curvature) =>
        ["distance-preview", ...location, ...[a, b, m, k].map(String)];
    const get = (location: string[]) => run(["get", ...location]).output;
    const near = (name: string, actual: number, expected: number, tolerance: number) =>
        assert(Math.abs(actual - expected) <= tolerance, `${name}: ${actual} vs ${expected} (±${tolerance})`);

    function alignment(arrival: number, initialSpeed: number, aligned = true) {
        // Reopen the saved ride. Solve its authored prefix to read the crossing
        // pose, retaining all transitions that affect those steps.
        const reopened = JSON.parse(get([turn])) as typeof fixture;
        reopened.length = arrival;
        assert(!reopened.transitions.some(s => s.start < arrival && arrival < s.end),
            "crossing fixture must let the saved prefix be read without resampling");
        reopened.transitions = reopened.transitions.filter(s => s.end <= arrival);
        writeFileSync(join(cwd, prefix), JSON.stringify(reopened));
        const solved = parseSolve(run(["solve", prefix]).output);
        assert.equal(solved.endReason, "complete");
        const t = (arrival - start) / 100, lead = start / 100;
        const station = (initialSpeed - 2 * lead) * t - t * t;
        const leadDistance = initialSpeed * lead - lead * lead;
        const heading = (s: number) => {
            const u = Math.min(s / meters, 1);
            return curvature * (meters * (u ** 3 - 0.5 * u ** 4) + Math.max(s - meters, 0));
        };
        const actual = 2 * Math.atan2(solved.endpoint.rotation[1], solved.endpoint.rotation[3]);
        near("crossing station", solved.endpoint.distance, leadDistance + station, 5e-7);
        if (!aligned) {
            assert(Math.abs(actual - heading(station)) > 0.03, "unchanged bake must miss the spatial profile after the speed edit");
            return;
        }
        assert(station >= meters);
        near("heading at the shared 5 m boundary", actual - (station - meters) * curvature, heading(meters), 2e-8);
        let x = 0, z = -leadDistance;
        const ds = station / 4096;
        for (let i = 0; i < 4096; i++) {
            const yaw = heading((i + 0.5) * ds);
            x -= Math.sin(yaw) * ds;
            z -= Math.cos(yaw) * ds;
        }
        near("crossing heartline x", solved.endpoint.position[0], x, 7e-5);
        near("crossing heartline z", solved.endpoint.position[2], z, 7e-5);
    }

    function exercise(location: string[], live: boolean) {
        const base = get(location);
        const canonical = JSON.parse(base) as typeof fixture;
        const baseBytes = readFileSync(path, "utf8");
        const apply = (edit: string) => run(["apply", ...location, edit]).output;
        const commit = ["apply", ...location, "--plan-file", plan];
        const undo = (inverse: string, expected: string) => {
            writeFileSync(join(cwd, "distance-inverse.json"), inverse);
            text(["undo", ...location, ...(live ? [] : ["--ops-file", "distance-inverse.json"])], expected);
            bytes(turn, expected);
        };
        const makePlan = (arrival: number) => {
            const before = readFileSync(path, "utf8");
            const output = run(preview(location)).output;
            bytes(turn, before);
            const { preview: summary } = JSON.parse(output);
            assert.deepEqual(summary, { scope: [start, end], bake: [start, arrival], lengthM: meters,
                endCurvatureRadPerM: curvature, durationChangeTicks: 0 });
            writeFileSync(join(cwd, plan), output);
        };
        const speed = JSON.stringify([{ p: ["initial", "speed"], od: 10.1, oi: 12.1 }]);
        makePlan(58);
        if (live) text(preview(location), run(preview([turn])).output);
        bytes(turn, baseBytes);
        const planPath = join(cwd, plan);
        const generated = readFileSync(planPath, "utf8");
        const { preview: summary } = JSON.parse(generated);
        const unguarded = [{ p: ["transitions", 2], li: span("yaw", "lateralG", 61, 62, 0.2) }];
        for (const invalid of [
            JSON.stringify({ preview: null, ops: unguarded }),
            JSON.stringify({ preview: summary, ops: unguarded }),
            generated.replace('"lengthM":5', '"lengthM":0'),
            JSON.stringify({ preview: summary, ops: [{ p: [], od: null, oi: canonical }] }),
            generated.replace('"bake":[5,58]', '"bake":[5,63]'),
            generated.replace(/\}\]\}\n$/, `},${speed.slice(1, -1)}]}\n`),
        ]) {
            assert.notEqual(invalid, generated, "malformed plan fixture must differ from generated plan");
            writeFileSync(planPath, invalid);
            diagnostic(commit, 1, /one guarded ride replacement/);
            bytes(turn, baseBytes);
            if (live) diagnostic(["undo", ...location], 1, /no edit in history/);
        }
        writeFileSync(join(cwd, "ordinary.json"), JSON.stringify(unguarded));
        const ordinaryInverse = run(["apply", ...location, "--ops-file", "ordinary.json"]).output;
        assert.deepEqual(JSON.parse(get(location)).transitions.at(-1), unguarded[0].li);
        undo(ordinaryInverse, base);
        writeFileSync(planPath, generated);
        for (const edit of [speed, '[{"p":["constants","mass"],"od":1,"oi":2}]']) {
            const inverse = apply(edit);
            const changed = get(location);
            diagnostic(commit, 1, /stale ride snapshot/);
            bytes(turn, changed);
            undo(inverse, base);
        }
        const inverse = run(commit).output;
        const baked = get(location);
        bytes(turn, baked);
        assert.match(baked, /"position": \[\s*-0,/);
        const saved = JSON.parse(get([turn])) as typeof fixture;
        assert.deepEqual({ ...saved, transitions: saved.transitions.filter(s => s.lane !== "yaw" || s.end <= start) }, canonical,
            "only selected yaw changes; unselected transitions and all other fields survive reopening");
        assert.equal(saved.transitions.filter(s => s.lane === "yaw" && s.start >= start).length, 53);
        alignment(58, 10.1);

        const undoSpeed = apply(speed);
        const changed = get(location);
        alignment(49, 12.1, false);
        makePlan(49);
        const undoRebake = run(commit).output;
        const refreshed = get(location);
        bytes(turn, refreshed);
        const rebaked = JSON.parse(get([turn])) as typeof fixture;
        assert.equal(rebaked.transitions.filter(s => s.lane === "yaw" && s.start >= start).length, 44);
        assert.deepEqual(rebaked.transitions.filter(s => s.lane !== "yaw" || s.end <= start), canonical.transitions);
        alignment(49, 12.1);
        undo(undoRebake, changed);
        undo(undoSpeed, baked);
        undo(inverse, base);
        if (live) diagnostic(["undo", ...location], 1, /no edit in history/);
    }

    write(fixture);
    exercise([turn], false);
    if (!filesOnly && process.platform !== "win32") await checkUnixSocket(turn, location => exercise(location, true));
    const refused = (args: string[], reason: RegExp, mutate?: (doc: typeof fixture) => void) => {
        const doc = structuredClone(fixture);
        mutate?.(doc);
        write(doc);
        const before = readFileSync(path, "utf8");
        diagnostic(args, 1, reason);
        bytes(turn, before);
    };
    refused(preview([turn], 5, 57), /insufficient scope/);
    refused(preview([turn], 5, 63), /scope within the ride/);
    refused(preview([turn], 1), /scope cuts a yaw transition/);
    refused(preview([turn], 5, 61), /change unselected yaw/, d => d.transitions.push(span("yaw", "lateralG", 61, 62, 0.2)));
    refused(preview([turn]), /zero incoming lateralG/, d => { d.transitions[0].to = 0.2; });
    refused(preview([turn], 0), /level, unbanked/, d => { d.initial.rotation = [Math.sin(0.01), 0, 0, Math.cos(0.01)]; });
    refused(preview([turn], 0), /level, unbanked/, d => { d.initial.rotation = [0, 0, Math.sin(0.01), Math.cos(0.01)]; });
    refused(preview([turn]), /requires normalG 1/, d => { d.transitions[1].to = 1.1; });
    refused(preview([turn]), /rollRadPerSecond 0/, d => d.transitions.push(span("roll", "rollRadPerSecond", 20, 21, 0.01)));
    refused(preview([turn]), /requires driven energy/, d => { d.energy = { kind: "free" }; });
    refused(preview([turn], 0, 62, 0.04), /moving arrival/, d => { d.energy.target = 0; d.energy.accel = 2000; });
    refused(preview([turn], 5, 62), /cannot reach scope start/, d => { d.initial.speed = 4; });

    // A later yaw span keeps both its authored target and its incoming value
    // when the new bake has the same scope boundary. Test actual samples too.
    write(fixture);
    const planDoc = JSON.parse(run(preview([turn])).output).ops[0].oi as typeof fixture;
    const destination = planDoc.transitions.at(-1)!.to;
    const suffix = structuredClone(fixture);
    suffix.transitions.push(span("yaw", "lateralG", 6, 7, destination), span("yaw", "lateralG", 61, 62, 0.2));
    write(suffix);
    const unselected = ["sample", turn, "61"];
    const suffixSample = run(unselected).output;
    writeFileSync(join(cwd, plan), run(preview([turn], 5, 61)).output);
    run(["apply", turn, "--plan-file", plan]);
    const savedSuffix = JSON.parse(get([turn])) as typeof fixture;
    assert.deepEqual(savedSuffix.transitions.at(-1), suffix.transitions.at(-1));
    text(unselected, suffixSample);

    writeSharp();
    diagnostic(preview([sharp]), 1, /requires a version 5 ride/);
}

async function checkLevelPitch() {
    const ride = "grade.kex", plan = "grade-plan.json", prefix = "grade-prefix.kex";
    const grade = -0.06, railLength = 2, offset = 1.4, g = 9.81;
    // Concentric circles around the same center: the heart is on the inside.
    const railRadius = railLength / -grade, heartRadius = railRadius - offset;
    const meters = heartRadius * -grade, length = 40;
    const near = (actual: number, expected: number, tolerance: number, label: string) =>
        assert(Math.abs(actual - expected) <= tolerance, `${label}: ${actual} vs ${expected}`);
    for (const [speed, acceleration, com] of [[10, 0, 0], [14.8, -2, 0.2]]) {
        const fixture = {
            kex: 1, version: 5, length,
            initial: { position: [0, offset * Math.cos(grade), offset * Math.sin(grade)],
                rotation: [Math.sin(grade / 2), 0, 0, Math.cos(grade / 2)], speed },
            constants: { g, heartToCom: com, heartToRail: -offset, mass: 1, friction: 0, drag: 0 },
            initialLanes: { pitch: { quantity: "normalG", value: Math.cos(grade) },
                yaw: { quantity: "lateralG", value: 0 }, roll: { quantity: "rollRadPerSecond", value: 0 } },
            transitions: [], energy: { kind: "driven", target: acceleration ? 6 : speed, accel: 2 },
        };
        const path = join(cwd, ride), base = JSON.stringify(fixture);
        writeFileSync(path, base);
        const preview = (end: number) => ["distance-preview", ride, "0", String(end), String(meters), "--level-pitch"];
        const distance = (tick: number) => speed * tick / 100 + 0.5 * acceleration * (tick / 100) ** 2;
        const arrival = Array.from({ length }, (_, i) => i + 1).find(t => distance(t) > meters)!;
        diagnostic(preview(arrival - 1), 1, /insufficient scope/);
        diagnostic(preview(arrival + 1), 1, /change unselected pitch/);
        const result = run(preview(length)).output;
        bytes(ride, base);
        if (acceleration === 0 && !filesOnly && process.platform !== "win32") {
            await checkUnixSocket(ride, location =>
                text(["distance-preview", ...location, ...preview(length).slice(2)], result));
        }
        assert.deepEqual(JSON.parse(result).preview, { scope: [0, length], bake: [0, arrival],
            lengthM: meters, endPitchRad: 0, durationChangeTicks: 0 });
        writeFileSync(join(cwd, plan), result);
        run(["apply", ride, "--plan-file", plan]);
        // A yaw edit can start at level arrival.
        run(["distance-preview", ride, String(arrival), String(length), "1", "0.05"]);
        const baked = JSON.parse(run(["get", ride]).output);
        assert.deepEqual({ ...baked, transitions: [] }, fixture);
        assert.equal(baked.transitions.length, arrival);
        assert(baked.transitions.every((span: { lane: string; quantity: string }) =>
            span.lane === "pitch" && span.quantity === "normalG"));
        for (const tick of [1, arrival - 1, arrival, arrival + 1, length]) {
            writeFileSync(join(cwd, prefix), JSON.stringify({ ...baked, length: tick,
                transitions: baked.transitions.filter((span: { end: number }) => span.end <= tick) }));
            const { endpoint, endReason } = parseSolve(run(["solve", prefix]).output);
            assert.equal(endReason, "complete");
            const s = distance(tick), previous = distance(tick - 1);
            const angle = (d: number) => grade + Math.min(d, meters) / heartRadius;
            const pitch = angle(s), before = angle(previous), rate = 100 * (pitch - before);
            const speedBefore = speed + acceleration * (tick - 1) / 100;
            const speedAt = speed + acceleration * tick / 100;
            near(endpoint.speed, speedAt, 2e-6, "arrival speed");
            near(endpoint.distance, s, 3e-7, "heart travel");
            near(2 * Math.atan2(endpoint.rotation[0], endpoint.rotation[3]), pitch, 1e-8, "arrival frame");
            near(endpoint.omega[0], rate, 1e-7, "held pitch rate");
            const sample = parseSample(run(["sample", ride, String(tick - 1)]).output).lanes.pitch;
            assert.equal(sample.quantity, "normalG");
            near(sample.value!, Math.cos(before) + rate * (speedBefore - com * rate) / g, 1e-10, "authored Normal");
            const observed = parseObserve(run(["observe", ride, String(tick)]).output).observation!;
            near(observed.normal, Math.cos(pitch) + rate * speedAt / g, 3e-7, "arrival heart load");
            if (tick > arrival) assert.equal(sample.value, 1, "outgoing Normal hold");
            const railY = railRadius * (Math.cos(grade) - Math.cos(pitch));
            const railZ = railRadius * (Math.sin(grade) - Math.sin(pitch)) - Math.max(0, s - meters);
            // Reconstruct both rails from the heart frame using the trial offset.
            const p = 2 * Math.atan2(endpoint.rotation[0], endpoint.rotation[3]);
            const residual = Math.hypot(endpoint.position[1] - offset * Math.cos(p) - railY,
                endpoint.position[2] - offset * Math.sin(p) - railZ);
            for (const lateral of [-0.425, 0.425]) near(endpoint.position[0] + lateral, lateral, 1e-9, "rail x");
            if (tick >= arrival) {
                // First-order arc/straight seam defect: k * covered * remainder / 2.
                const covered = meters - distance(arrival - 1), remainder = distance(arrival) - meters;
                near(residual, covered * remainder / (2 * heartRadius), 4e-7, "split seam position residual");
            } else near(residual, 0, 2e-7, "circular rail position");
        }
    }
}

async function checkRateArc() {
    const ride = "transport.kex", plan = "transport-plan.json", prefix = "transport-prefix.kex";
    const start = 2, end = 14, length = 18, offset = 0.023, meters = 0.108, curvature = -0.5;
    const fixture = {
        kex: 1, version: 5, length,
        initial: { position: [0, 0, 0], rotation: [0, 0, 0, 1], speed: 2 },
        constants: { g: 9.81, heartToRail: -1.4, heartToCom: 0, mass: 1, friction: 0, drag: 0 },
        initialLanes: { pitch: { quantity: "pitchRadPerSecond", value: 0 },
            yaw: { quantity: "yawRadPerSecond", value: 0 }, roll: { quantity: "rollRadPerSecond", value: 0 } },
        transitions: [], energy: { kind: "driven", target: 2, accel: 2 },
    };
    const write = (doc: unknown) => writeFileSync(join(cwd, ride), JSON.stringify(doc));
    const get = () => run(["get", ride]).output;
    const preview = (axis: string, a = start, b = end, m = meters, lead = offset) =>
        ["distance-preview", ride, ...[a, b, m, "--rate", axis, lead, curvature].map(String)];
    function exercise(axis: "pitch" | "yaw", speed: number, acceleration = 0, arcLength = meters, lead = offset) {
        const base = get(), station = (tick: number) => speed * tick / 100 + acceleration * (tick / 100) ** 2 / 2;
        const angle = (s: number) => curvature * Math.max(0, Math.min(arcLength, s - station(start) - lead));
        const s0 = station(start) + lead;
        const arrival = Array.from({ length }, (_, i) => i + 1).find(i => station(i) >= s0 + arcLength)!;
        const result = run(preview(axis, start, end, arcLength, lead)).output;
        const { preview: summary, ops } = JSON.parse(result);
        const spans = ops[0].oi.transitions.filter((s: { start: number }) => s.start < end);
        assert.deepEqual(summary, { scope: [start, end], bake: [start, arrival], lengthM: arcLength,
            offsetM: lead, axis, curvatureRadPerM: curvature, durationChangeTicks: 0 });
        if (!acceleration) assert(spans.length <= 3, "cruise interior must use a hold, not one transition per tick");
        writeFileSync(join(cwd, plan), result);
        const inverse = run(["apply", ride, "--plan-file", plan]).output;
        const reopened = JSON.parse(get());
        assert.deepEqual({ ...reopened, transitions: reopened.transitions.filter((s: { start: number }) => s.start >= end) }, JSON.parse(base));
        for (let tick = start; tick < end; tick++) {
            const sample = parseSample(run(["sample", ride, String(tick)]).output).lanes[axis];
            const expected = 100 * (angle(station(tick + 1)) - angle(station(tick)));
            assert.equal(sample.quantity, `${axis}RadPerSecond`);
            assert(Math.abs(sample.value! - expected) < 1e-12, `rate tick ${tick}`);
        }
        for (const tick of new Set([arrival - 1, arrival, end])) {
            writeFileSync(join(cwd, prefix), JSON.stringify({ ...reopened, length: tick,
                transitions: reopened.transitions.filter((s: { end: number }) => s.end <= tick) }));
            const { endpoint, endReason } = parseSolve(run(["solve", prefix]).output);
            assert.equal(endReason, "complete");
            const s = station(tick), a = angle(s), straight = Math.max(0, s - s0 - arcLength);
            const component = axis === "pitch" ? 0 : 1;
            assert(Math.abs(2 * Math.atan2(endpoint.rotation[component], endpoint.rotation[3]) - a) < 3e-9);
            const bend = (1 - Math.cos(a)) / curvature + straight * Math.sin(a);
            const along = Math.min(s, s0) + Math.sin(a) / curvature + straight * Math.cos(a);
            const residual = Math.hypot(endpoint.position[axis === "pitch" ? 1 : 0] - (axis === "pitch" ? bend : -bend),
                endpoint.position[2] + along);
            // Each split seam's leading position defect is at most |k| ds²/8.
            const ds = (speed + acceleration * tick / 100) / 100;
            assert(residual < Math.abs(curvature) * ds ** 2 / 4 + 1e-7, `split seam position: ${residual}`);
        }
        const old = JSON.parse(base);
        if (old.transitions.length) assert.equal(parseSample(run(["sample", ride, String(end)]).output).lanes[axis].value, 0.1);
        writeFileSync(join(cwd, "transport-inverse.json"), inverse);
        text(["undo", ride, "--ops-file", "transport-inverse.json"], base);
        bytes(ride, base);
    }
    write(fixture);
    const initialPlan = run(preview("yaw")).output;
    if (!filesOnly && process.platform !== "win32") await checkUnixSocket(ride, location =>
        text(["distance-preview", ...location, ...preview("yaw").slice(2)], initialPlan));
    exercise("yaw", 2);
    writeFileSync(join(cwd, plan), initialPlan);
    run(["apply", ride, '[{"p":["initial","speed"],"od":2,"oi":2.5},{"p":["energy","target"],"od":2,"oi":2.5}]']);
    diagnostic(["apply", ride, "--plan-file", plan], 1, /stale ride snapshot/);
    exercise("yaw", 2.5);
    write({ ...fixture, energy: { ...fixture.energy, target: 3, accel: 1 },
        transitions: [{ lane: "pitch", quantity: "pitchRadPerSecond", start: end, end: end + 1,
            shape: { id: "linear", params: null }, to: 0.2 }] });
    exercise("pitch", 2, 1);
    write(fixture);
    exercise("pitch", 2, 0, 0.005, 0.006); // both seams occur inside one step
    diagnostic(preview("yaw", start, start + 2), 1, /insufficient scope/);
    diagnostic(preview("yaw", start, end, meters, -1), 1, /nonnegative offset/);
    write({ ...fixture, initialLanes: { ...fixture.initialLanes, roll: { quantity: "rollRadPerSecond", value: 0.1 } } });
    diagnostic(preview("yaw"), 1, /zero rates on the other lanes/);
    // An independently integrated taper crosses two changing-drive seams.
    const taper = .032;
    write({ ...fixture, energy: { ...fixture.energy, target: 6 },
        initialLanes: { ...fixture.initialLanes, speed: { quantity: "speedMps", value: 2.5 } },
        transitions: [{ lane: "speed", quantity: "speedMps", start: 0, end: 10,
            to: 1.5, shape: { id: "linear", params: null } }] });
    const tapered = [...preview("yaw"), "--taper", String(taper)];
    diagnostic([...preview("yaw"), "--taper", String(meters)], 1, /taper at most half/);
    const taperPlan = run(tapered).output;
    const taperedPreview = JSON.parse(taperPlan).preview;
    assert.equal(taperedPreview.taperM, taper);
    const before = readFileSync(join(cwd, ride), "utf8");
    writeFileSync(join(cwd, plan), taperPlan.replace(`"taperM":${taper}`, `"taperM":${meters}`));
    diagnostic(["apply", ride, "--plan-file", plan], 1, /one guarded ride replacement/);
    bytes(ride, before);
    writeFileSync(join(cwd, plan), taperPlan);
    run(["apply", ride, "--plan-file", plan]);
    const positions = [0];
    let speed = 2;
    const smooth = (u: number) => u * u * (3 - 2 * u);
    for (let i = 0; i < length; i++) {
        const target = i < 10 ? 2.5 - (i + .5) / 10 : 1.5;
        const sample = parseSample(run(["sample", ride, String(i)]).output);
        assert(Math.abs(sample.lanes.speed.value! - target) < 1e-12);
        const change = Math.max(-.02, Math.min(.02, target - speed));
        positions.push(positions[i] + (speed + change / 2) / 100);
        speed += change;
    }
    const origin = positions[start] + offset;
    for (let i = start; i < length; i++) {
        const ds = (positions[i + 1] - positions[i]) / 256;
        let total = 0;
        for (let j = 0; j < 256; j++) {
            const s = positions[i] + (j + .5) * ds - origin;
            total += smooth(Math.max(0, Math.min(1, s / taper, (meters - s) / taper))) * ds;
        }
        const actual = parseSample(run(["sample", ride, String(i)]).output).lanes.yaw.value!;
        assert(Math.abs(actual - 100 * curvature * total) < 7e-7, `taper angle at tick ${i}`);
    }
    const endpoint = parseSolve(run(["solve", ride]).output).endpoint;
    assert(Math.abs(2 * Math.atan2(endpoint.rotation[1], endpoint.rotation[3]) - curvature * (meters - taper)) < 3e-9);
    assert(Math.abs(endpoint.distance - positions.at(-1)!) < 5e-8);
    const arrival = positions.findIndex(s => s >= origin + meters);
    assert.deepEqual(taperedPreview.bake, [start, arrival], "taper spans the full arc length");
    write({ ...fixture, energy: { kind: "free" } });
    diagnostic(["solve", ride], 2, /unsupported lane combination/);
    write({ ...fixture, initialLanes: { ...fixture.initialLanes, pitch: { quantity: "normalG", value: 1 } } });
    diagnostic(["solve", ride], 2, /unsupported lane combination/);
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
    const holds = traceRows(run(trace(["dwell.kex"])).output, "Verdict: complete\nTicks: 2 of 2", 2);
    for (const row of holds) assert.deepEqual(row.slice(2), [0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 0], "stationary trace row");

    // A short motion prefix can be valid even when the spatial path is too
    // large to allocate. Trace must not depend on spatial path execution.
    dwell.initial.speed = 1e10;
    dwell.lanes.speed[0].values = [1e10, 1e10];
    writeFileSync(join(cwd, "long-travel.kex"), JSON.stringify(dwell));
    const travel = traceRows(run(trace(["long-travel.kex"])).output, "Verdict: complete\nTicks: 2 of 2", 2);
    assert.equal(travel[2][4], -2e8, "trace retains the endpoint without a spatial path");
    diagnostic(solve(["long-travel.kex"]), 2, /ride capacity/);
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
        editRide(file[0], file, false);
        const fileTraces = checkTraceEdit(file, false);
        editStyle(file[0], file, false);
        assert(!existsSync(fileLock), "file writer lock remains after undo");

        writeFileSync(join(cwd, "bad.kex"), "{");
        diagnostic(["solve", "bad.kex"], 1, /malformed JSON/i);
        const broken = JSON.parse(readFileSync(join(root, "src/authoring/straight.ride.json"), "utf8"));
        broken.spans[0].normal.push({ tick: 25, value: -1e308, ease: "hold" });
        writeFileSync(join(cwd, "evaluation-error.ride.json"), JSON.stringify(broken));
        diagnostic(["solve", "evaluation-error.ride.json"], 2, /normal discriminant/i);
        diagnostic(trace(["evaluation-error.ride.json"]), 2, /normal discriminant/i);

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
        if (!filesOnly) {
            writeFileSync(join(cwd, "live.kex"), original);
            await checkUnixSocket("live.kex", location => {
                inspect(location);
                editRide("live.kex", location, true);
                assert.deepEqual(checkTraceEdit(location, true), fileTraces, "file and live trace bytes before and after edit");
                editStyle("live.kex", location, true);
                bytes("drop.kex", original);
            });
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
    if (!distanceOnly) await checkContract();
    if (!probe) {
        await checkDistance();
        await checkLevelPitch();
        await checkRateArc();
    }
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
const cases = distanceOnly ? "distance edit cases" : probe ? "boundary, displaced observation and exact sample probe" : filesOnly ? "file cases only (Unix sockets not run)" :
    "file and Unix socket cases; host stopped, socket and locks removed";
console.log(`${mode} (${process.platform}): ${cases}; temporary directory removed`);
