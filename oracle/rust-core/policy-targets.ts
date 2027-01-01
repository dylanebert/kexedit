import { bloodTrace } from "../../tests/resolved-march/blood";
import type { Intent, Refusal, State } from "../../src/trajectory/motion-types";
import { TICK_BYTES, TICK_LANES, type RideConstants } from "../../src/trajectory/trajectory";
import type { Trace } from "../../tests/driven-policy/cases";

export const targets = ["native", "wasm"] as const;
type Target = typeof targets[number];
export type PolicyTrace = Trace & { verdict: "complete" | "stalled" | "unsatisfiable" | "evaluation-error" };

function header(initial: State, rate: number, c: RideConstants) {
    return [rate, c.g, c.heartToCom, c.heartToRail ?? 0, c.friction, c.drag, c.mass,
        ...initial.position, ...initial.rotation, initial.speed, initial.distance];
}

export async function loadPolicy(target: Target) {
    const blood = await bloodTrace(target, "policyTrace");
    return (id: string, initial: State, intents: readonly Intent[], rate: number, c: RideConstants): PolicyTrace => {
        const source = Float64Array.from([...header(initial, rate, c), ...intentWords(intents)]);
        const output = new Float64Array(14 + intents.length * 13);
        const tag = blood(source, output);
        const diagnostics = [undefined, "geometry: only driven forward cruise is supported", "forces: nonfinite angular rate"];
        if (tag >= diagnostics.length) throw new Error(`${id} unknown evaluation tag ${tag}`);
        return decodeTrace(id, intents.length, output, diagnostics[tag]);
    };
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

function decodeTrace(id: string, length: number, output: Float64Array, diagnostic?: string): PolicyTrace {
    const [count, stop, tick, need, have] = output;
    if (!Number.isInteger(count) || count < 0 || count > length) throw new Error(`${id} invalid accepted count ${count}`);
    const state = (i: number): State => ({ position: [output[i], output[i + 1], output[i + 2]],
        rotation: [output[i + 3], output[i + 4], output[i + 5], output[i + 6]], speed: output[i + 7], distance: output[i + 8] });
    const states = [state(5)], inputs = [];
    for (let i = 14; i < 14 + count * 13; i += 13) {
        inputs.push({ omega: [output[i], output[i + 1], output[i + 2]] as const, a: output[i + 3] });
        states.push(state(i + 4));
    }
    const base = { states, inputs, diagnostic };
    if (stop === 0) return { ...base, verdict: "complete" };
    if (stop === 5) return { ...base, verdict: "evaluation-error" };
    if (stop === 1) return { ...base, verdict: "stalled", refusal: { lane: "energy", reason: "stalled", tick, need, have } };
    if (stop !== 2) throw new Error(`${id} unknown stop tag ${stop}`);
    const refusal: Refusal = { lane: "forces", quantity: "speed magnitude", reason: "unsatisfiable", tick, need, have };
    return { ...base, refusal, verdict: "unsatisfiable" };
}
