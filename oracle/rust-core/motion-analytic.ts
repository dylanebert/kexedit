import { test } from "bun:test";
import type { RideSource } from "../../src/trajectory/ride";
import type { Intent } from "../../src/trajectory/policies";
import type { Path } from "../../src/path/path";
import { poseAt } from "../../src/path/path";
import { tickAt, type Trajectory } from "../../src/trajectory/trajectory";
import type { Refusal } from "../../src/trajectory/policies";
import { check, compare, diagnostic } from "./compare";

export type EvaluateMotion = (source: RideSource) => {
    length: number;
    trajectory: Trajectory;
    refusal: Refusal | undefined;
    ride: { trajectory(): Trajectory; path(): { generation: number; path: Path } } | undefined;
};
const TICK_FLOATS = 16, POSE_FLOATS = 8;

const identity = [0, 0, 0, 1] as const;
const constants = { g: 8, mass: 1, heartToCom: 0, friction: 0, drag: 0 };
const hold = (speed: number, roll = 0): Intent => ({ shape: { kind: "rates", omega: [0, 0, roll] },
    energy: { kind: "driven", target: speed, accel: 1 } });
const free: Intent = { ...hold(0), energy: { kind: "free" } };
const source = (speed: number, ...intents: Intent[]): RideSource => ({ length: intents.length, intents, rate: 1,
    initial: { position: [0, 0, 0], distance: 0, rotation: identity, speed }, constants, spacing: 0.5 });
const pathHeader = (length: number, count: number) => ({ version: 1, length, count, spacing: 0.5, aux: [] });
const pos = (s: number) => [0, 0, s === 0 ? 0 : -s];
const quaternion = (id: string, field: string, actual: unknown, value: readonly number[], bound = 0, normalize = true) =>
    compare(id, field, actual, { kind: "quaternion", value, bound, normalize });

export function motionTests(evaluateRide: EvaluateMotion, target: string) {
    const motionTest = (name: string, check: () => void) => test(`${target}${name}`, check);

    motionTest("quarter-roll: analytic endpoints in both marches and every published pose", () => {
        const id = "quarter-roll";
        // A non-unit tick duration catches a march that ignores the source rate.
        const result = evaluateRide({ ...source(2, hold(2, Math.PI)), rate: 2 });
        check(id, "verdict", [result.length, result.refusal, !!result.ride], [1, undefined, true]);
        const ride = result.ride!;
        check(id, "generation", ride.path().generation, 1);
        for (const [kind, trajectory] of [["policy", result.trajectory], ["execution", ride.trajectory()]] as const) {
            check(id, `${kind}.header`, trajectory.header, { version: 1, count: 2, rate: 2, endTick: 1, endReason: "complete", constants });
            check(id, `${kind}.ticks.length`, trajectory.ticks.length, 32);
            for (let i = 0; i < 2; i++) {
                const { rotation, omega, ...rest } = tickAt(trajectory, i);
                check(id, `${kind}.ticks.${i}`, rest, { position: pos(i), distance: i, speed: 2, a: 0 });
                check(id, `${kind}.ticks.${i}.reserved`, [3, 14, 15].map(k => trajectory.ticks[i * TICK_FLOATS + k]), [0, 0, 0]);
                check(id, `${kind}.ticks.${i}.omega.xy`, omega.slice(0, 2), [0, 0]);
                compare(id, `${kind}.ticks.${i}.omega.2`, omega[2], { kind: "scalar", value: Math.PI, bound: 2 ** -23 });
                quaternion(id, `${kind}.ticks.${i}.rotation`, rotation,
                    i === 0 ? identity : [0, 0, -Math.SQRT1_2, Math.SQRT1_2], 2 ** -22, false);
            }
        }
        const { path } = ride.path();
        check(id, "path.header", path.header, pathHeader(1, 3));
        check(id, "path.poses.length", path.poses.length, 24);
        for (let i = 0; i < 3; i++) {
            const { position, rotation } = poseAt(path, i);
            check(id, `poses.${i}.position`, position, pos(i / 2));
            check(id, `poses.${i}.reserved`, path.poses[i * POSE_FLOATS + 3], 0);
            quaternion(id, `poses.${i}.rotation`, rotation, [0, 0, -Math.sin(Math.PI * i / 8), Math.cos(Math.PI * i / 8)], 2 ** -19);
        }
    });

    motionTest("initial-only free stall is not a successful singleton publication", () => {
        const stalled = evaluateRide(source(0, free));
        check("stationary-free", "refusal", stalled.refusal, { reason: "stalled", tick: 0, lane: "energy", need: 0, have: 0 });
        check("stationary-free", "publication", stalled.ride, undefined);
        check("stationary-free", "ticks", Array.from(stalled.trajectory.ticks), [0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]);
        const still = evaluateRide(source(0, hold(0, Math.PI / 2), hold(0, Math.PI / 2)));
        const { path } = still.ride!.path();
        check("stationary-driven", "path.header", path.header, pathHeader(0, 1));
        quaternion("stationary-driven", "initial frame", poseAt(path, 0).rotation, identity);
    });

    motionTest("resampling skips stationary turns at endpoints and retains a short final interval", () => {
        // Roll twice at rest to 180°, accelerate without turning for 0.5 m, then
        // brake for another 0.5 m. Reverse the roll back to identity while stopped.
        const result = evaluateRide({ ...source(0, hold(0, Math.PI / 2), hold(0, Math.PI / 2),
            hold(1), hold(0), hold(0, -Math.PI / 2), hold(0, -Math.PI / 2)), spacing: 0.75 });
        for (const [kind, trajectory] of [["policy", result.trajectory], ["execution", result.ride!.trajectory()]] as const) {
            for (const i of [2, 3, 4]) quaternion("moving-span", `${kind}.ticks.${i}.rotation`,
                tickAt(trajectory, i).rotation, [0, 0, -1, 0], 2 ** -22, false);
        }
        const { path } = result.ride!.path();
        check("moving-span", "header", path.header, { ...pathHeader(1, 3), spacing: 0.75 });
        for (const [i, s] of [0, 0.75, 1].entries()) {
            const { position, rotation } = poseAt(path, i);
            check("moving-span", `poses.${i}.position`, position, pos(s));
            // Moving rows share a single frame, gated above. Allocate 4E for
            // normalization and endpoint interpolation, and 2^-23 for packing.
            quaternion("moving-span", `poses.${i}.rotation`, rotation, [0, 0, -1, 0], 5 * 2 ** -22);
        }
    });

    motionTest("force refusal truncates the policy prefix", () => {
        const id = "truncated-knot";
        const force: Intent = { shape: { kind: "forces", normal: 1, lateral: 0, roll: 0 }, energy: { kind: "free" } };
        const { trajectory, refusal } = evaluateRide(source(1, hold(1), hold(1, 1), force));
        check(id, "refusal", refusal, { reason: "unsatisfiable", tick: 2, lane: "forces", quantity: "speed magnitude", need: 5, have: 1 });
        check(id, "prefix", [trajectory.header.count, trajectory.header.endTick], [3, 2]);
    });

    motionTest("reversal walks total travel rather than net displacement", () => {
        const id = "reversing-path";
        // Brake from 2 m/s to rest in one second (1 m forward), then
        // accelerate backward for a second and cruise backward for another.
        const drive = (target: number): Intent => ({ ...hold(target), energy: { kind: "driven", target, accel: 2 } });
        const { ride, refusal } = evaluateRide(source(2, drive(0), drive(-2), drive(-2)));
        check(id, "refusal", refusal, undefined);
        const { path } = ride!.path();
        check(id, "path.header", path.header, pathHeader(4, 9));
        for (let i = 0; i < 9; i++) {
            const s = i / 2, signed = s <= 1 ? s : 2 - s;
            const { position, rotation } = poseAt(path, i);
            check(id, `poses.${i}.position`, position, pos(signed));
            quaternion(id, `poses.${i}.rotation`, rotation, identity);
        }
    });

    motionTest("source validation distinguishes policy packing from publication", () => {
        const straight = source(1, hold(1));
        for (const length of [0, -1, 1.5, 2]) check("source-length", String(length), diagnostic(() => evaluateRide({ ...straight, length })),
            "ride source: expected one intent per authored tick and a positive integer length");
        for (const rate of [0, -1, Infinity, NaN]) check("source-rate", String(rate), diagnostic(() => evaluateRide({ ...straight, rate })),
            "ride source: expected finite positive rate");
        check("source-overflow", "policy packing", diagnostic(() => evaluateRide({ ...straight, initial: { ...straight.initial, distance: 1e40 } })),
            "trajectory distance: tick 0 float 9 is Infinity");
        check("source-initial", "policy packing", diagnostic(() => evaluateRide({ ...straight,
            initial: { ...straight.initial, rotation: [0, 0, 0, 0] } })),
            "trajectory rotation: tick 0 quaternion norm 0 is not unit");
        check("source-constant", "policy packing", diagnostic(() => evaluateRide({ ...straight, constants: { ...constants, mass: 0 } })),
            "trajectory mass: expected finite > 0, got 0");
        check("source-spacing", "publication", diagnostic(() => evaluateRide({ ...straight, spacing: 0 })),
            "ride capacity: expected positive chunk counts, got 1, Infinity");
    });
}
