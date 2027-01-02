import { test } from "bun:test";
import assert from "node:assert/strict";
import { TICK_BYTES, TICK_LANES } from "../../src/trajectory/trajectory";
import { bloodTrace, targets } from "./blood";

const constants = { g: 10, heartToCom: 0, mass: 500, friction: 0, drag: 0 };
const initial = (speed: number) => ({ position: [1, 2, 3], rotation: [0, 0, 0, 1], speed });
const shaped = { kex: 1, version: 5, initial: initial(0), constants, length: 6, energy: { kind: "free" },
    initialLanes: { pitch: { quantity: "normalG", value: 1 }, yaw: { quantity: "lateralG", value: 0 },
        roll: { quantity: "rollRadPerSecond", value: 0 } },
    transitions: [{ lane: "pitch", quantity: "normalG", start: 1, end: 5, to: 1 + 2 ** -33,
        shape: { id: "linear", params: null } }] };

for (const target of targets) {
    test(`${target}: Blood tick offsets and stride match the reader schema`, async () => {
        const layout = await bloodTrace(target, "tickLayout");
        const offsets = Object.values(TICK_LANES).map(k => k * Float32Array.BYTES_PER_ELEMENT);
        const mismatch = layout(Float64Array.of(...offsets, TICK_BYTES), new Float64Array(0));
        assert.equal(mismatch, 0, `mismatched ${[...Object.keys(TICK_LANES), "stride"][mismatch - 1]}`);
    });
    const trace = await bloodTrace(target, "rideTrace");
    function text(doc: string, ops = "") {
        const bytes = new TextEncoder().encode(doc);
        const input = Float64Array.of(bytes.length, ...bytes, ...new TextEncoder().encode(ops));
        const out = new Float64Array(4096);
        return String.fromCharCode(...out.subarray(0, trace(input, out)));
    }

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
        const bad: Record<string, unknown> = { lanes: { pitch: [{ start: 1, end: 2, quantity: "pitchRadPerSecond", values: [0] }], yaw: [], roll: [], speed: [] },
            length: 2, constants, initial: initial(8), version: 6 };
        for (const [key, value, reason] of [
            ["lanes", bad.lanes, "lanes.pitch[0].start: expected contiguous coverage starting at tick 0"],
            ["length", 0, "length: expected a positive tick length"],
            ["constants", { ...constants, mass: 0 }, "constants.mass: expected a positive number"],
            ["initial", { ...initial(8), rotation: [0, 0, 0, 0] }, "initial.rotation: expected a unit quaternion"],
            ["kex", 2, "kex: unsupported file revision; expected 1"],
        ] as const) {
            bad[key] = value;
            assert.equal(text(JSON.stringify(bad)), `ride document ${reason}`);
        }
    });

    test(`${target}: replaying a serialized inverse restores the authored document after dependent edits`, () => {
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
        const [redo, restored] = apply(edited, inverse);
        assert.deepEqual(JSON.parse(redo), JSON.parse(ops));
        assert.deepEqual(JSON.parse(restored), JSON.parse(original));
    });
}
