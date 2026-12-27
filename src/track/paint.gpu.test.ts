import { Materials, Meshes, MeshInstance, MeshMaterial, Transform } from "@dylanebert/shallot";
import type { MeshHandle } from "@dylanebert/shallot/mesh";
import { attachTexture, captureTexture } from "@dylanebert/shallot/rendering";
import { openGpuApp } from "@dylanebert/shallot/testing/gpu";
import { expect, test } from "bun:test";
import { loadHeadlessRideReader } from "../authoring/view-module-headless";
import { RideExecutions } from "../ride";
import { EditorScene, editorWorld, openSceneRide } from "../world";
import { BlitzView, settleBlitz } from "./view";

const style = { rail: [0.12, 0.62, 0.95], spine: [0.9, 0.26, 0.07], tie: [0.14, 0.75, 0.28] };

test("Dawn hosted paint updates the draw in place and resets without rebuilding", async () => {
    const fixture = await Bun.file(new URL("./paint-arc.kex", import.meta.url)).json();
    const read = await loadHeadlessRideReader();
    const app = await openGpuApp({ plugins: [editorWorld()] });
    const { world } = app, scene = world.resource(EditorScene);
    const view = world.resource(BlitzView), materials = world.resource(Materials);
    const draws = () => [...world.query([MeshInstance, MeshMaterial, Transform])].map(eid => {
        const handle = world.storage(MeshInstance).mesh.get(eid) as MeshHandle;
        const mesh = world.resource(Meshes).get(handle)!;
        return { eid, handle, mesh, buffers: [mesh.vertices, mesh.position, mesh.quant, mesh.indices],
            row: world.storage(MeshMaterial).material.get(eid) };
    });
    let reads = 0;
    const follow = (doc: object) => openSceneRide(world, text => { reads++; return read(text); }, JSON.stringify(doc), true);
    const pixels = async () => (await captureTexture(world, scene.camera)).rgba;
    const color = (owner: keyof typeof style) => [...materials.get(view.paints.get(owner)!)!.baseColor];
    try {
        attachTexture(world, scene.camera, { width: 640, height: 360 });
        follow(fixture);
        world.step(1 / 60);
        expect(await settleBlitz(world)).toBeUndefined();
        await world.frameFence;
        const original = await pixels(), before = draws();
        const frame = world.resource(RideExecutions).get(scene.ride);
        const [rail, spine, tie] = [color("rail"), color("spine"), color("tie")];
        expect(rail).toEqual(spine);
        expect(rail).toEqual(tie);
        const assertRetained = () => {
            expect(reads).toBe(1);
            expect(world.resource(RideExecutions).get(scene.ride)).toBe(frame);
            expect(view.pending).toBeUndefined();
            const after = draws();
            expect(after).toHaveLength(before.length);
            for (const [i, draw] of after.entries()) {
                expect(draw.eid).toBe(before[i].eid);
                expect(draw.handle).toBe(before[i].handle);
                expect(draw.mesh).toBe(before[i].mesh);
                expect(draw.buffers.every((buffer, j) => buffer === before[i].buffers[j])).toBe(true);
                expect(draw.row).toBe(before[i].row);
            }
        };
        follow({ ...fixture, style: { rail: style.rail } });
        world.step(0);
        const railOnly = await pixels();
        expect(railOnly).not.toEqual(original);
        expect(color("rail")[2]).toBeCloseTo(0.8900054, 6); // 0.95 sRGB in linear storage
        expect(color("spine")).toEqual(spine);
        expect(color("tie")).toEqual(tie);
        assertRetained();

        follow({ ...fixture, style });
        world.step(0);
        const recolored = await pixels();
        const colored = [0, 0, 0];
        for (let i = 0; i < recolored.length; i += 4) {
            if (recolored[i] === original[i] && recolored[i+1] === original[i+1] && recolored[i+2] === original[i+2]) continue;
            const [r, g, b] = recolored.subarray(i, i + 3);
            if (b > r + 30 && g > r + 20) colored[0]++;
            if (r > g + 45 && g > b + 12) colored[1]++;
            if (g > r + 30 && g > b + 20) colored[2]++;
        }
        for (const count of colored) expect(count).toBeGreaterThan(25);
        assertRetained();

        follow({ ...fixture, style: { spine: style.spine, tie: style.tie } });
        world.step(0);
        expect(color("rail")).toEqual(rail);
        assertRetained();
        follow(fixture);
        world.step(0);
        expect(await pixels()).toEqual(original);
        assertRetained();
    } finally { app.dispose(); }
}, 10_000);
