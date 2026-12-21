import { test } from "bun:test";
import assert from "node:assert/strict";
import { compareExecution } from "./motion-execution-target";
import { withMutation } from "./motion-mutation";
import { buildNative, buildWasm, runNative, type Target } from "./motion-target";

test("a changed execution word identifies the target, stream and first bad tick", () =>
    withMutation("execution.rs", "*slot = Row::pack(state, self.inputs[tick.saturating_sub(1)]);",
        // Neither integration nor path publication reads the reserved lane.
        `*slot = Row::pack(state, self.inputs[tick.saturating_sub(1)]);
        if tick == 1 { slot.reserved[0] = 1.0; }`, async scratch => {
            const binary = buildNative(scratch, true);
            const native: Target = (id, source, edits) => runNative(binary, id, source, edits);
            for (const [target, run] of [["native", native], ["wasm", await buildWasm(scratch)]] as const) {
                assert.throws(() => compareExecution(run, target, "precision"), {
                    message: `${target} precision: execution stream: tick 1 float 14: expected 0000000000000000, got 3ff0000000000000`,
                });
            }
        }), 30_000);
