import { DirectionalLight, GlobalAmbientLight, GlobalTransform, Transform, TransformPlugin, World } from "@dylanebert/shallot";
import { GridPlugin } from "@dylanebert/shallot-grid";
import { Gizmo, Orbit, OrbitPlugin, SkyPlugin, skyBackgroundHandle } from "@dylanebert/shallot/extras";
import { CameraBackground } from "@dylanebert/shallot/standard/rendering";
import { expect, test } from "bun:test";
import { DEFAULT_TRAIN_DISPLAY, openingTrainCorners, PresentationPlugin, TrainCar, TrainDisplaySystem } from "./presentation";
import { createTransport, TransportObservationPlugin } from "./transport";
import straight from "./authoring/straight.ride.json";
import { type StraightRide, withHeldKey } from "./testing/legacy-ride";
import { readRide } from "./ride";
import { createRideEntity, editorWorld, projectRideDocument } from "./testing/saved-scene";
import { EditorScene, liveRideStartup, toggleRiderView } from "./world";
import { sampledFixture, straightRates } from "./testing/sampled-ride";
import { TransportSystem } from "./playback";
import { PathSyncSystem } from "./path/view";
import type { Intent } from "./trajectory/motion-types";

import { BlitzPlugin } from "./track/view";

test("the editor composes grid, orbit, heartline, retained track and sky", () => {
    expect(editorWorld().dependencies).toEqual([PresentationPlugin, TransportObservationPlugin, OrbitPlugin, GridPlugin, BlitzPlugin, SkyPlugin]);
});

test("scene lighting splits sunlight without changing the ambient", () => {
    const world = new World();
    try {
        editorWorld().initialize!(world);
        const { color, brightness } = world.resource(GlobalAmbientLight);
        expect([color, brightness]).toEqual([0xd8e4ff, 380]);
        const lights = world.storage(DirectionalLight);
        const suns = [...world.query([DirectionalLight])];
        expect(suns.map(sun => [lights.color.get(sun), lights.illuminance.get(sun), lights.shadowMapsEnabled.get(sun)]))
            .toEqual([[0xffe8cc, 4200, 1], [0xffe8cc, 1800, 0]]);
        const rotation = world.storage(Transform).rotation;
        for (const axis of [rotation.x, rotation.y, rotation.z, rotation.w]) {
            expect(axis.get(suns[1])).toBe(axis.get(suns[0]));
        }
    } finally { world.dispose(); }
});

test("rider camera derives the solved midpoint at a scrubbed fractional playhead without a GPU", () => {
    const world = new World();
    try {
        const document = straightRates(100);
        const editor = editorWorld(() => ({ ...document,
            span: { ...document.span, parameters: { ...document.span.parameters, rollRadPerSecond: -1 } },
        }));
        SkyPlugin.initialize!(world);
        editor.initialize!(world);
        for (const system of [TransportSystem, PathSyncSystem, ...OrbitPlugin.systems!, ...editor.systems!, ...TransformPlugin.systems!]) {
            world.addSystem(system);
        }
        const { camera, path } = world.resource(EditorScene);
        const opacity = world.storage(Gizmo).opacity;
        opacity.set(path, 0.5);
        const transport = createTransport();
        transport.bind(world);
        expect(world.has(camera, CameraBackground), "initial orbit").toBe(false);
        expect(toggleRiderView(world)).toBe(true);
        expect(world.storage(CameraBackground).background.get(camera), "entering rider POV").toBe(skyBackgroundHandle(world));
        expect(opacity.get(path), "entering with a shown heartline").toBe(0);
        const { translation, rotation } = world.storage(GlobalTransform);
        for (const tick of [26.5, 73]) {
            transport.scrub(tick);
            world.step(0);
            // At 100 Hz: 2 m/s along -Z and 1 rad/s about +Z.
            const seconds = tick / 100;
            expect(translation.x.get(camera)).toBeCloseTo(-0.30 * Math.sin(seconds), 5);
            expect(translation.y.get(camera)).toBeCloseTo(0.30 * Math.cos(seconds), 5);
            expect(translation.z.get(camera)).toBeCloseTo(-2 * seconds, 5);
            expect(rotation.x.get(camera)).toBeCloseTo(0, 5);
            expect(rotation.y.get(camera)).toBeCloseTo(0, 5);
            expect(rotation.z.get(camera)).toBeCloseTo(Math.sin(seconds / 2), 5);
            expect(rotation.w.get(camera)).toBeCloseTo(Math.cos(seconds / 2), 5);
        }
        projectRideDocument(world, straightRates(200));
        world.step(0);
        expect(opacity.get(world.resource(EditorScene).path), "after replacing the ride in POV").toBe(0);
        expect(toggleRiderView(world)).toBe(true);
        expect(world.has(camera, CameraBackground), "returning to orbit").toBe(false);
        expect(opacity.get(path), "exiting with a previously shown heartline").toBe(0.5);

        opacity.set(path, 0);
        expect(toggleRiderView(world)).toBe(true);
        expect(opacity.get(path), "entering with a hidden heartline").toBe(0);
        expect(toggleRiderView(world)).toBe(true);
        expect(opacity.get(path), "exiting with a previously hidden heartline").toBe(0);
    } finally { world.dispose(); }
});

function drive(target: number, ticks: number, yaw = 0) {
    return Array<Intent>(ticks).fill({
        shape: { kind: "rates", omega: [0, yaw, 0] }, energy: { kind: "driven", target, accel: 400 },
    });
}

const asymmetricTrain = { cars: [3, 1].map(length => ({ ...DEFAULT_TRAIN_DISPLAY.cars[0], length, wheelbase: 0.5 })), gap: 0 };

test("backing preserves nose-to-tail order at opening and through stops", () => {
    const world = new World();
    try {
        // Each 200-tick run plus its braking tick travels 8 m (two half-speed ticks).
        const document = sampledFixture([...drive(0, 10), ...drive(-4, 200), ...drive(0, 11),
            ...drive(-4, 200), ...drive(0, 11)]);
        editorWorld(() => document, {}, asymmetricTrain).initialize!(world);
        const { ride, cars } = world.resource(EditorScene);
        const execution = readRide(world, ride);
        const corners = openingTrainCorners(execution.pathSource!.path().path, execution.placeCar!, asymmetricTrain);
        const nose = corners.slice(0, 8).map(p => p[2]);
        expect(Math.min(...nose)).toBeCloseTo(-2);
        expect(Math.max(...nose)).toBeCloseTo(1);

        const transport = createTransport();
        transport.bind(world);
        world.addSystem(TrainDisplaySystem);
        const z = world.storage(Transform).translation.z;
        for (const [tick, center] of [[5, 0], [110, 3.98], [215, 8], [321, 11.98], [430, 16]]) {
            transport.scrub(tick);
            world.step(0);
            expect(z.get(cars[0]), `nose at ${tick}`).toBeCloseTo(center - 0.5, 5);
            expect(z.get(cars[1]), `tail at ${tick}`).toBeCloseTo(center + 1.5, 5);
        }
    } finally { world.dispose(); }
});

test("backing into a curved reversal does not jump the tail between path branches", () => {
    const world = new World();
    try {
        const document = sampledFixture([...drive(-4, 200, 0.5), ...drive(0, 11, 0.5), ...drive(4, 200, 0.5)]);
        editorWorld(() => document, {}, asymmetricTrain).initialize!(world);
        const tail = world.resource(EditorScene).cars[1];
        const transport = createTransport();
        transport.bind(world);
        world.addSystem(TrainDisplaySystem);
        const { x, z } = world.storage(Transform).translation;
        function position(tick: number) {
            transport.scrub(tick);
            world.step(0);
            return [x.get(tail), z.get(tail)];
        }
        position(100);
        const { translation, rotation } = world.storage(Transform);
        // Tail at tick 100 with a 0.5 m wheelbase and a -0.5 m local Y offset.
        // Packed world pose pinned before the binding migration (53b6cc3).
        const pose = [...translation.read(tail, new Float32Array(4)).subarray(0, 3),
            ...rotation.read(tail, new Float32Array(4))];
        const pinned = [0.39481235, -0.5, 2.43710876, 0, 0.15561499, 0, 0.98781776];
        for (const [i, expected] of pinned.entries()) {
            expect(pose[i], `tail at tick 100, ${["x", "y", "z", "qx", "qy", "qz", "qw"][i]}`).toBeCloseTo(expected, 5);
        }

        const [ax, az] = position(200), [bx, bz] = position(201);
        // The final braking tick advances 2 cm along the path; chord sampling can shorten it slightly.
        expect(Math.hypot(bx - ax, bz - az)).toBeCloseTo(0.02, 3);
    } finally { world.dispose(); }
});

test("editor composition applies a custom train to the first live projection only", () => {
    const world = new World();
    try {
        const document = straight;
        const compare = readRide(world, createRideEntity(world, document));
        const car = { ...DEFAULT_TRAIN_DISPLAY.cars[0], length: 3, wheelbase: 2, offset: [0, -0.8, 0] as const };
        editorWorld(undefined, {}, { cars: [car], gap: 0 }).initialize!(world);
        projectRideDocument(world, document);
        const { cars, ride } = world.resource(EditorScene);
        expect(cars).toHaveLength(1);
        const fields = world.storage(TrainCar);
        expect(fields.station.get(cars[0])).toBe(0);
        expect(fields.wheelbase.get(cars[0])).toBe(2);
        expect(fields.y.get(cars[0])).toBeCloseTo(-0.8);
        expect(world.storage(Gizmo).handle.get(cars[0])).toBeGreaterThan(0);
        expect(readRide(world, ride).trajectory).toEqual(compare.trajectory);
        expect(readRide(world, ride).pathSource!.path()).toEqual(compare.pathSource!.path());
    } finally { world.dispose(); }
});

test("opening bounds include configured train extents only when visible and do not reframe replacements", () => {
    const car = { ...DEFAULT_TRAIN_DISPLAY.cars[0], width: 2, offset: [5, 0, 0] as const };
    for (const [wheelbase, panX] of [[1.8, 3], [2, 0]]) {
        const world = new World();
        try {
            editorWorld(undefined, {}, { cars: [{ ...car, wheelbase }], gap: 0 }).initialize!(world);
            projectRideDocument(world, straightRates(93));
            const { camera } = world.resource(EditorScene);
            const orbit = world.storage(Orbit);
            expect(orbit.pan.x.get(camera)).toBeCloseTo(panX);
            orbit.pan.x.set(camera, 7);
            orbit.distance.set(camera, 20);
            projectRideDocument(world, straightRates(200));
            expect(orbit.pan.x.get(camera)).toBe(7);
            expect(orbit.distance.get(camera)).toBe(20);
        } finally { world.dispose(); }
    }
});

test("uncovered prescriptions cannot mount or replace an editor ride", () => {
    const world = new World();
    try {
        const initial = straight;
        const missing = { version: 5, initial: initial.initial, constants: initial.constants,
            length: 20, initialLanes: { pitch: { quantity: "normalG", value: 1 } }, transitions: [], energy: { kind: "free" } };
        const scene = world.resource(EditorScene);
        expect(() => projectRideDocument(world, missing)).toThrow("unsupported lane combination");
        expect(scene.ride).toBe(-1);
        expect(() => editorWorld(() => missing).initialize!(world)).toThrow("unsupported lane combination");
        expect(scene.ride).toBe(-1);
        expect(() => editorWorld(() => ({ initial: initial.initial })).initialize!(world)).toThrow("unsupported version");
        expect(scene.ride).toBe(-1);
        const transport = createTransport();
        transport.bind(world);
        expect(transport.snapshot()).toBeNull();

        scene.ride = createRideEntity(world, initial);
        transport.scrub(0);
        const lanes = transport.snapshot()!.lanes;
        expect(lanes.map(row => row.length)).toEqual([1, 1, 1, 1]);
        const before = readRide(world, scene.ride).pathSource;
        expect(() => projectRideDocument(world, missing)).toThrow("unsupported lane combination");
        expect(readRide(world, scene.ride).pathSource).toBe(before);
        transport.scrub(0);
        expect(transport.snapshot()!.lanes).toBe(lanes);
    } finally { world.dispose(); }
});

test("a snapshot arriving during warmup is projected before simulation and the first draw", () => {
    const world = new World();
    const initial = straight;
    let latest = initial;
    let active = true;
    let apply: ((document: StraightRide) => void) | undefined;
    const scene = world.resource(EditorScene);
    scene.ride = createRideEntity(world, initial);
    world.addSystem(liveRideStartup(() => initial, () => latest, project => { apply = project; },
        () => active, error => { throw error; }, projectRideDocument));
    const observed: number[] = [];
    for (const group of ["simulation", "draw"] as const) {
        world.addSystem({ name: group, group, update: () => observed.push(readRide(world, scene.ride).header.endTick) });
    }
    try {
        latest = withHeldKey(initial, "normal", 25, -1);
        expect(readRide(world, scene.ride).header.endReason).toBe("complete");
        world.step(0);
        expect(observed).toEqual([25, 25]);
        expect(readRide(world, scene.ride).header.endReason).toBe("unsatisfiable");
        active = false;
        apply!(initial);
        expect(readRide(world, scene.ride).header.endTick).toBe(25);
    } finally { world.dispose(); }
});
