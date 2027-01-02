import { beforeAll, test } from "bun:test";
import type { Intent, State } from "../../src/trajectory/motion-types";
import { cases, constants, drive, rate, straight, verify } from "../../tests/driven-policy/cases";
import { check, compare } from "./compare";
import { loadPolicy, targets, type PolicyTrace } from "./policy-targets";

const freeRates = (pitch: number, roll = 0): Intent => ({
    shape: { kind: "rates", omega: [pitch, 0, roll] }, energy: { kind: "free" },
});

function completedStep(id: string, trace: PolicyTrace): State {
    check(id, "verdict", trace.verdict, "complete");
    check(id, "accepted inputs", trace.inputs.length, 1);
    check(id, "state count", trace.states.length, 2);
    return trace.states[1];
}

function verifyCase(id: string, fixture: (typeof cases)[number], trace: PolicyTrace) {
    check(id, "verdict", trace.verdict, fixture.states ? "complete" : "evaluation-error");
    verify(id, fixture, trace);
}

for (const target of targets) {
    // Loading is mandatory for this suite: no default adapter, and no
    // substituting reference output if a target fails to build or load.
    let run: Awaited<ReturnType<typeof loadPolicy>>;
    beforeAll(async () => { run = await loadPolicy(target); }, 30_000);
    test(`${target}: stall decoding preserves negative speed`, () => {
        const id = `${target} signed stall`;
        const trace = run(id, straight(0.75), [freeRates(0)], 1, { ...constants, friction: 0.125 });
        check(id, "verdict", trace.verdict, "stalled");
        check(id, "accepted ticks", trace.inputs.length, 0);
        check(id, "refusal", trace.refusal, { lane: "energy", reason: "stalled", tick: 0, need: 0, have: -0.25 });
    });
    test(`${target}: loss decoding preserves rail offset and drag per mass`, () => {
        const id = `${target} mixed losses`;
        const c = { ...constants, heartToRail: -1, mass: 32, drag: 3, friction: 0.125 };
        const end = completedStep(id, run(id, straight(8), [freeRates(1, 2)], rate, c));
        // At 2 Hz the rail adds 0.5 m along the heart path and 1 m across it.
        // Rolling load is (8 + 8)/8, and drag per meter is (3/32) × 8 × end speed.
        const work = (64 - end.speed ** 2) / 2 - 8 * end.position[1];
        const loss = 2 * Math.hypot(end.distance + 0.5, 1) + 0.75 * end.speed * end.distance;
        compare(id, "specific work", work, { kind: "scalar", value: loss, bound: 1e-10 });
    });
    test(`${target}: overflowing force conversion stops before accepting the tick`, () => {
        const id = `${target} force overflow`;
        const trace = run(id, straight(8), [freeRates(0), {
            shape: { kind: "forces", normal: Number.MAX_VALUE, lateral: 0, roll: 0 }, energy: { kind: "free" },
        }], rate, constants);
        check(id, "verdict", trace.verdict, "evaluation-error");
        check(id, "diagnostic", trace.diagnostic, "forces: nonfinite angular rate");
        check(id, "accepted ticks", trace.inputs.length, 1);
    });
    test(`${target}: force refusal preserves pitch and the first rejected tick`, () => {
        const id = `${target} force refusal`;
        const hold: Intent = { shape: { kind: "forces", normal: 2, lateral: 0, roll: 0 }, energy: drive(4.5) };
        const trace = run(id, straight(5), [hold, hold], rate, constants);
        check(id, "verdict", trace.verdict, "unsatisfiable");
        check(id, "accepted ticks", trace.inputs.length, 1);
        check(id, "state count", trace.states.length, 2);
        // Pitch rate (2g − g)/5 = 1.6 rad/s for half a second.
        compare(id, "pitch pose", trace.states[1].rotation,
            { kind: "quaternion", value: [Math.sin(0.4), 0, 0, Math.cos(0.4)], bound: 1e-9, normalize: false });
        check(id, "refusal", trace.refusal, {
            tick: 1, reason: "unsatisfiable", lane: "forces", quantity: "speed magnitude", need: 5, have: 4.5,
        });
    });
    test(`${target}: banked force fields decode to distinct rate columns`, () => {
        const id = `${target} banked force fields`;
        // World up is local +X. With g = speed, pitch = normal and yaw = 1 − lateral.
        const initial: State = { ...straight(8), rotation: [0.5, 0.5, 0.5, 0.5] };
        const shape = { kind: "forces", normal: 2, lateral: -2, roll: 4 } as const;
        const trace = run(id, initial, [{ shape, energy: drive(8) }], rate, constants);
        check(id, "verdict", trace.verdict, "complete");
        check(id, "inputs", trace.inputs, [{ omega: [2, 3, 4], a: 0 }]);
    });
    for (const fixture of cases) test(`${target}: ${fixture.id}`, () => {
        const id = `${target} ${fixture.id}`;
        verifyCase(id, fixture, run(id, fixture.initial, fixture.intents, rate, constants));
    });
    test(`${target}: COM offset and stall tick survive trace decoding`, () => {
        const id = `${target} banked coast`;
        const initial: State = { ...straight(1), rotation: [0, 0, -Math.sin(0.5), Math.cos(0.5)] };
        // The level hold preserves 0.5 J/kg. Unbanking costs 8(1 − cos 1) J/kg.
        const trace = run(id, initial, [freeRates(0), freeRates(0, -2)], rate, { ...constants, heartToCom: 1 });
        check(id, "verdict", trace.verdict, "stalled");
        check(id, "accepted ticks", trace.inputs.length, 1);
        check(id, "refusal", trace.refusal, { lane: "energy", reason: "stalled", tick: 1, need: 0, have: 1 });
    });
}
