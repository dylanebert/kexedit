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
    /** Felt g at the COM along local +Y and +X, and the roll lane in rad/s. */
    | { kind: "forces"; normal: number; lateral: number; roll: number };

export type EnergyIntent = { kind: "driven"; target: number; accel: number } | { kind: "free" };

export interface Intent {
    shape: ShapeIntent;
    energy: EnergyIntent;
}

export type RefusalReason = Exclude<EndReason, "complete">;

/** For forces, `need` is the threshold and `have` the observed value of `quantity`:
 * - speed magnitude (m/s) must be at least the force floor;
 * - normal discriminant (m²/s²) must be nonnegative;
 * - lateral denominator × speed (m²/s²) must be strictly positive, so the denominator has the sign of travel.
 */
type ForceQuantity = "speed magnitude" | "normal discriminant" | "lateral denominator × speed";

export type Refusal = {
    reason: RefusalReason;
    tick: number;
    need: number;
    have: number;
} & ({ lane: "forces"; quantity: ForceQuantity } | { lane: "energy" });

export type MotionObservation = Readonly<FeltForces & { rollRadPerSecond: number; speedMps: number }>;
export type ReadObservation = (tick: number) => MotionObservation | null;
