import { test } from "bun:test";
import assert from "node:assert/strict";
import { TICK_BYTES, TICK_LANES } from "../../src/trajectory/trajectory";
import { bloodTrace, targets } from "./blood";

const constants = { g: 10, heartToCom: 0, mass: 500, friction: 0, drag: 0 };
const initial = (speed: number) => ({ position: [1, 2, 3], rotation: [0, 0, 0, 1], speed });
const e = 2 ** -36;
const shaped = { kex: 1, version: 5, initial: initial(0), constants, length: 6, energy: { kind: "free" },
    initialLanes: { pitch: { quantity: "normalG", value: 1 }, yaw: { quantity: "lateralG", value: 0 },
        roll: { quantity: "rollRadPerSecond", value: 0 } },
    transitions: [{ lane: "pitch", quantity: "normalG", start: 1, end: 5, to: 1 + 8*e,
        shape: { id: "linear", params: null } }] };
const region = (start: number, quantity: string, ...values: number[]) =>
    ({ start, end: start + values.length, quantity, values });

// Two driven holds brake to rest. Force control then requires at least 5 m/s.
// Distinct binary64 samples beyond that stop must still be addressable.
function brake(v = 100) {
    return { version: 6, length: 5, initial: initial(v), constants, lanes: {
        pitch: [region(0, "pitchRadPerSecond", 0, 0), region(2, "normalG", 1, 1 + e, 1 - e)],
        yaw: [region(0, "yawRadPerSecond", 0, 0), region(2, "lateralG", 0, -2 - e, 2 + e)],
        roll: [region(0, "rollRadPerSecond", 10 + e, 10 - e, 0, 3 + e, -3 - e)],
        speed: [{ ...region(0, "speedMps", v, 0), accelerationLimit: 100 * v },
            { ...region(2, "speedMps", 4, 4 + e, 4 - e), accelerationLimit: [5, 5 - e, 5 + e] }],
    } };
}

for (const target of targets) {
    test(`${target}: Blood tick offsets and stride match the reader schema`, async () => {
        const layout = await bloodTrace(target, "tickLayout");
        const offsets = Object.values(TICK_LANES).map(k => k * Float32Array.BYTES_PER_ELEMENT);
        const mismatch = layout(Float64Array.of(...offsets, TICK_BYTES), new Float64Array(0));
        assert.equal(mismatch, 0, `mismatched ${[...Object.keys(TICK_LANES), "stride"][mismatch - 1]}`);
    });
    const trace = await bloodTrace(target, "rideTrace");
    function run(doc: string, ops = "") {
        const bytes = new TextEncoder().encode(doc);
        const input = Float64Array.of(bytes.length, ...bytes, ...new TextEncoder().encode(ops));
        const out = new Float64Array(4096);
        return Array.from(out.subarray(0, trace(input, out)));
    }
    const text = (doc: string, ops?: string) => String.fromCharCode(...run(doc, ops));

    test(`${target}: translating a ride leaves every local row and the refusal unchanged`, () => {
        const ride = brake();
        const reference = run(JSON.stringify(ride));
        assert.deepEqual(reference.slice(0, 4), [5, 3, 2, 1]);
        ride.initial.position = [2e6, -2e6, 1e16];
        assert.deepEqual(run(JSON.stringify(ride)), reference);
    });

    test(`${target}: saved straight drive uses the normalized frame before packing`, () => {
        for (const [rotation, direction] of [
            [[0, 1, 0, 0], [0, 0, 1]],
            [[0, 1.00009, 0, 0], [0, 0, 1]],
            [[0.50004, 0.50004, 0.50004, 0.50004], [-1, 0, 0]],
        ]) {
            const rows = run(JSON.stringify({ version: 6, length: 1, constants,
                initial: { position: [0, 0, 0], rotation, speed: 6 }, lanes: {
                    pitch: [region(0, "pitchRadPerSecond", 0)], yaw: [region(0, "yawRadPerSecond", 0)],
                    roll: [region(0, "rollRadPerSecond", 0)],
                    speed: [{ ...region(0, "speedMps", 6), accelerationLimit: 1 }],
                } }));
            assert.deepEqual(rows.slice(0, 3), [1, 2, -1]);
            const expected = direction.map(x => 0.06*x);
            assert.deepEqual(rows.slice(-3), expected);
            assert.deepEqual(rows.slice(26, 29), expected.map(Math.fround));
        }
    });

    test(`${target}: entry force resolution uses the normalized frame`, () => {
        // World up is local X. At v=g, one normal g and zero lateral g require pitch=yaw=1.
        const rotation = [0.50004, 0.50004, 0.50004, 0.50004];
        const rows = run(JSON.stringify({ ...shaped, initial: { ...initial(10), rotation } }));
        const first = 4 + 6*shaped.length;
        assert.deepEqual(rows.slice(first + 10, first + 12), [1, 1]);
    });

    test(`${target}: first document fault follows validation order, not JSON key order`, () => {
        const badSpan = { start: 1, end: 0, definition: "?", parameters: {} };
        const common = { initial: initial(8), constants, energy: null };
        for (const version of [1, 2]) {
            const spans = [{ start: 0, end: 1, normal: [], lateral: [], roll: [], target: [], accel: [] }];
            assert.equal(text(JSON.stringify({ version, initial: initial(8), constants, spans,
                targetTransitions: version === 2 ? null : undefined })), "ride document spans[0].normal: expected at least one key");
        }
        assert.equal(text(JSON.stringify({ ...common, version: 3, span: badSpan })), "ride document span.definition: expected body-rates");
        assert.equal(text(JSON.stringify({ ...common, version: 4, spans: [badSpan] })), "ride document spans[0].start: expected 0");
        assert.equal(text(JSON.stringify({ ...shaped, energy: null, transitions: [...shaped.transitions, ...shaped.transitions] })),
            "ride document transitions[1].start: overlapping transitions in the same lane");
        const ride = brake();
        const faults = [
            ["kex", 2, "kex: unsupported file revision; expected 1"],
            ["initial", { ...ride.initial, rotation: [0, 0, 0, 0] }, "initial.rotation: expected a unit quaternion"],
            ["constants", { ...constants, mass: 0 }, "constants.mass: expected a positive number"],
            ["length", 0, "length: expected a positive tick length"],
            ["lanes", { ...ride.lanes, pitch: [region(1, "pitchRadPerSecond", 0)], yaw: [] },
                "lanes.pitch[0].start: expected contiguous coverage starting at tick 0"],
        ] as const;
        const bad: Record<string, unknown> = Object.fromEntries(Object.entries(ride).reverse());
        for (const [key, value, reason] of faults.toReversed()) {
            bad[key] = value;
            assert.equal(text(JSON.stringify(bad)),
                `ride document ${reason}`);
        }
    });

    test(`${target}: keyed ticks and shaped midpoints retain distinct sub-Float32 ramps after immediate refusal`, () => {
        const key = (value: number, tick = 0) => ({ tick, value, ease: "linear" });
        const spans = [{ start: 0, end: 6, normal: [key(1), key(1 + 8*e, 4)], lateral: [key(0)],
            roll: [key(0)], target: [key(7 + e)], accel: [key(2 - e)] }];
        for (const version of [1, 2, 5]) {
            const doc = version === 5 ? shaped : { version, initial: initial(0), constants, spans,
                targetTransitions: version === 2 ? [] : undefined };
            const rows = run(JSON.stringify(doc));
            assert.deepEqual(rows.slice(0, 4), [6, 1, 0, 0], `v${version}`);
            const ramp = version === 5 ? [0, 1, 3, 5, 7, 8] : [0, 2, 4, 6, 8, 8];
            ramp.forEach((n, t) => assert.deepEqual(rows.slice(4 + 6*t, 10 + 6*t),
                [1, 1 + n*e, 0, 0, ...(version === 5 ? [0, -1] : [7 + e, 2 - e])], `v${version} tick ${t}`));
        }
    });

    test(`${target}: constant spans preserve units and binary64 controls on either side of a handoff`, () => {
        const base = { initial: initial(8), constants, energy: { kind: "driven", target: 8, accel: 2 + e } };
        const span = { start: 0, end: 4, definition: "body-rates",
            parameters: { pitchRadPerSecond: 1 + e, yawRadPerSecond: -2 - e, rollRadPerSecond: 3 - e } };
        const spans = [{ start: 0, end: 2, definition: "forces",
            parameters: { normalG: 1 + e, lateralG: -2 - e, rollRadPerSecond: 3 - e } },
            { start: 2, end: 4, definition: "geometry",
                parameters: { pitchRadPerMeter: 1 + e, yawRadPerMeter: -2 - e, rollRadPerMeter: 3 - e } }];
        for (const doc of [{ ...base, version: 3, span }, { ...base, version: 4, spans }]) {
            const rows = run(JSON.stringify(doc));
            assert.deepEqual(rows.slice(0, 4), [4, 5, -1, 1]);
            for (let t = 0; t < 4; t++) assert.deepEqual(rows.slice(4 + 6*t, 10 + 6*t),
                [doc.version === 3 ? 0 : t < 2 ? 1 : 2, 1 + e, -2 - e, 3 - e, 8, 2 + e], `v${doc.version} tick ${t}`);
        }
    });

    test(`${target}: every intent retains its region's binary64 sample across refusal`, () => {
        const ride = brake();
        const wire = JSON.stringify(ride).replace('"values":[0,-2', '"values":[-0,-2');
        const rows = run(wire);
        assert.deepEqual(rows.slice(0, 4), [5, 3, 2, 1]);
        const { pitch, yaw, roll, speed } = JSON.parse(wire).lanes as typeof ride.lanes;
        const flatten = (lane: typeof pitch) => lane.flatMap(r => r.values);
        const limits = speed.flatMap(({ values, accelerationLimit: a }) => typeof a === "number" ? values.map(() => a) : a);
        for (let t = 0; t < ride.length; t++) {
            assert.deepEqual(rows.slice(4 + 6*t, 10 + 6*t), [Number(t >= 2),
                ...[pitch, yaw, roll, speed].map(lane => flatten(lane)[t]), limits[t]], `tick ${t}`);
        }
    });

    test(`${target}: local roll leaves travel straight through packed ticks and half-meter poses`, () => {
        const rows = run(JSON.stringify(brake()));
        // At 100 Hz the holds travel 1 and 0.5 m. Roll about -Z leaves
        // forward fixed. The interior knot bisects the first rotation.
        const ticks = rows.slice(34, 82), poses = rows.slice(82, -3);
        assert.equal(poses.length, 4 * 8);
        function frame(row: number[], distance: number, angle: number) {
            assert.deepEqual(row.slice(0, 4), [0, 0, 0 - distance, 0]);
            // Unit components: endpoint rounding <= 2^-25. Midpoint is
            // normalized endpoint sum (norm > 1.99), then rounded again.
            const q = [0, 0, -Math.sin(angle/2), Math.cos(angle/2)];
            q.forEach((x, i) => assert(Math.abs(row[4+i] - x) <= 3 * 2 ** -25, `s=${distance} q[${i}]`));
        }
        const a = (10 + 2 ** -36) / 100;
        [0, 1, 1.5].forEach((s, i) => {
            const row = ticks.slice(16*i, 16*i+16);
            frame(row, s, [0, a, 0.2][i]);
            assert.deepEqual(row.slice(8), [i === 2 ? 0 : 100, s, 0, 0, 10, i === 2 ? -10000 : 0, 0, 0]);
        });
        [0, a/2, a, 0.2].forEach((angle, i) => frame(poses.slice(i*8), i/2, angle));
    });

    test(`${target}: capacity errors take precedence over physical refusal`, () => {
        const ride = brake(2 ** 29);
        // One more authored tick page than the accepted prefix requires.
        ride.length = 1024;
        for (const lane of Object.values(ride.lanes)) {
            const last = lane.at(-1)!;
            last.values.push(...Array(ride.length - last.end).fill(0));
            last.end = ride.length;
        }
        ride.lanes.speed[1].accelerationLimit = 5;
        // First two holds travel 1.5 v / 100. Reserve two pose banks in
        // 1024-row pages, two tick pages and the fixed execution header.
        const travel = Math.fround(1.5 * ride.initial.speed / 100);
        const pages = Math.ceil((2 * travel + 2) / 1024);
        const bytes = 1049152 + 16 + 2 * (72 + 1024 * 108) + pages * 1024 * 64;
        assert.equal(text(JSON.stringify(ride)), `ride capacity: ${bytes} bytes exceeds the kernel's 268435456`);
        const huge = { ...shaped, length: 2472960 };
        assert.equal(text(JSON.stringify(huge)), "ride intents: cannot materialize 2472960 ticks");
    });

    test(`${target}: replaying serialized inverse restores document and motion after dependent edits`, () => {
        const original = JSON.stringify({ ...shaped, initial: { ...initial(0), rotation: [0, 1.00009, 0, 0] } }).replace('"speed":0', '"speed":-0');
        const p = ["initial", "speed"];
        const ops = '[{"p":["initial","speed"],"od":-0,"oi":2},{"p":["initial","speed"],"od":2,"oi":8}]';
        const apply = (ride: string, batch: string) => {
            const result = text(ride, batch);
            const end = result.indexOf("\n");
            assert(end > 0, result);
            return [result.slice(0, end), result.slice(end + 1)];
        };
        const [inverse, edited] = apply(original, ops);
        assert.deepEqual(JSON.parse(inverse), [{ p, od: 8, oi: 2 }, { p, od: 2, oi: -0 }]);
        assert.equal(JSON.parse(edited).initial.speed, 8);
        assert.deepEqual(JSON.parse(edited).initial.rotation, JSON.parse(original).initial.rotation);
        assert.deepEqual(run(edited).slice(0, 4), [6, 7, -1, 1]);
        const [redo, restored] = apply(edited, inverse);
        assert.deepEqual(JSON.parse(redo), JSON.parse(ops));
        assert.deepEqual(JSON.parse(restored), JSON.parse(original));
        assert.deepEqual(run(restored), run(original));
    });
}
