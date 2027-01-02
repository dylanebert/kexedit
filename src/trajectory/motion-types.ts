import type { Quat, Vec3 } from "../path/path";
import type { EndReason, FeltForces } from "./trajectory";

export interface State {
    position: Vec3;
    rotation: Quat;
    speed: number;
    distance: number;
}

export interface Input {
    /** Body rate in rad/s, lanes (pitch about +X, yaw about +Y, roll about -Z). */
    omega: Vec3;
    /** Speed derivative, m/s². */
    a: number;
}

export type ShapeIntent =
    | { kind: "rates"; omega: Vec3 }
    /** Angular components per meter about local +X, +Y and -Z; driven forward cruise only. */
    | { kind: "geometry"; radiansPerMeter: Vec3 }
    /** Felt g at the reference heart along local +Y and +X, and the roll lane in rad/s. */
    | { kind: "forces"; normal: number; lateral: number; roll: number };

export type EnergyIntent = { kind: "driven"; target: number; accel: number } | { kind: "free" };

export interface Intent {
    shape: ShapeIntent;
    energy: EnergyIntent;
}

export type RefusalReason = Exclude<EndReason, "complete">;

/** `need` is the force floor in m/s; `have` is the absolute entry speed. */
type ForceQuantity = "speed magnitude";

export type Refusal = {
    reason: RefusalReason;
    tick: number;
    need: number;
    have: number;
    explanation?: string;
} & ({ lane: "forces"; quantity: ForceQuantity } | { lane: "energy" });

export function refusalExplanation(lane: string, need: number, have: number) {
    return lane === "forces" && have === need ? `Speed was below ${need} m/s but rounded to ${need}.` : undefined;
}

export type MotionObservation = Readonly<FeltForces & { rollRadPerSecond: number; speedMps: number }>;
export type ReadObservation = (tick: number) => MotionObservation | null;
