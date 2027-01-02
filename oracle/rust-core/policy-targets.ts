import { bloodTrace } from "../../tests/resolved-march/blood";
import type { Intent, State } from "../../src/trajectory/motion-types";
import { TICK_BYTES, TICK_LANES, type RideConstants } from "../../src/trajectory/trajectory";

export const targets = ["native", "wasm"] as const;
type Target = typeof targets[number];

function header(initial: State, rate: number, c: RideConstants) {
    return [rate, c.g, c.heartToCom, c.heartToRail ?? 0, c.friction, c.drag, c.mass,
        ...initial.position, ...initial.rotation, initial.speed, initial.distance];
}

function intentWords(intents: readonly Intent[]) {
    return intents.flatMap(({ shape, energy }) => {
        const vector = shape.kind === "rates" ? [0, ...shape.omega] : shape.kind === "geometry"
            ? [1, ...shape.radiansPerMeter] : [2, shape.normal, shape.lateral, shape.roll];
        return [...vector, ...(energy.kind === "free" ? [0, 0, 0] : [1, energy.target, energy.accel])];
    });
}

export async function loadPublication(target: Target) {
    const blood = await bloodTrace(target, "publicationTrace");
    return (id: string, initial: State, intents: readonly Intent[], rate: number, c: RideConstants) => {
        const capacity = (intents.length + 1) * TICK_BYTES;
        const source = Float64Array.from([...header(initial, rate, c), Number(c.heartToRail !== undefined), capacity,
            ...intentWords(intents)]);
        const metadata = 18 + 2 * Object.keys(TICK_LANES).length;
        const output = new Float64Array(metadata + capacity / Float64Array.BYTES_PER_ELEMENT);
        const rows = new Uint32Array(output.buffer, metadata * Float64Array.BYTES_PER_ELEMENT);
        // Detect any write outside the published prefix, even a zero fill.
        rows.fill(0xffffffff);
        const message = new Uint8Array(256);
        const trace = new Float64Array(Math.max(257, metadata + rows.length));
        const length = blood(source, trace);
        if (length) {
            output[0] = trace[0];
            message.set(trace.subarray(1, length + 1));
        } else {
            output.set(trace.subarray(0, metadata));
            rows.set(trace.subarray(metadata, metadata + rows.length));
        }
        return { metadata: output.subarray(0, metadata), rows, diagnostic: decodeMessage(id, length, message) };
    };
}

function decodeMessage(id: string, length: number, message: Uint8Array) {
    if (!Number.isInteger(length) || length < 0 || length > message.length) throw new Error(`${id} invalid diagnostic length ${length}`);
    return length ? new TextDecoder("utf-8", { fatal: true }).decode(message.subarray(0, length)) : undefined;
}
