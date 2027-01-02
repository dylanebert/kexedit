import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { viewerArtifact } from "../../src/authoring/view-module-headless";
import { createSavedRideReader, type SolvedRide } from "../../src/authoring/view-wasm";
import { TICK_FLOATS, TICK_LANES, laneOf } from "../../src/trajectory/trajectory";
import { POSE_FLOATS } from "../../src/path/path";
import { projectLanes } from "../../src/timeline/lanes";
import { observationSeries } from "../../src/timeline/observations";
import { bendDistance, bendDocument, bendObservation } from "../../src/trajectory/observation.fixture";

type Patch = [number, number | "-0"][];
interface MotionPin {
    name: string;
    text: string;
    length: number;
    lanes?: SolvedRide["lanes"];
    samples?: [string, number?, number?][][];
    header: SolvedRide["trajectory"]["header"];
    rows: number[];
    refusal: SolvedRide["refusal"] | null;
    path: { header: NonNullable<SolvedRide["path"]>["path"]["header"]; poses: number[] } | null;
    openError?: string;
    resolutionError?: string;
}
interface ReleasePin {
    version: number;
    name: string;
    execution: Patch | null;
    policy: Patch;
    observations: { tick: number; value: Record<string, number> | null }[];
}
function pins<T>(name: string): T[] {
    return readFileSync(join(import.meta.dir, `${name}-reference.jsonl`), "utf8").trimEnd()
        .split("\n").map(line => JSON.parse(line));
}
const legacy = pins<MotionPin>("v1-v4-motion");
const shaped = pins<MotionPin>("v5-motion");
const sampled = pins<MotionPin>("v6-motion");
const release = pins<ReleasePin>("saved-ride-release");
const pick = (fixtures: MotionPin[], name: string) => fixtures.find(p => p.name === name)!;

function packed(actual: Float32Array, rows: number[], patches: Patch, label: string,
    stride: number, field: (lane: number) => string, origin: readonly number[]) {
    const expected = Float32Array.from(rows);
    for (const [i, value] of patches) expected[i] = Number(value);
    expect(actual.length, `${label} lane count`).toBe(expected.length);
    for (let i = 0; i < actual.length; i++) {
        const axis = i % stride;
        if (axis < 3 && !Object.is(origin[axis], 0)) {
            // The pins packed world coordinates. These fixtures stay below 8 m
            // per axis: half an ulp <= 2^-22 m. Each side packs a tick and
            // at most one Hermite result (convex endpoint position weights).
            const residual = Math.abs(actual[i] + origin[axis] - expected[i]);
            expect(residual, `${label} world coordinate ${i}`).toBeLessThanOrEqual(4 * 2 ** -22);
            continue;
        }
        if (!Object.is(actual[i], expected[i])) {
            throw new Error(`${label} row ${Math.floor(i / stride)} ${field(i % stride)}: expected ${expected[i]}, got ${actual[i]}`);
        }
    }
}

function rejects(run: () => unknown, diagnostic: string, label = diagnostic) {
    let error: unknown;
    try { run(); } catch (cause) { error = cause; }
    expect(error, label).toBeInstanceOf(Error);
    expect((error as Error).message, label).toBe(diagnostic);
}

function verify(actual: SolvedRide, pin: MotionPin) {
    const { version, constants, initial } = JSON.parse(pin.text);
    expect(actual.origin).toEqual(initial.position);
    const expected = release.find(p => p.version === version && p.name === pin.name)!;
    const label = `v${version} ${pin.name}`;
    expect(actual.version, `${label} version`).toBe(version);
    expect(actual.length, `${label} length`).toBe(pin.length);
    // JSON.stringify in the reference capture drops the sign of zero.
    const header = { ...pin.header, constants: { ...pin.header.constants } };
    for (const key of Object.keys(header.constants) as (keyof typeof header.constants)[]) {
        if (Object.is(constants[key], -0)) header.constants[key] = -0;
    }
    expect(actual.trajectory.header, `${label} header`).toEqual(header);
    expect(actual.refusal, `${label} refusal`).toEqual(pin.refusal ?? undefined);
    packed(actual.trajectory.ticks, pin.rows, expected.execution ?? expected.policy, `${label} ticks`, TICK_FLOATS, laneOf, actual.origin);
    if (pin.path) {
        expect(actual.path?.generation, `${label} generation`).toBe(1);
        const { poses, meters, header: path } = actual.path!.path;
        expect(path.spacing).toBeNull();
        expect(meters).toHaveLength(path.count);
        const ticks = actual.trajectory.ticks;
        expect(Math.fround(path.length)).toBe(ticks[ticks.length-TICK_FLOATS+TICK_LANES.distance]);
        for (const last of [false, true]) {
            const i = last ? poses.length-POSE_FLOATS : 0, j = last ? ticks.length-TICK_FLOATS : 0;
            expect(poses.slice(i,i+POSE_FLOATS), `${label} path endpoint`).toEqual(ticks.slice(j,j+POSE_FLOATS));
        }
    } else expect(actual.path, `${label} initial-only path`).toBeUndefined();
}

function analyticOffset(ride: SolvedRide) {
    for (const [tick, station] of [[10, 0.255], [40, 0.255], [25, 0.25]]) {
        const now = tick / 100;
        const offset = bendDistance(station) - bendDistance(now);
        const sample = ride.observe(offset)(tick);
        const expected = { ...bendObservation(now, station),
            longitudinal: 2 + (6 / 13) * (1 - Math.cos(Math.sqrt(13) * station)) };
        for (const key of Object.keys(expected) as (keyof typeof expected)[]) {
            if (sample === null || Math.abs(sample[key] - expected[key]) > 5e-7 || !Number.isFinite(sample[key])) {
                throw new Error(`analytic station ${station}, tick ${tick}: incorrect ${key}`);
            }
        }
    }
}

const bend = JSON.stringify(bendDocument);

function focused(read: ReturnType<typeof createSavedRideReader>) {
    // Two legal +135° rolls over 0.5 m. The endpoint short arc is −90°.
    const roll = read(JSON.stringify({ ...bendDocument, length: 2,
        initial: { position: [0,0,0], rotation: [0,0,0,1], speed: 25 },
        lanes: { ...Object.fromEntries(["pitch", "yaw", "roll"].map(name => [name, [{
            start: 0, end: 2, quantity: `${name}RadPerSecond`, values: Array(2).fill(name === "roll" ? 75*Math.PI : 0),
        }]])), speed: [{ start: 0, end: 2, quantity: "speedMps", values: [25,25], accelerationLimit: 0 }] } }));
    expect(Array.from(roll.path!.path.meters!)).toContain(.25);
    const middle = roll.placeCar(0, .25, 0, [0,1,0])!;
    expect(middle.position[1]).toBeCloseTo(-Math.SQRT1_2, 6);
    expect(middle.position[0]).toBeCloseTo(Math.SQRT1_2, 6);
    roll.dispose();
    const seams = read(pick(sampled, "seams").text.replace('"values":[0.3,0.4]', '"values":[-0.0,0.4]'));
    expect(seams.lanes.pitch[1]).toEqual({ start: 2, end: 4, quantity: "pitchRadPerSecond", values: [-0, 0.4] });
    expect(Object.is((seams.lanes.pitch[1] as { values: readonly number[] }).values[0], -0)).toBe(true);
    const preview = projectLanes(seams.lanes);
    expect(preview[3].map(span => [span.start, span.end, span.kind])).toEqual([[0, 3, "sampled"], [3, 6, "sampled"], [6, 9, "free"]]);
    expect(preview[3][1]).toMatchObject({ accelerationLimit: [2, 3, 4] });
    expect(preview[0][1]).toMatchObject({ curve: [{ tick: 2.5, y: 0.5 }, { tick: 3.5, y: 0 }] });

    const handoff = read(pick(legacy, "v4-handoffs").text);
    expect(handoff.lanes.pitch).toEqual([
        { start: 0, end: 7, quantity: "normalG", value: 2.5 },
        { start: 7, end: 12, quantity: "pitchRadPerMeter", value: -0 },
        { start: 12, end: 19, quantity: "normalG", value: -1 },
    ]);

    const short = read(pick(shaped, "refused").text);
    expect(short.trajectory.header.endTick).toBe(2);
    expect(short.lanes.pitch).toEqual([
        { start: 0, end: 2, quantity: "normalG", value: 1 },
        { start: 2, end: 3, quantity: "normalG", values: [-49.5], transition: true },
        { start: 3, end: 8, quantity: "normalG", value: -100 },
    ]);
    expect(projectLanes(short.lanes)[0].map(span => span.kind)).toEqual(["hold", "transition", "hold"]);
    const reference = short.observe(-0);
    expect(reference(2)?.speedMps).toBeGreaterThan(0);
    expect(reference(3)).toBeNull();
    expect(reference(1.5)).toBeNull();
    expect(short.observe(1)(2)).toBeNull();
    const stalled = read(pick(legacy, "stalled").text);
    expect(stalled.observe()(0)).toBeNull();
    const invalid = JSON.parse(pick(legacy, "endpoint").text);
    invalid.initial.speed = -5;
    rejects(() => read(JSON.stringify(invalid)), "ride document initial.speed: expected a nonnegative speed");
    invalid.initial.speed = 0;
    invalid.spans[0].target[0].value = -1;
    rejects(() => read(JSON.stringify(invalid)), "ride document spans[0].target[0].value: expected a nonnegative speed");
    expect(() => short.observe(Infinity)).toThrow("offset: expected finite meters");

    const bent = read(bend);
    analyticOffset(bent);
    const launch = read(JSON.stringify({ ...bendDocument, initial: { ...bendDocument.initial, speed: 0 } }));
    const station = 0.001; // 20 m/s² from rest for 10 ms, not the rounded tick distance
    expect(launch.observe(station)(0)?.speedMps).toBe(0);
    expect(launch.observe(-station)(1)).toBeNull();
    for (const ride of [seams, handoff, short, stalled, bent, launch]) ride.dispose();
}

function compareLanes(ride: SolvedRide, pin: MotionPin) {
    const document = JSON.parse(pin.text);
    const expected: SolvedRide["lanes"] | undefined = pin.lanes ?? (ride.version === 6 ? document.lanes : undefined);
    for (const [lane, key] of (["pitch", "yaw", "roll", "speed"] as const).entries()) {
        const label = `${pin.name} ${key}`;
        const regions = ride.lanes[key];
        if (expected) {
            expect(regions, label).toHaveLength(expected[key].length);
            for (const [i, region] of expected[key].entries()) {
                // v5 pins captured rounded JS evaluation; v6 carries the raw authored samples.
                expect(regions[i], `${label} region ${i}`).toEqual({ ...region,
                    ...(ride.version === 5 && "values" in region ? { values: region.values.map(v => expect.closeTo(v, 12)) } : {}),
                });
            }
        } else {
            // Legacy pins capture tick-center samples, independent of the region representation.
            const samples = regions.flatMap(region => Array.from({ length: region.end - region.start }, (_, i) => {
                const tick = region.start + i;
                if (region.quantity === "free") return { tick, tuple: [region.quantity] };
                const value = "values" in region ? region.values[i] : region.value;
                const tuple = [region.quantity, value === 0 ? 0 : value];
                if ("accelerationLimit" in region) {
                    const limit = region.accelerationLimit;
                    tuple.push(typeof limit === "number" ? limit : limit[i]);
                }
                return { tick, tuple };
            }));
            expect(samples, label).toEqual(pin.samples!.map((row, tick) => ({ tick,
                tuple: row[lane].map(value => typeof value === "number" ? expect.closeTo(value, 12) : value),
            })));
        }
    }
}

function compareObservations(ride: SolvedRide, pin: MotionPin) {
    const { observations } = release.find(p => p.version === ride.version && p.name === pin.name)!;
    const read = ride.observe();
    const series = observationSeries(read);
    for (const { tick, value } of observations) {
        const actual = read(tick);
        const where = `v${ride.version} ${pin.name} observation tick ${tick}`;
        if (value === null) expect(actual, where).toBeNull();
        else expect(actual, where).toEqual(Object.fromEntries(Object.entries(value).map(([key, value]) =>
            [key, value === 0 ? value : expect.closeTo(value, 10)])));
        expect(series.roll.valueAt(tick), where).toBe(actual?.rollRadPerSecond ?? null);
    }
}

function compareDisplaced(ride: SolvedRide, pin: MotionPin) {
    // Locate each query on the captured prefix, independently of the viewer.
    // The analytic bend checks the displaced loads and rates.
    const { count } = pin.header;
    const rows = pin.rows.slice();
    const ref = release.find(p => p.version === ride.version && p.name === pin.name)!;
    for (const [i, value] of ref.execution ?? ref.policy) rows[i] = Number(value);
    const lane = (tick: number, lane: number) => rows[tick * TICK_FLOATS + lane];
    // A constant drive travels v/100 per tick. In particular 8/100
    // reaches the -0.08 boundary even though its packed value falls short.
    const { initial, energy } = JSON.parse(pin.text);
    const cruise = energy?.kind === "driven" && energy.accel === 0;
    const distances = Array.from({ length: count }, (_, tick) => cruise
        ? tick * initial.speed / 100 : lane(tick, TICK_LANES.distance));
    const speeds = Array.from({ length: count }, (_, tick) => lane(tick, TICK_LANES.speed));
    const forward = speeds.every((speed, tick) => speed >= 0 && (tick === 0 || distances[tick] >= distances[tick - 1]));
    const unavailable = new Set(distances.filter((d, tick) => speeds[tick] === 0 || d === distances[tick - 1]));
    for (const offset of [0.05, -0.08]) {
        const label = `v${ride.version} ${pin.name} offset ${offset}`;
        if (count > 1 && !forward) {
            rejects(() => ride.observe(offset),
                "nonzero offset requires a forward traversal (nonnegative speed and nondecreasing distance)", label);
            continue;
        }
        const read = ride.observe(offset);
        const series = observationSeries(read);
        for (let tick = -1; tick <= count; tick++) {
            const station = distances[tick] + offset;
            const covered = count > 1 && station >= distances[0] && station <= distances[count - 1] && !unavailable.has(station);
            const actual = read(tick);
            if (covered !== (actual !== null)) {
                throw new Error(`${label} tick ${tick}: expected ${covered ? "realized, got unavailable" : "unavailable, got realized"}`);
            }
            if (actual) {
                expect(actual.speedMps, `${label} tick ${tick} current speed`).toBe(speeds[tick]);
                expect(Object.values(actual).every(Number.isFinite), `${label} tick ${tick} finite reading`).toBe(true);
            }
            expect(series.roll.valueAt(tick), `${label} tick ${tick} roll series`).toBe(actual?.rollRadPerSecond ?? null);
        }
    }
}

test("release reader: v1–v6 exact streams, lanes, observations, diagnostics and ownership", () => {
    const module = new WebAssembly.Module(readFileSync(viewerArtifact));
    expect(WebAssembly.Module.imports(module)).toEqual([]);
    const memory = new WebAssembly.Instance(module).exports.memory as WebAssembly.Memory;
    expect(memory.buffer).toBeInstanceOf(ArrayBuffer);
    const read = createSavedRideReader(module), other = createSavedRideReader(module);
    focused(read);
    for (const pin of [...legacy, ...shaped, ...sampled]) {
        // The edited v5 oracle expects ops to have been applied to its input.
        if (pin.name === "edited") continue;
        if (pin.openError || pin.resolutionError) {
            rejects(() => read(pin.text), pin.openError ?? pin.resolutionError!, pin.name);
        } else if (pin.rows) {
            const ride = read(pin.text);
            verify(ride, pin);
            compareLanes(ride, pin);
            compareObservations(ride, pin);
            compareDisplaced(ride, pin);
            ride.dispose();
        }
    }
    const complete = pick(legacy, "endpoint"), seams = pick(sampled, "seams");
    const retained = read(complete.text), separate = other(seams.text);
    const prepared = retained.observe(-0.08);
    const expected = prepared(1);
    expect(expected?.speedMps).toBeGreaterThan(0);
    // The input alone exceeds the fresh instance's memory, forcing growth.
    const grown = read(" ".repeat(memory.buffer.byteLength * 2) + seams.text);
    verify(grown, seams);
    grown.dispose();
    rejects(() => read("{"), "ride document JSON: malformed JSON text");
    rejects(() => read('{"\\uD800":1,"\\uD800":2}'), "ride document root.\uD800: duplicate JSON member");
    rejects(() => read('{"version":1,"version":6}'), "ride document root.version: duplicate JSON member");
    const compact = JSON.parse(pick(shaped, "driven").text);
    compact.initial.speed = 0;
    compact.length = 2_472_960;
    rejects(() => read(JSON.stringify(compact)), "ride intents: cannot materialize 2472960 ticks");
    const recovered = read(seams.text);
    verify(recovered, seams);
    verify(retained, complete);
    verify(separate, seams);
    recovered.trajectory.ticks.fill(0);
    recovered.path!.path.poses.fill(0);
    verify(separate, seams);
    const last = read(seams.text);
    verify(last, seams);
    retained.trajectory.ticks.fill(0);
    expect(retained.observe(-0.08)(1)).toEqual(expected);
    retained.dispose();
    retained.dispose();
    expect(() => retained.observe()).toThrow("saved-ride publication is disposed");
    expect(prepared(1)).toEqual(expected);
    compareLanes(retained, complete);
    compareObservations(separate, seams);
    compareObservations(last, seams);
    for (const ride of [separate, last, recovered]) ride.dispose();
}, 60_000);
