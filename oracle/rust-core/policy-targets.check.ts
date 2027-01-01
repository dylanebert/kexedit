import { beforeAll, expect, test } from "bun:test";
import { frameQuat, rotate } from "../../src/path/path";
import type { Intent, State } from "../../src/trajectory/motion-types";
import { cases, constants, rate, straight, verify } from "../../tests/driven-policy/cases";
import { forceCases } from "../../tests/driven-policy/forces";
import { freeCases, verifyFree } from "../../tests/driven-policy/free";
import pinned from "../../tests/driven-policy/free-prefix.json";
import { check, compare } from "./compare";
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

const workRate = 100;
const workConstants = { g: 9.80665, heartToCom: -0.9, mass: 5000, friction: 0.03, drag: 0 };
const freeRates = (pitch: number, roll = 0): Intent => ({
    shape: { kind: "rates", omega: [pitch, 0, roll] }, energy: { kind: "free" },
});

function pitchedStart(speed: number, pitch = 0): State {
    const sin = Math.sin(pitch), cos = Math.cos(pitch);
    return { position: [0, 0, 0], rotation: frameQuat([0, sin, -cos], [0, cos, sin]), speed, distance: 0 };
}

function completedStep(id: string, trace: PolicyTrace): State {
    check(id, "verdict", trace.verdict, "complete");
    check(id, "accepted inputs", trace.inputs.length, 1);
    check(id, "state count", trace.states.length, 2);
    return trace.states[1];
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
    test(`${target}: drag alone follows reciprocal speed and trapezoid distance`, () => {
        // du/dt = -u²/8 for speed magnitude u, so u = 8/(1+t). In the
        // discrete work law, cancel travel to get Δu = -dt u0 u1/8:
        // reciprocal speed is exact in real arithmetic. On [0,1], u'' is
        // decreasing, so endpoint sums bracket the trapezoid error.
        for (const dir of [-1, 1]) for (const n of [8, 16, 32]) {
            const id = `${target} drag direction ${dir} at ${n} Hz`;
            const trace = run(id, straight(dir * 8), Array(n).fill(freeRates(0)), n, { ...constants, drag: 1, mass: 8 });
            check(id, "verdict", trace.verdict, "complete");
            check(id, "ticks", trace.inputs.length, n);
            // Binary dt, speeds 4..8, no cancellation in the nonzero root.
            // Allow 64 eps * 8 per step for root, speed and accumulation;
            // the exact speed map has derivative <= 1 in magnitude.
            const bound = 64 * Number.EPSILON * 8 * n;
            const curvature = (i: number) => 16 / (1 + i / n) ** 3;
            let lo = 0, hi = 0;
            for (let i = 1; i <= n; i++) {
                compare(id, `speed ${i}`, trace.states[i].speed, { kind: "scalar", value: dir * 8 / (1 + i / n), bound });
                lo += curvature(i) / (12 * n ** 3);
                hi += curvature(i - 1) / (12 * n ** 3);
            }
            const error = dir * trace.states[n].distance - 8 * Math.LN2;
            if (!(error >= lo - bound && error <= hi + bound)) throw new Error(`${id}: distance error ${error} outside [${lo}, ${hi}] m`);
        }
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
    for (const speed of [15, -15]) {
        for (const [pitch, roll] of [[1, 0], [-1, 0], [0, 2], [1, 2]]) {
            const id = `${target}: rail midpoint work at ${speed} m/s, pitch ${pitch}, roll ${roll}`;
            test(id, () => {
                const h = -1.2;
                const c = { ...workConstants, heartToCom: 0, heartToRail: h };
                const end = completedStep(id, run(id, pitchedStart(speed), [freeRates(pitch, roll)], workRate, c));
                const work = (speed ** 2 - end.speed ** 2) / 2 - c.g * end.position[1];
                // Pitch adds signed longitudinal travel; roll adds a transverse component.
                const length = Math.hypot(end.distance - h * pitch / workRate, h * roll / workRate);
                const expected = c.friction * Math.abs(c.g + speed * pitch) * length;
                compare(id, "tick 1 rolling work", work, { kind: "scalar", value: expected, bound: 1e-10 });
            });
        }
    }
    for (const sign of [1, -1]) {
        const speed = sign * 0.01;
        const id = `${target}: falling COM sustains uphill travel from ${speed} m/s`;
        test(id, () => {
            const pitch = sign * Math.PI / 6;
            const angle = -sign / workRate;
            const c = { ...workConstants, g: 9.81, friction: 0 };
            const end = completedStep(id, run(id, pitchedStart(speed, pitch), [freeRates(-sign)], workRate, c));
            // Mean vertical tangent on the heartline arc plus the rotating COM offset.
            const change = Math.cos(pitch + angle) - Math.cos(pitch);
            const rise = -end.distance * change / angle + c.heartToCom * change;
            const work = (end.speed ** 2 - speed ** 2) / 2 + c.g * rise;
            compare(id, "tick 1 energy balance", work, { kind: "scalar", value: 0, bound: 1e-12 });
            compare(id, "tick 1 uphill speed", end.speed,
                { kind: "scalar", value: sign * 0.2718782116518775, bound: 1e-12 });
        });
    }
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
