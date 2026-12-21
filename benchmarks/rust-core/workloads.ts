import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const ROWS = 5000;
const constants = { g: 9.80665, heartToCom: -0.9, mass: 5000, friction: 0.03, drag: 2e-5 };
// Pin the reference frame's binary64 quaternion rather than rebuilding it.
export const initial = {
    position: [3, 40, -2],
    rotation: [0.1417694603695637, -0.3126768690777754, 0.047256486789854564, 0.9380306072333261],
    speed: 20,
    distance: 0,
};
// Same resolved workload as execution.test.ts; its angular rates also seed the long document.
export const inputs = () => Array.from({ length: ROWS }, (_, i) => ({
    omega: [0.3 * Math.sin(i / 300), 0.5 * Math.cos(i / 500), 0.2 * Math.sin(i / 900)],
    a: 0.5 * Math.sin(i / 700),
}));

// Match the benchmark documents' original formatting, including signed zero.
function encode(ride: object): string {
    return JSON.stringify(ride, (_, value) => Object.is(value, -0) ? "-0" : value, 2)
        .replaceAll('"-0"', '-0') + "\n";
}

export function documents(size: "short" | "long"): [string, string] {
    if (size === "short") {
        const base = readFileSync("src/authoring/first-drop.kex", "utf8");
        const edit = JSON.parse(base);
        assert.equal(edit.kex, 1);
        assert.equal(edit.version, 5);
        const transition = edit.transitions[1];
        assert(transition.lane === "pitch" && transition.quantity === "normalG");
        const { shape } = transition;
        assert(shape.id === "bezier" && typeof shape.params[0] === "number");
        shape.params[0] += 0.001;
        return [base, encode(edit)];
    }
    const rows = inputs();
    const span = { start: 0, end: ROWS };
    const pitch = rows.map(r => r.omega[0]);
    const doc = {
        kex: 1, version: 6,
        initial: { position: initial.position, rotation: initial.rotation, speed: initial.speed },
        constants, length: ROWS,
        lanes: {
            pitch: [{ ...span, quantity: "pitchRadPerSecond", values: pitch }],
            yaw: [{ ...span, quantity: "yawRadPerSecond", values: rows.map(r => r.omega[1]) }],
            roll: [{ ...span, quantity: "rollRadPerSecond", values: rows.map(r => r.omega[2]) }],
            speed: [{ ...span, quantity: "speedMps", values: rows.map(() => 20), accelerationLimit: 1 }],
        },
    };
    const base = encode(doc);
    pitch[3500] = 0.4;
    return [base, encode(doc)];
}

export const directReplacement = (base: { a: number }) => ({ omega: [0.4, -0.1, 0.3], a: -0.25 + base.a });
