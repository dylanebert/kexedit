export const laneNames = ["pitch", "yaw", "roll", "speed"] as const;
export type Lane = typeof laneNames[number];

type Quantities = {
    pitch: "normalG" | "pitchRadPerSecond" | "pitchRadPerMeter";
    yaw: "lateralG" | "yawRadPerSecond" | "yawRadPerMeter";
    roll: "rollRadPerSecond" | "rollRadPerMeter";
    speed: "speedMps";
};
type Bounds = { start: number; end: number };
type NumericRegion<L extends Lane> = Bounds & (
    L extends "speed"
        ? { quantity: "speedMps"; accelerationLimit: number | readonly number[] }
        : { quantity: Quantities[L] }
);

type SampledRegion<L extends Lane> = NumericRegion<L> & { values: readonly number[] };
type FreeRegion = Bounds & { quantity: "free" };
export type SampledLanes = { [L in Lane]: readonly (SampledRegion<L> | (L extends "speed" ? FreeRegion : never))[] };

export type Region<L extends Lane = Lane> =
    | (NumericRegion<L> & ({ value: number } | { values: readonly number[]; transition?: true }))
    | (L extends "speed" ? FreeRegion : never);
export type PrescriptionLanes = { [L in Lane]: readonly Region<L>[] };

export function accelerationLimitAt(region: Pick<NumericRegion<"speed">, "start" | "accelerationLimit">, tick: number): number {
    const limit = region.accelerationLimit;
    return typeof limit === "number" ? limit : limit[tick - region.start];
}
