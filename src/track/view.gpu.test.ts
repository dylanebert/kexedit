import { Meshes, MeshInstance, MeshMaterial, Transform } from "@dylanebert/shallot";
import { Orbit } from "@dylanebert/shallot/extras";
import type { Mesh, MeshHandle } from "@dylanebert/shallot/mesh";
import { MeshPreprocessSystem } from "@dylanebert/shallot/standard/rendering";
import { attachTexture, captureTexture } from "@dylanebert/shallot/rendering";
import { openGpuApp } from "@dylanebert/shallot/testing/gpu";
import { expect, test } from "bun:test";
import { EditorScene, editorWorld, projectRideFrame } from "../world";
import { createTransport } from "../transport";
import { motionFixture, level, straight } from "./fixture";
import { BlitzEmitSystem, BlitzView } from "./view";
import { resolveBlitz } from "./blitz";
import type { Vec3 } from "../path/path";

async function readBuffer(device: GPUDevice, source: GPUBuffer) {
    const buffer = device.createBuffer({ size: source.size, usage: GPUBufferUsage.MAP_READ | GPUBufferUsage.COPY_DST });
    try {
        const encoder = device.createCommandEncoder();
        encoder.copyBufferToBuffer(source, 0, buffer, 0, buffer.size);
        device.queue.submit([encoder.finish()]);
        await buffer.mapAsync(GPUMapMode.READ);
        return buffer.getMappedRange().slice(0);
    } finally { buffer.destroy(); }
}

async function streams(device: GPUDevice, mesh: Mesh) {
    const [v, p, i, q] = await Promise.all([mesh.vertices, mesh.position!, mesh.indices, mesh.quant!]
        .map(b => readBuffer(device, b.buffer)));
    const words = new Uint32Array(v), positions = new Uint32Array(p), quant = new Float32Array(q);
    const point = (vertex: number): Vec3 => {
        const xy = words[vertex*4], z = words[vertex*4 + 1], base = (z >>> 16) * 12;
        if (positions[vertex*2] !== xy || positions[vertex*2+1] !== z) throw Error("depth and main positions disagree");
        const decode = (word: number, axis: number) => quant[base + axis] + word / 65535 * quant[base + axis + 4];
        return [decode(xy & 65535, 0), decode(xy >>> 16, 1), decode(z & 65535, 2)];
    };
    const normal = (vertex: number): Vec3 => {
        const w = words[vertex*4 + 2];
        let x = ((w << 16) >> 16) / 32767, y = (w >> 16) / 32767;
        const z = 1 - Math.abs(x) - Math.abs(y);
        if (z < 0) [x, y] = [(1 - Math.abs(y)) * Math.sign(x), (1 - Math.abs(x)) * Math.sign(y)];
        const length = Math.hypot(x, y, z);
        return [x/length, y/length, z/length];
    };
    return { point, normal, indices: new Uint32Array(i), vertices: words.length / 4 };
}

const error = (a: Vec3, b: Vec3) => Math.hypot(a[0]-b[0], a[1]-b[1], a[2]-b[2]);

test("Dawn publishes authored Blitz streams, retains them on playback, and retires stale sweeps", async () => {
    const app = await openGpuApp({ plugins: [editorWorld()] });
    const { world } = app, { device } = world.gpu;
    const view = world.resource(BlitzView), scene = world.resource(EditorScene), meshes = world.resource(Meshes);
    const angle = 0.72, c = Math.cos(angle), s = Math.sin(angle);
    // Constant pitch transports normals out of XY; independent analytic X rotation.
    const ride = motionFixture(24, t => [[0, 2 + s*t/2, -c*t/2], [Math.sin(angle/2), 0, 0, Math.cos(angle/2)]], 0);
    const publish = (trajectory = ride) => projectRideFrame(world, {
        trajectory, length: 200, lanes: { pitch: [], yaw: [], roll: [], speed: [] },
    });
    const draw = async () => { world.step(0); await world.frameFence; };
    const handles = () => [...world.query([MeshInstance])].map(eid => world.storage(MeshInstance).mesh.get(eid) as MeshHandle);
    let last: Mesh | undefined;
    device.pushErrorScope("validation");
    try {
        attachTexture(world, scene.camera, { width: 256, height: 192 });
        publish();
        const abort = { name: "abort after Blitz compute", group: "draw" as const,
            after: [BlitzEmitSystem], before: [MeshPreprocessSystem],
            update() { throw Error("abort Blitz draw"); },
        };
        world.addSystem(abort);
        try { expect(() => world.step(0)).toThrow("abort Blitz draw"); }
        finally { world.removeSystem(abort); }
        expect(view.emitters).toHaveLength(2);
        const pending = [...meshes].find(m => m.name === "Blitz rail walls")!;
        for (const stream of [pending.vertices, pending.position!, pending.indices]) {
            expect(new Uint32Array(await readBuffer(device, stream.buffer)).every(word => word === 0)).toBe(true);
        }
        await draw();
        expect(view.state.diagnostic).toBeUndefined();
        expect([...meshes].find(m => m.name === pending.name)).toBe(pending);
        expect(view.emitters).toHaveLength(0);
        expect(view.parts.size).toBe(7);
        expect(view.paints.size).toBe(3);
        expect(new Set([...view.paints.values()].map(p => p.material)).size).toBe(3);
        const assembly = resolveBlitz(ride);
        const visible = [...world.query([MeshInstance])];
        expect(visible).toHaveLength(assembly.parts.length + 2);
        const captured = await captureTexture(world, scene.camera);
        const old = handles();
        for (const eid of visible) world.remove(eid, MeshInstance);
        await draw();
        const hidden = await captureTexture(world, scene.camera);
        expect(captured.rgba.filter((v, i) => Math.abs(v - hidden.rgba[i]) > 12).length).toBeGreaterThan(100);
        visible.forEach((eid, i) => world.add(eid, MeshInstance, { mesh: old[i] }));

        for (const { owner, profile } of assembly.walls) {
            const mesh = [...meshes].find(m => m.name === `Blitz ${owner} walls`)!;
            const { vertices, indices, point, normal } = await streams(device, mesh);
            const edges = profile.contours.flat();
            expect(vertices).toBe(25 * 2 * edges.length);
            expect(indices.length).toBe(24 * 6 * edges.length); // no generated caps
            let worstPosition = 0, worstNormal = 0, minFacing = Infinity;
            const outward: Vec3[] = [];
            for (let ring = 0; ring < 25; ring++) for (let e = 0; e < edges.length; e++) {
                const edge = edges[e];
                const [x1, y1] = profile.points[edge.from], [x2, y2] = profile.points[edge.to];
                const vertex = (ring * edges.length + e) * 2;
                for (let corner = 0; corner < 2; corner++) {
                    const [x, y] = corner ? [x2, y2] : [x1, y1], [nx, ny] = edge.normals[corner];
                    const i = vertex + corner;
                    worstPosition = Math.max(worstPosition, error(point(i), [x, 2 + s*ring/2 + c*y, -c*ring/2 + s*y]));
                    worstNormal = Math.max(worstNormal, error(normal(i), [nx, c*ny, s*ny]));
                    outward[i] = [y2-y1, c*(x1-x2), s*(x1-x2)];
                }
            }
            for (let i = 0; i < indices.length; i += 3) {
                const a = point(indices[i]), b = point(indices[i+1]), d = point(indices[i+2]);
                const u = b.map((x, j) => x-a[j]), v = d.map((x, j) => x-a[j]);
                minFacing = Math.min(minFacing, outward[indices[i]].reduce((sum, n, j) => {
                    const k = (j+1)%3, l = (j+2)%3;
                    return sum + n*(u[k]*v[l]-u[l]*v[k]);
                }, 0));
            }
            expect(worstPosition).toBeLessThan(0.000025);
            expect(worstNormal).toBeLessThan(0.00008);
            expect(minFacing).toBeGreaterThan(0);
        }
        const transform = world.storage(Transform), material = world.storage(MeshMaterial);
        for (const [i, part] of assembly.parts.entries()) {
            const mesh = meshes.get(view.parts.get(part.mesh)!.handle)!;
            const eid = visible[i+2];
            expect(old[i+2]).toBe(view.parts.get(part.mesh)!.handle);
            expect(material.material.get(eid)).toBe(view.paints.get(part.owner)!.material);
            const actual = [transform.translation.x.get(eid), transform.translation.y.get(eid), transform.translation.z.get(eid)] as const;
            expect(error(actual, part.frame.position)).toBeLessThan(0.000002);
            if (i > 3 && i < assembly.parts.length-3) continue; // repeated placements share this same stream
            const packed = await streams(device, mesh);
            expect([...packed.indices]).toEqual([...part.mesh.indices]);
            let p = 0, n = 0;
            for (let j = 0; j < packed.vertices; j++) {
                p = Math.max(p, error(packed.point(j), part.mesh.positions.slice(j*3, j*3+3) as unknown as Vec3));
                n = Math.max(n, error(packed.normal(j), part.mesh.normals.slice(j*3, j*3+3) as unknown as Vec3));
            }
            expect(p).toBeLessThan(0.000025);
            expect(n).toBeLessThan(0.00008);
        }
        const transport = createTransport();
        transport.bind(world);
        transport.scrub(12);
        world.storage(Orbit).yaw.set(scene.camera, 1.4);
        await draw();
        expect(handles()).toEqual(old);
        expect(meshes.get(old[0]!)!.vertices.destroyed).toBe(false);
        const rigid = [...view.parts.values()];
        const sweep = meshes.get(old[0]!)!;
        const replaced = visible.at(-1)!;
        world.destroy(replaced);
        const unrelated = world.create();
        expect(unrelated).toBe(replaced);
        publish(straight(10, "stalled")); await draw();
        expect(world.exists(unrelated)).toBe(true);
        expect(world.has(unrelated, MeshInstance)).toBe(false);
        expect(handles().length).toBeLessThan(old.length);
        expect(meshes.has(old[0]!)).toBe(false);
        expect(sweep.vertices.destroyed).toBe(true);
        expect([...view.parts.values()]).toEqual(rigid);
        publish(); await draw();
        expect(handles()).toHaveLength(old.length);
        for (const invalid of [straight(0), motionFixture(10, t => [[0, 0, t], level])]) {
            publish(invalid); await draw();
            expect(handles()).toEqual([]);
            expect(view.state.diagnostic).toMatch(/nonempty|advance/);
        }
        transport.scrub(0);
        transport.setPlaying(true);
        world.step(0.02);
        await world.frameFence;
        expect(transport.snapshot()!.playhead).toBeCloseTo(2, 5);
        expect(handles()).toEqual([]);
        transport.setPlaying(false);
        // Abort after the first sweep has been registered; retry the same input
        // on the next step rather than publishing half a ride for one frame.
        const create = device.createBuffer;
        device.createBuffer = function (descriptor) {
            if (descriptor.label === "Blitz spine walls depth positions") throw new RangeError("mapped allocation probe");
            return create.call(this, descriptor);
        };
        try {
            publish(); await draw();
            expect(handles()).toEqual([]);
            expect([...meshes].some(m => m.name.startsWith("Blitz") && m.name.endsWith("walls"))).toBe(false);
            expect(view.state.diagnostic).toContain("mapped allocation probe");
        } finally { device.createBuffer = create; }
        await draw();
        expect(view.state.diagnostic).toBeUndefined();
        expect(handles()).toHaveLength(old.length);
        last = meshes.get(handles()[0]!);
        expect(last?.vertices.destroyed).toBe(false);
    } finally {
        const error = await device.popErrorScope();
        app.dispose();
        expect(error).toBeNull();
    }
    expect(last?.vertices.destroyed).toBe(true);
    expect(view.parts.size).toBe(0);
}, 20_000);

test("Dawn: 7.5 km GPU wall streams fit capacity and retain packed precision", async () => {
    const app = await openGpuApp({ plugins: [editorWorld()] });
    const { world } = app, { device, adapter } = world.gpu;
    const count = 30_000, pitch = 0.32, c = Math.cos(pitch), s = Math.sin(pitch);
    const ride = motionFixture(count, t => [[0, 1, -t/4], [Math.sin(pitch/2), 0, 0, Math.cos(pitch/2)]],
        0, "complete", t => t/4);
    device.pushErrorScope("out-of-memory");
    device.pushErrorScope("validation");
    try {
        projectRideFrame(world, { trajectory: ride, length: count, lanes: { pitch: [], yaw: [], roll: [], speed: [] } });
        const start = performance.now();
        world.step(0);
        await world.frameFence;
        const elapsed = performance.now() - start;
        expect(world.resource(BlitzView).state.diagnostic).toBeUndefined();
        const meshes = [...world.resource(Meshes)].filter(m => m.name.startsWith("Blitz"));
        const bytes = meshes.reduce((total, m) => total + m.vertices.buffer.size + m.position!.buffer.size +
            m.indices.buffer.size + m.quant!.buffer.size, 0);
        expect(bytes).toBe(123_965_136);
        let worst = 0;
        for (const { owner, profile } of resolveBlitz(ride).walls) {
            const mesh = meshes.find(m => m.name === `Blitz ${owner} walls`)!;
            const position = new Uint32Array(await readBuffer(device, mesh.position!.buffer));
            const quant = new Float32Array(await readBuffer(device, mesh.quant!.buffer));
            const corners = profile.contours.flatMap(contour => contour.flatMap(({ from, to }) => [profile.points[from], profile.points[to]]));
            let i = 0;
            for (let ring = 0; ring <= count; ring++) for (const [x, y] of corners) {
                const xy = position[i++], z = position[i++], base = (z >>> 16) * 12;
                const decode = (word: number, axis: number) => Math.fround(quant[base + axis] +
                    Math.fround(Math.fround(word / 65535)*quant[base + axis + 4]));
                worst = Math.max(worst, Math.hypot(decode(xy & 65535, 0)-x, decode(xy >>> 16, 1)-(1+c*y),
                    decode(z & 65535, 2)-(s*y-ring/4)));
            }
        }
        console.info(`Blitz GPU 7.5 km (${adapter?.identity}): ${bytes} output bytes, ${elapsed.toFixed(1)} ms publication, ${worst*1000} mm worst decoded error`);
        expect(worst).toBeLessThan(0.00025);
    } finally {
        const validation = await device.popErrorScope(), memory = await device.popErrorScope();
        app.dispose();
        expect(validation).toBeNull();
        expect(memory).toBeNull();
    }
}, 20_000);
