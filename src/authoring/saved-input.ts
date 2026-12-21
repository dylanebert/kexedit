import type { Quat, Vec3 } from "../path/path";
import type { EnergyIntent } from "../trajectory/motion-types";
import type { RideConstants } from "../trajectory/trajectory";
import type { Lane, SampledLanes } from "./prescriptions";

type RideState = {
    initial: { position: Vec3; rotation: Quat; speed: number };
    constants: RideConstants;
};

export type BodyRateDocument = RideState & {
    version: 3;
    span: { definition: "body-rates"; start: number; end: number; parameters: {
        pitchRadPerSecond: number; yawRadPerSecond: number; rollRadPerSecond: number;
    } };
    energy: EnergyIntent;
};

type ShapedQuantities = {
    pitch: "normalG" | "pitchRadPerSecond" | "pitchRad";
    yaw: "lateralG" | "yawRadPerSecond" | "yawRad";
    roll: "rollRadPerSecond" | "rollRad";
    speed: "accelerationMps2" | "speedMps";
};

export type LaneDocument = RideState & {
    version: 5;
    length: number;
    initialLanes: { [L in Lane]?: { quantity: ShapedQuantities[L]; value: number } };
    transitions: { [L in Lane]: {
        lane: L; quantity: ShapedQuantities[L]; start: number; end: number; to: number;
        shape: { id: string; params: null | readonly [number, number] };
    } }[Lane][];
    energy: EnergyIntent;
};

export type SampledDocument = RideState & { version: 6; length: number; lanes: SampledLanes };
