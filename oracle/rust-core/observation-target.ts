import { bloodTrace } from "../../tests/resolved-march/blood";
import { TICK_FLOATS } from "../../src/trajectory/trajectory";
import { check } from "./compare";
import { loadPolicyTransfers, targets as observationTargets } from "./policy-targets";

export { observationTargets };

type Word = number | string;
type Prefix = {
    header: { endReason: string; endTick: number; count: number; rate: number; constants: { g: number } };
    ticks: number[];
};
export type ResultRow = number[] | string;
export const mutant = process.env.KEXEDIT_OBSERVATION_MUTANT;
const producers = new Map<typeof observationTargets[number], ReturnType<typeof loadPolicyTransfers<"observationQuery">>>();
const traces = new Map<typeof observationTargets[number], ReturnType<typeof bloodTrace>>();

export async function queryRelease(target: typeof observationTargets[number], id: string, pin: Prefix,
    queries: Word[][], displaced: boolean): Promise<ResultRow[]> {
    const { header: { count, endReason, endTick, rate, constants: { g } }, ticks } = pin;
    const reason = ["complete", "stalled", "unsatisfiable"].indexOf(endReason);
    check(id, "packed word count", ticks.length, count * TICK_FLOATS);
    const header = [count, reason, g, rate, Number(displaced)];
    const words = queries.flat().map(Number);
    const output = new Float64Array(3 + 7 * queries.length + (displaced ? 0 : 16)).fill(NaN);
    const message = new Uint8Array(128 * queries.length);
    if (process.env.KEXEDIT_BLOOD === "1" && !mutant) {
        if (!traces.has(target)) traces.set(target, bloodTrace(target, "observationTrace"));
        const trace = await traces.get(target)!;
        const result = new Float64Array(output.length + message.length).fill(NaN);
        check(id, "output words", trace(Float64Array.from([...header, ...ticks, ...words]), result), output.length);
        output.set(result.subarray(0, output.length));
        for (let i = 0; i < queries.length; i++) {
            const start = output.length + 128 * i + 1;
            if (output[3 + i * 7] < 0) message.set(result.subarray(start, start - output[3 + i * 7]), 128 * i);
        }
    } else {
        if (!producers.has(target)) producers.set(target, loadPolicyTransfers(target, ["observationQuery"], { mutant, offline: true }));
        const { observationQuery } = await producers.get(target)!;
        const queryStart = header.length + ticks.length / 2;
        const input = new Float64Array(queryStart + words.length);
        input.set(header);
        new Float32Array(input.buffer, header.length * 8, ticks.length).set(ticks);
        input.set(words, queryStart);
        check(id, "output words", observationQuery(input, queries.length, output, message), output.length);
    }
    check(id, "source verdict and prefix after queries", Array.from(output.subarray(0, 3)), [count, reason, endTick]);
    const decoder = new TextDecoder("utf-8", { fatal: true });
    const rows: ResultRow[] = queries.map(([tick, offset], i) => {
        const start = 3 + i * 7;
        const tag = output[start];
        if (tag === 0) return "null";
        if (tag === 1) return Array.from(output.subarray(start + 1, start + 7));
        if (!Number.isInteger(tag) || tag >= 0 || tag < -128)
            throw new Error(`${id} tick ${tick} offset ${offset}: invalid query tag ${tag}`);
        return `error: ${decoder.decode(message.subarray(i * 128, i * 128 - tag))}`;
    });
    for (let i = 3 + 7 * queries.length; i < output.length; i += 4)
        rows.push(Array.from(output.subarray(i, i + 4)));
    return rows;
}

export function queryExample(binary: string, id: string, words: Word[]): ResultRow[] {
    const native = Bun.spawnSync([binary], { stdin: Buffer.from(words.join(" ")), stderr: "inherit" });
    check(id, "exit", native.exitCode, 0);
    return native.stdout.toString().trim().split("\n").map(line =>
        line === "null" || line.startsWith("error: ") ? line : line.split(" ").map(Number));
}
