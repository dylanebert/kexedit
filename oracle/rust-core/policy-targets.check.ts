import { beforeAll, test } from "bun:test";
import { rotate } from "../../src/path/path";
import type { Intent, State } from "../../src/trajectory/motion-types";
import { cases, constants, drive, rate, straight, verify } from "../../tests/driven-policy/cases";
import { check, compare } from "./compare";
import { loadPolicy, targets, type PolicyTrace } from "./policy-targets";

const climbRate = 100, floor = 5, normalBound = 0.01;
const climbConstants = { g: 9.80665, heartToCom: 0, mass: 5000, friction: 0.03, drag: 2e-5 };
const halfPitch = 76.5 * Math.PI / 360;
const climb: State = { position: [0, 0, 0], rotation: [Math.sin(halfPitch), 0, 0, Math.cos(halfPitch)], speed: 15, distance: 0 };
const climbIntents: Intent[] = Array.from({ length: 400 }, () => ({
    shape: { kind: "forces", normal: 0, lateral: 0, roll: 0 }, energy: { kind: "free" },
}));

function verifyForceFloor(id: string, trace: PolicyTrace) {
    // In this planar climb, reconstruct the mean pitch rate from the poses,
    // not from the resolved input. The normal load is midpoint speed times
    // that rate plus the mean projection of gravity onto local up.
    for (let tick = 0; tick < trace.inputs.length; tick++) {
        const [start, end] = [trace.states[tick], trace.states[tick + 1]];
        const [, y0, z0] = rotate(start.rotation, [0, 1, 0]);
        const [, y1, z1] = rotate(end.rotation, [0, 1, 0]);
        const pitchRate = climbRate * Math.atan2(y0 * z1 - z0 * y1, y0 * y1 + z0 * z1);
        const realized = (start.speed + end.speed) / 2 * pitchRate / climbConstants.g + (y0 + y1) / 2;
        if (!(Math.abs(realized) <= normalBound)) {
            throw new Error(`${id} tick ${tick} at ${start.speed} m/s: normal load ${realized} g exceeds ${normalBound} g from zero`);
        }
    }

    const firstBelow = trace.states.findIndex(state => Math.abs(state.speed) < floor);
    check(id, "accepted ticks", trace.inputs.length, 113);
    check(id, "first state below floor", firstBelow, trace.inputs.length);
    check(id, "verdict", trace.verdict, "unsatisfiable");
    check(id, "refusal", trace.refusal, {
        tick: firstBelow, reason: "unsatisfiable", lane: "forces", quantity: "speed magnitude",
        need: floor, have: Math.abs(trace.states[firstBelow].speed),
    });
}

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
    test(`${target}: force floor on a free climb`, () => {
        const id = `${target} force floor`;
        verifyForceFloor(id, run(id, climb, climbIntents, climbRate, climbConstants));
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
