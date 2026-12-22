import { beforeAll, expect, test } from "bun:test";
import { check, compare } from "./compare";
import { loadShaped, targets } from "./policy-targets";
import motion from "./shaped-motion-reference.json";
import { shapedCases } from "./shaped-region-cases";
import { compareShaped } from "./shaped-region-comparison";

const suffix = "refused-before-shaped-suffix";
const outcomes: Record<string, unknown> = motion;
check("shaped motion pin", "cases", Object.keys(outcomes).sort(), Object.keys(shapedCases).sort());

for (const target of targets) {
    let run: Awaited<ReturnType<typeof loadShaped>>;
    beforeAll(async () => { run = await loadShaped(target); }, 30_000);

    test(`${target}: driven v5 uses the existing rate intent at transport speed`, () => {
        const base = shapedCases["body-rates-rejected"];
        const doc = { ...base, length: 2, initial: { ...base.initial, speed: 2 },
            energy: { kind: "driven", target: 2, accel: 2 } as const,
            initialLanes: { pitch: { quantity: "pitchRadPerSecond", value: 0.25 },
                yaw: { quantity: "yawRadPerSecond", value: -0.5 },
                roll: { quantity: "rollRadPerSecond", value: 0.125 } } } as const;
        const id = `${target}: driven v5 rates`;
        const { rows, trace } = run(id, doc);
        check(id, "typed pitch", rows.find(row => row.startsWith("region pitch ")), "region pitch 0 2 pitchRadPerSecond hold 0.25");
        check(id, "typed yaw", rows.find(row => row.startsWith("region yaw ")), "region yaw 0 2 yawRadPerSecond hold -0.5");
        check(id, "inputs", trace?.inputs, Array.from({ length: 2 }, () => ({ omega: [0.25, -0.5, 0.125], a: 0 })));
        check(id, "verdict", trace?.verdict, "complete");
        const mixed = run(id, { ...doc, initialLanes: { ...doc.initialLanes, pitch: { quantity: "normalG", value: 1 } } });
        check(id, "mixed refusal", mixed.rows, ["error tick 0: unsupported lane combination (normalG, yawRadPerSecond, rollRadPerSecond, none)"]);
    });

    test(`${target}: shaped speed targets use the driven rate policy and its limit`, () => {
        const base = shapedCases["body-rates-rejected"];
        const doc = { ...base, length: 2, initial: { ...base.initial, speed: 2 },
            energy: { kind: "driven", target: 1, accel: 2 } as const,
            initialLanes: { ...base.initialLanes, roll: { quantity: "rollRadPerSecond", value: 0 },
                speed: { quantity: "speedMps", value: 3 } } as const,
            transitions: [{ lane: "speed", quantity: "speedMps", start: 0, end: 2, to: 1,
                shape: { id: "linear", params: null } }] as const };
        const id = `${target}: driven v5 timed speed`;
        const { rows, trace } = run(id, { ...doc, transitions: [...doc.transitions] });
        check(id, "targets", rows.filter(row => row.startsWith("sample speed ")),
            ["sample speed 0 2.5 2", "sample speed 1 1.5 2"]);
        check(id, "limited drive", trace?.inputs, [{ omega: [0, 0, 0], a: 2 }, { omega: [0, 0, 0], a: -2 }]);
        for (const rejected of [
            { ...doc, energy: { kind: "free" } as const, transitions: [] },
            { ...doc, initialLanes: { ...doc.initialLanes, speed: { quantity: "accelerationMps2", value: 1 } } as const, transitions: [] },
            { ...doc, initialLanes: { ...shapedCases["unsorted-seams"].initialLanes, speed: doc.initialLanes.speed }, transitions: [] },
        ]) {
            const { rows } = run(id, rejected);
            expect(rows[0]).toStartWith("error tick 0: unsupported lane combination");
        }
    });

    test(`${target}: interior perturbation after refusal`, () => {
        const id = `${target} ${suffix}`;
        const doc = shapedCases[suffix];
        const base = run(id, doc);
        compareShaped(target, suffix, base.rows);
        check(id, "refusal.tick", base.trace?.refusal?.tick, 1);
        const changed = run(id, { ...doc, transitions: doc.transitions.map(span => ({
            ...span, shape: { id: "linear", params: null },
        })) });
        check(id, "unchanged trace", changed.trace, base.trace);
        check(id, "changed intent in suffix", changed.rows.find(row => row.startsWith("intent 3 ")),
            "intent 3 forces 3 0 0 driven 4.75 25");
        expect(() => compareShaped(target, suffix, changed.rows))
            .toThrow(`${id} pitch tick 3 sample: expected 'sample pitch 3 2', got 'sample pitch 3 3'`);
    });

    for (const [name, doc] of Object.entries(shapedCases)) test(`${target}: ${name}`, () => {
        const id = `${target} ${name}`;
        const { rows, trace } = run(id, doc);
        compareShaped(target, name, rows);
        if (!trace) {
            check(id, "motion outcome", { error: rows[0].slice("error ".length) }, outcomes[name]);
            return;
        }
        check(id, "motion diagnostic", trace.diagnostic, undefined);
        check(id, "motion outcome", { verdict: trace.verdict, accepted: trace.inputs.length,
            ...(trace.refusal && { refusal: trace.refusal }) }, outcomes[name]);
        check(id, "state count", trace.states.length, trace.inputs.length + 1);
        check(id, "initial state", trace.states[0], { ...doc.initial, distance: 0 });
        if (name === "one-tick-center") {
            // At level entry h=0, the excess 2g of normal load is v * pitch.
            const { a, omega: [pitch, yaw, roll] } = trace.inputs[0];
            compare(id, "tick 0 pitch rate", pitch, { kind: "scalar", value: 2 * 9.81 / 6.7, bound: 2 ** -44 });
            check(id, "tick 0 yaw, roll, acceleration", [yaw, roll, a], [0, 2, 3]);
        }
        if (name === suffix) {
            // One straight tick accepts −25 m/s² before the speed-floor refusal.
            check(id, "accepted input", trace.inputs[0], { omega: [0, 0, 0], a: -25 });
            const state = trace.states[1];
            check(id, "accepted frame and speed", [state.rotation, state.speed], [[0, 0, 0, 1], 4.75]);
            const distance = (5 + 4.75) / 200;
            for (const [field, value, expected] of [["x", state.position[0], 0], ["y", state.position[1], 0],
                ["z", state.position[2], -distance], ["distance", state.distance, distance]] as const) {
                compare(id, `accepted ${field}`, value, { kind: "scalar", value: expected, bound: 2 ** -53 });
            }
        }
    });
}
