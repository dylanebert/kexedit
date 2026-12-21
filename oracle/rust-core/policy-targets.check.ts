import { beforeAll, expect, test } from "bun:test";
import { rotate } from "../../src/path/path";
import type { State } from "../../src/trajectory/integrator";
import type { Intent } from "../../src/trajectory/policies";
import { cases, constants, rate, verify } from "../../tests/driven-policy/cases";
import { forceCases } from "../../tests/driven-policy/forces";
import { freeCases, verifyFree } from "../../tests/driven-policy/free";
import pinned from "../../tests/driven-policy/free-prefix.json";
import { check } from "./compare";
import { loadPolicy, targets, type PolicyTrace } from "./policy-targets";

const ramp = cases[0];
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

function verifyLevelLoss(id: string, trace: PolicyTrace, speed: number) {
    const end = trace.states[1];
    // Unit tick, g=8, µ=1/8. Neither the rail nor the heart turns.
    const expectedSpeed = speed - Math.sign(speed);
    const expectedDistance = (speed + expectedSpeed) / 2;
    check(id, "verdict", trace.verdict, "complete");
    check(id, "work", (end.speed ** 2 - speed ** 2) / 2, -Math.abs(expectedDistance));
    check(id, "end speed", end.speed, expectedSpeed);
    check(id, "distance", end.distance, expectedDistance);
}

function verifyCase(id: string, fixture: (typeof cases)[number], trace: PolicyTrace) {
    check(id, "verdict", trace.verdict, fixture.states ? fixture.refusal?.reason ?? "complete" : "evaluation-error");
    verify(id, fixture, trace);
}

for (const target of targets) {
    // Loading is mandatory for this suite: no default adapter, and no
    // substituting reference output if a target fails to build or load.
    let run: Awaited<ReturnType<typeof loadPolicy>>;
    beforeAll(async () => { run = await loadPolicy(target); }, 30_000);
    test(`${target}: force floor on a free climb`, () => {
        const id = `${target} force floor`;
        verifyForceFloor(id, run(id, climb, climbIntents, climbRate, climbConstants));
    });
    test(`${target}: level rolling work and zero-speed root`, () => {
        const free: Intent = { shape: { kind: "rates", omega: [0, 0, 0] }, energy: { kind: "free" } };
        for (const heartToRail of [undefined, -1]) {
            const c = { ...constants, friction: 0.125, heartToRail };
            for (const speed of [1.25, 2, -2]) {
                const id = `${target} level loss rail ${heartToRail} speed ${speed}`;
                const trace = run(id, { ...ramp.initial, speed }, [free], 1, c);
                verifyLevelLoss(id, trace, speed);
                // A no-loss update can complete with the right prefix length but cannot balance work.
                const states = [trace.states[0], { ...trace.states[1], speed }];
                expect(() => verifyLevelLoss(id, { ...trace, states }, speed)).toThrow(`${id} work:`);
            }
            for (const speed of [0.75, 1]) {
                const id = `${target} level stall rail ${heartToRail} speed ${speed}`;
                const trace = run(id, { ...ramp.initial, speed }, [free], 1, c);
                check(id, "verdict", trace.verdict, "stalled");
                check(id, "accepted inputs", trace.inputs, []);
                check(id, "refusal", trace.refusal, { lane: "energy", reason: "stalled", tick: 0, need: 0, have: speed - 1 });
            }
        }
    });
    test(`${target}: accepted-input perturbation preserves verdict but identifies tick and field`, () => {
        const id = `${target} ${ramp.id}`;
        const trace = run(id, ramp.initial, ramp.intents, rate, constants);
        verifyCase(id, ramp, trace);
        const inputs = trace.inputs.map((row, tick) => tick === 2 ? { ...row, a: 0.5 } : row);
        expect(() => verifyCase(id, ramp, { ...trace, inputs })).toThrow(`${id} input[2].a: expected 0.25, got 0.5`);
    });
    for (const fixture of [...cases, ...forceCases]) test(`${target}: ${fixture.id}`, () => {
        const id = `${target} ${fixture.id}`;
        verifyCase(id, fixture, run(id, fixture.initial, fixture.intents, rate, fixture.constants ?? constants));
    });
    for (const fixture of freeCases) test(`${target}: ${fixture.id}`, () => {
        const id = `${target} ${fixture.id}`;
        const trace = run(id, fixture.initial, fixture.intents, fixture.rate ?? rate, fixture.constants ?? constants);
        const expected = pinned[fixture.id as keyof typeof pinned];
        check(id, "verdict", trace.verdict, ("refusal" in expected ? expected.refusal?.reason : undefined) ?? "complete");
        verifyFree(id, fixture, trace);
    });
}
