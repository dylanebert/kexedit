import { component, entity, f32, type Plugin, type System, Transform, TransformPlugin, type World } from "@dylanebert/shallot";
import { drawLine, Gizmo, GizmoAsset } from "@dylanebert/shallot/extras";
import { MotionPlugin, TransportSystem } from "./playback";
import { readRide, RideExecutions } from "./ride";
import type { SolvedRide } from "./authoring/view-wasm";
import { PathPlugin } from "./path/view";
import { RiderView } from "./rider-view";
import { type Path, rotate, type Vec3 } from "./path/path";
import { tickAt } from "./trajectory/trajectory";

/** Editor-only car dimensions and asset origin relative to the blended heartline frame, in metres. */
export interface CarDisplay {
    length: number;
    width: number;
    height: number;
    wheelbase: number;
    offset: Vec3;
}

export interface TrainDisplay {
    /** Ordered nose to tail. */
    cars: readonly CarDisplay[];
    /** Empty longitudinal space between adjacent bodies, in metres. */
    gap: number;
}

// Two-row Intamin-like estimates, not measured Taiga geometry or a center of mass.
export const DEFAULT_TRAIN_DISPLAY: TrainDisplay = {
    cars: Array.from({ length: 4 }, () => ({ length: 2.2, width: 1.5, height: 1.35, wheelbase: 1.8, offset: [0, -0.5, 0] })),
    gap: 0.25,
};

/** A malformed optional display must neither prevent opening motion nor allocate an unbounded fleet. */
export function savedTrain(value: unknown): TrainDisplay | undefined {
    if (!value || typeof value !== "object") return;
    const base = DEFAULT_TRAIN_DISPLAY.cars[0];
    const { cars, carLength = base.length, gap = DEFAULT_TRAIN_DISPLAY.gap, wheelbase = base.wheelbase } =
        value as Record<string, unknown>;
    if (typeof cars !== "number" || !Number.isInteger(cars) || cars < 1 || cars > 128) return;
    if (typeof carLength !== "number" || typeof gap !== "number" || typeof wheelbase !== "number" ||
        !(Math.fround(carLength) > 0 && gap >= 0 && Math.fround(wheelbase) > 0) ||
        !Number.isFinite(Math.fround(cars * (carLength + gap) + wheelbase))) return;
    const car = { ...base, length: carLength, wheelbase };
    return { cars: Array(cars).fill(car), gap };
}

/** Car center distances from the midpoint of the train's longitudinal extent. */
export function carStations({ cars, gap }: TrainDisplay): number[] {
    let nose = (cars.reduce((sum, car) => sum + car.length, 0) + (cars.length - 1) * gap) / 2;
    return cars.map(({ length }) => {
        const station = nose - length / 2;
        nose -= length + gap;
        return station;
    });
}

function carCorners({ width, height, length }: CarDisplay): Vec3[] {
    return Array.from({ length: 8 }, (_, i) => [
        (i & 1 ? 1 : -1) * width / 2,
        (i & 2 ? 1 : -1) * height / 2,
        (i & 4 ? 1 : -1) * length / 2,
    ]);
}

export function carWireframe(car: CarDisplay, asset = new GizmoAsset()): GizmoAsset {
    asset.segments.count = 0;
    const corners = carCorners(car);
    for (let i = 0; i < corners.length; i++) {
        for (const bit of [1, 2, 4]) {
            if (!(i & bit)) drawLine(asset, corners[i], corners[i | bit], 0xffd486);
        }
    }
    return asset;
}

export const TrainCar = component("KexEditTrainCar", {
    ride: entity, station: f32, wheelbase: f32, x: f32, y: f32, z: f32, minimumLength: f32,
});
export const CAR_EDGE_WIDTH = 2.5;
export const HELD_CAR_OPACITY = 0.38;

export function minimumTrainLength(display: TrainDisplay): number {
    return Math.fround(Math.max(0, ...display.cars.map(car => car.wheelbase)));
}

// Hide the whole train if the prefix cannot span even the largest car's wheelbase.
function trainVisible(path: Path, minimumLength: number): boolean {
    return path.header.count >= 2 && path.header.length >= minimumLength;
}

/** World-space corners of the visible train at the opening (tick-zero) pose. */
export function openingTrainCorners(path: Path, placeCar: SolvedRide["placeCar"], display: TrainDisplay): Vec3[] {
    if (!trainVisible(path, minimumTrainLength(display))) return [];
    return carStations(display).flatMap((station, i) => {
        const car = display.cars[i];
        const pose = placeCar(0, station, car.wheelbase, car.offset);
        if (!pose) return [];
        const { position, rotation } = pose;
        return carCorners(car).map(corner => {
            const [x, y, z] = rotate(rotation, corner);
            return [position[0] + x, position[1] + y, position[2] + z] as const;
        });
    });
}

/** Draw around the discrete playhead, holding the last solved station on refusal. */
export const TrainDisplaySystem: System = {
    name: "KexEditTrainDisplay", group: "simulation", after: [TransportSystem],
    update(world) {
        const cars = world.storage(TrainCar), transforms = world.storage(Transform), gizmos = world.storage(Gizmo);
        const rider = world.resource(RiderView).active;
        for (const eid of world.query([TrainCar, Transform, Gizmo])) {
            const rideEid = cars.ride.get(eid);
            if (!world.exists(rideEid) || !world.resource(RideExecutions).has(rideEid)) {
                gizmos.opacity.set(eid, 0);
                continue;
            }
            const { pathSource, placeCar, trajectory, transport } = readRide(world, rideEid);
            const { endTick, endReason } = trajectory.header;
            const tick = Math.max(0, Math.min(Math.floor(transport.playhead), endTick));
            const pose = placeCar?.(tick, cars.station.get(eid), cars.wheelbase.get(eid),
                [cars.x.get(eid), cars.y.get(eid), cars.z.get(eid)]);
            if (!pose || !pathSource) {
                // An initial refusal has a tick pose but no car placement.
                const { position, rotation } = tickAt(trajectory, tick);
                transforms.translation.set(eid, ...position);
                transforms.rotation.set(eid, ...rotation);
                gizmos.opacity.set(eid, 0);
                continue;
            }
            const { path } = pathSource.path();
            const { position, rotation } = pose;
            transforms.translation.set(eid, ...position);
            transforms.rotation.set(eid, ...rotation);
            const held = endReason !== "complete" && transport.playhead > endTick;
            gizmos.opacity.set(eid, !rider && trainVisible(path, cars.minimumLength.get(eid))
                ? held ? HELD_CAR_OPACITY : 1 : 0);
        }
    },
};

export const PresentationPlugin: Plugin = {
    name: "KexEditPresentation", dependencies: [MotionPlugin, PathPlugin, TransformPlugin],
    components: [TrainCar], systems: [TrainDisplaySystem],
};
