import { test } from "bun:test";
import { bloodTrace, targets } from "./blood";

test("resolved holds meet closed forms and agree across release targets", async () => {
    // Nine binary64 lanes per row, including each initial state.
    const rows = 4 * 129 + 2 * 201 + 401 + 801;
    let reference = new Float64Array(0);
    for (const target of targets) {
        const run = await bloodTrace(target);
        const result = new Float64Array(9 * rows).fill(NaN);
        const code = run(reference, result);
        if (code) {
            const kind = code >= 100000 ? "target parity" : "closed form";
            const fixture = Math.floor(code / 10000) % 10;
            const tick = Math.floor(code / 10) % 1000;
            const lane = ["position.x", "position.y", "position.z", "rotation.x", "rotation.y", "rotation.z", "rotation.w", "speed", "distance"][code % 10];
            throw new Error(`${target} ${kind}: fixture ${fixture} tick ${tick} ${lane}`);
        }
        reference = result;
    }
}, 30_000);
