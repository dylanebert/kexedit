import { Meshes, MeshInstance } from "@dylanebert/shallot";
import type { Mesh } from "@dylanebert/shallot/mesh";
import { openGpuApp } from "@dylanebert/shallot/testing/gpu";
import { expect, test } from "bun:test";
import { editorWorld, projectRideFrame } from "../world";
import { renderRide } from "../authoring/capture";
import { straight } from "./fixture";

const ride = (ticks: number) => ({ trajectory: straight(ticks), length: ticks,
    lanes: { pitch: [], yaw: [], roll: [], speed: [] }, });
import { BlitzEmitSystem, BlitzView, settleBlitz } from "./view";

test("Dawn error buffer does not publish a failed Blitz revision", async () => {
    const app = await openGpuApp({ plugins: [editorWorld()] });
    const { world } = app, { device } = world.gpu;
    const create = device.createBuffer, pop = device.popErrorScope;
    let injections = 0;
    device.createBuffer = function (descriptor) {
        if (descriptor.label === "Blitz spine walls vertices" && injections++ === 0)
            return create.call(this, { ...descriptor, usage: 0 });
        return create.call(this, descriptor);
    };
    const unrelated = { name: "unrelated host fault control", group: "draw" as const, after: [BlitzEmitSystem],
        update() { device.createBuffer({ label: "unrelated host buffer", size: 4, usage: 0 }); },
    };
    world.addSystem(unrelated);
    device.popErrorScope = async function () {
        const result = await pop.call(this);
        return result?.message.includes("Blitz spine walls vertices") ? new GPUValidationError("") : result;
    };
    const view = world.resource(BlitzView);
    device.pushErrorScope("validation");
    try {
        projectRideFrame(world, ride(100));
        world.step(0);
        world.removeSystem(unrelated);
        await view.pending?.task;
        world.step(0);
        expect([...world.query([MeshInstance])]).toHaveLength(0);
        expect(view.state.diagnostic).toBe("Blitz GPU: GPUValidationError");
        expect(view.state.retry).toBe(true);
        await settleBlitz(world);
        expect([...world.query([MeshInstance])].length).toBeGreaterThan(0);
        expect(view.state.diagnostic).toBeUndefined();
        world.step(0); world.step(0);
        expect(view.pending).toBeUndefined();
        expect(injections).toBe(2);
    } finally {
        device.createBuffer = create;
        device.popErrorScope = pop;
        const host = await device.popErrorScope();
        app.dispose();
        expect(host?.message).toContain("unrelated host buffer");
    }
}, 10_000);

test("a stale error acknowledgement cannot retry or remove the successor, and disposal retires pending work", async () => {
    const app = await openGpuApp({ plugins: [editorWorld()] });
    const { world } = app, { device } = world.gpu;
    const view = world.resource(BlitzView);
    const create = device.createBuffer;
    let count = 0;
    device.createBuffer = function (descriptor) {
        if (descriptor.label === "Blitz spine walls vertices" && count++ === 0)
            return create.call(this, { ...descriptor, usage: 0 });
        return create.call(this, descriptor);
    };
    try {
        projectRideFrame(world, ride(100)); world.step(0);
        const stale = view.pending!;
        projectRideFrame(world, ride(200)); world.step(0);
        const successor = view.pending!;
        expect(stale.cancelled).toBe(true);
        expect(stale.discard).toBeUndefined();
        expect(successor).not.toBe(stale);
        await stale.task;
        await settleBlitz(world);
        expect(view.state.diagnostic).toBeUndefined();
        expect(view.state.retry).toBe(false);
        expect(count).toBe(2);
        expect([...world.query([MeshInstance])]).toHaveLength(20);
        projectRideFrame(world, ride(300)); world.step(0);
        const closing = view.pending!;
        app.dispose();
        await closing.task;
        expect(closing.cancelled).toBe(true);
        expect(closing.discard).toBeUndefined();
        expect(closing.ready).toBeUndefined();
    } finally { device.createBuffer = create; if (!world.disposed) app.dispose(); }
}, 10_000);

test("headless capture waits for validated geometry, retries once and refuses a persistent GPU fault", async () => {
    const app = await openGpuApp({ plugins: [editorWorld()] });
    const { device } = app.world.gpu;
    const proto = Object.getPrototypeOf(device) as GPUDevice;
    const create = proto.createBuffer;
    const bytes = await Bun.file(new URL("../authoring/first-drop.kex", import.meta.url)).text();
    try {
        const baseline = await renderRide(bytes);
        const remote = JSON.parse(bytes);
        remote.initial.position[0] = 100_000;
        await expect(renderRide(JSON.stringify(remote))).rejects.toThrow("precision budget");
        let attempts = 0, persistent = false;
        proto.createBuffer = function (descriptor) {
            if (descriptor.label === "Blitz spine walls vertices" && (attempts++ === 0 || persistent))
                return create.call(this, { ...descriptor, usage: 0 });
            return create.call(this, descriptor);
        };
        const recovered = await renderRide(bytes);
        expect(attempts).toBe(2);
        expect(recovered.png.equals(baseline.png)).toBe(true);
        attempts = 0; persistent = true;
        await expect(renderRide(bytes)).rejects.toThrow(/Blitz GPU:.*Buffer usages/s);
        expect(attempts).toBe(2);
    } finally { proto.createBuffer = create; app.dispose(); }
}, 20_000);

test("a final mesh registration failure rolls back and retries the validated revision", async () => {
    const app = await openGpuApp({ plugins: [editorWorld()] });
    const { world } = app, view = world.resource(BlitzView), meshes = world.resource(Meshes);
    const add = meshes.add;
    try {
        projectRideFrame(world, ride(100)); world.step(0);
        await view.pending?.task;
        meshes.add = ((mesh: Mesh) => {
            if (mesh.name === "Blitz spine walls") throw Error("registration fault");
            return add.call(meshes, mesh);
        }) as typeof add;
        world.step(0);
        expect(view.state.diagnostic).toContain("registration fault");
        expect(view.state.retry).toBe(true);
        expect([...meshes].some(m => m.name.startsWith("Blitz"))).toBe(false);
        expect([...world.query([MeshInstance])]).toHaveLength(0);
        meshes.add = add;
        expect(await settleBlitz(world)).toBeUndefined();
        expect([...world.query([MeshInstance])]).toHaveLength(14);
    } finally { meshes.add = add; app.dispose(); }
}, 10_000);
