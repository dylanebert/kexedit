import { test } from "bun:test";
import assert from "node:assert/strict";
import { TICK_BYTES } from "../../src/trajectory/trajectory";
import { buildPublicationExample } from "./publication-native";
import { loadPolicyTransfers, targets } from "./policy-targets";

interface Case { id: string; input: string; diagnostic: string }
const cases: Case[] = (await Bun.file(`${import.meta.dir}/publication-validation-reference.jsonl`).text())
    .trim().split("\n").map(line => JSON.parse(line));
let binary: string | undefined;
let wasm: ReturnType<typeof loadPolicyTransfers<"validatePackedFixture">> | undefined;

const validators = new Map<string, Promise<ReturnTypeOfTrace>>();
type ReturnTypeOfTrace = (source: Float64Array, output: Float64Array) => number;

async function validate(target: typeof targets[number], input: string) {
    if (process.env.KEXEDIT_BLOOD === "1") {
        if (!validators.has(target)) validators.set(target, (await import("../../tests/resolved-march/blood")).bloodTrace(target, "validateTrace"));
        const [version, count, rate, end, g, com, mass, rail, friction, drag, ...words] = input.split(" ");
        const split = (n: string) => [Number(BigInt(n) >> 32n), Number(BigInt(n) & 0xffffffffn)];
        const source = Float64Array.from([target === "wasm" || ["ia32", "arm"].includes(process.arch) ? 32 : 64,
            +version, ...split(count), +rate, ...split(end), +g, +com, +mass, Number(rail !== "absent"), +rail,
            +friction, +drag, ...words.map(Number)]);
        const out = new Float64Array(257);
        const length = (await validators.get(target)!)(source, out);
        return String.fromCharCode(...out.subarray(1, length + 1));
    }
    if (target === "native") {
        binary ??= buildPublicationExample("validate_prefix", process.env.KEXEDIT_VALIDATE_NATIVE_BINARY);
        const result = Bun.spawnSync([binary], { stdin: Buffer.from(input), stderr: "inherit" });
        assert.equal(result.exitCode, 0, "native validation producer exit code");
        return result.stdout.toString().trimEnd();
    }
    const { validatePackedFixture } = await (wasm ??= loadPolicyTransfers("wasm", ["validatePackedFixture"], { offline: true }));
    const text = new TextEncoder().encode(input);
    const source = new Float64Array(Math.ceil(text.length / 8));
    new Uint8Array(source.buffer).set(text);
    const message = new Uint8Array(256);
    const bytes = validatePackedFixture(source, text.length, new Float64Array(0), message);
    return new TextDecoder().decode(message.subarray(0, bytes));
}

for (const target of targets) {
    for (const { id, input, diagnostic } of cases) {
        test(`${target} validation ${id}`, async () => assert.equal(await validate(target, input), diagnostic, `${target} ${id}`), 20_000);
    }

    // Target storage bounds, not JS reader expectations. Only send the header.
    const pointerBits = target === "wasm" || ["ia32", "arm"].includes(process.arch) ? 32n : 64n;
    const maxSlice = ((1n << (pointerBits - 1n)) - 1n) / BigInt(TICK_BYTES);
    const maxProduct = ((1n << pointerBits) - 1n) / BigInt(TICK_BYTES);
    for (const [id, count, diagnostic] of [
        ["byte range exact fit", maxSlice,
            `trajectory ticks: expected ${maxSlice * BigInt(TICK_BYTES / 4)} floats for count ${maxSlice}, got 0`],
        ["byte range one over", maxSlice + 1n, `trajectory ticks: count ${maxSlice + 1n} exceeds addressable storage`],
        ["byte multiplication overflow", maxProduct + 1n, `trajectory ticks: count ${maxProduct + 1n} exceeds addressable storage`],
    ] as const) {
        test(`${target} validation ${id}`, async () =>
            assert.equal(await validate(target, `1 ${count} 100 ${count - 1n} 10 -1 500 absent 0 0`), diagnostic, `${target} ${id}`));
    }
}
