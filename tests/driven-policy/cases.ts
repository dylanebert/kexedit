import type { Input, Intent, Refusal, State } from "../../src/trajectory/motion-types";
import { check, compare } from "../../oracle/rust-core/compare";

export const rate = 2;
export const constants = { g: 8, mass: 1, heartToCom: 0, friction: 0, drag: 0 };
const omega = [0, 0, 0] as const;
const rates = { kind: "rates", omega } as const;
const geometry = { kind: "geometry", radiansPerMeter: [0.25, 0.5, -0.5] } as const;
export const drive = (target: number) => ({ kind: "driven", target, accel: 1 }) as const;
export const straight = (speed: number, distance = 0): State => ({
    position: [0, 0, distance === 0 ? 0 : -distance], rotation: [0, 0, 0, 1], speed, distance,
});

export type Trace = { inputs: readonly Input[]; states: readonly State[]; refusal?: Refusal; diagnostic?: string };
export type Case = { id: string; initial: State; intents: Intent[]; constants?: typeof constants } & (
    | { diagnostic: string; inputs?: never; states?: never }
    | (Trace & { curved?: true })
);

const atRest: Case = {
    id: "geometry guard zero", initial: straight(0),
    intents: [{ shape: geometry, energy: drive(0) }],
    diagnostic: "geometry: only driven forward cruise is supported",
};

const afterCapture: Case = {
    id: "geometry reads captured tick-start speed",
    initial: straight(1),
    intents: [
        { shape: rates, energy: drive(1.25) },
        { shape: { kind: "geometry", radiansPerMeter: [0, 0, 0.5] }, energy: drive(1.25) },
    ],
    inputs: [{ omega, a: 0.5 }, { omega: [0, 0, 0.625], a: 0 }],
    // Pure roll leaves forward unchanged. The quaternion half-angle is
    // (1.25 m/s)(0.5 rad/m)(0.5 s)/2; positive roll rotates about local −Z.
    states: [straight(1), straight(1.25, 0.5625), {
        ...straight(1.25, 1.1875), rotation: [0, 0, -Math.sin(0.15625), Math.cos(0.15625)],
    }],
    curved: true,
};

export const cases = [afterCapture, atRest];

export function verify(id: string, fixture: Case, actual: Trace) {
    check(id, "diagnostic", actual.diagnostic, fixture.diagnostic);
    const refusal = fixture.states ? fixture.refusal : undefined;
    check(id, "refusal.tick", actual.refusal?.tick, refusal?.tick);
    check(id, "refusal", actual.refusal, refusal);
    if (!fixture.states) {
        check(id, "inputs.length", actual.inputs.length, 0);
        check(id, "states", actual.states, [fixture.initial]);
        return;
    }
    check(id, "inputs.length", actual.inputs.length, fixture.inputs.length);
    fixture.inputs.forEach((input, i) => check(id, `input[${i}]`, actual.inputs[i], input));
    check(id, "states.length", actual.states.length, fixture.states.length);
    fixture.states.forEach((state, i) => {
        const field = `state[${i}]`;
        if (!fixture.curved) return check(id, field, actual.states[i], state);
        const { position, rotation, ...scalars } = actual.states[i];
        check(id, field, scalars, { speed: state.speed, distance: state.distance });
        // Inventory's unpacked analytic step bound. The rotating ticks have
        // constant speed and angular rate, so their analytic chords are exact
        // in real arithmetic. No f32 packing is compared here.
        position.forEach((value, j) => compare(id, `${field}.position[${j}]`, value,
            { kind: "scalar", value: state.position[j], bound: 1e-9 }));
        compare(id, `${field}.rotation`, rotation,
            { kind: "quaternion", value: state.rotation, bound: 1e-9, normalize: false });
    });
}
