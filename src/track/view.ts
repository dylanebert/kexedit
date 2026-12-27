import { Materials, Meshes, MeshInstance, MeshMaterial, StandardMaterial, Transform,
    type EntityRef, type Plugin, type System, type World } from "@dylanebert/shallot";
import type { Mesh, MeshHandle } from "@dylanebert/shallot/mesh";
import { MeshPreprocessSystem, StandardRenderingPlugin, type MaterialHandle } from "@dylanebert/shallot/standard/rendering";
import { RideExecutions, RideHeader, RidePlugin, type RideFrame } from "../ride";
import { resolveBlitz, type BlitzAssembly, type BlitzOwner, type TrackPart, type TrackFrame } from "./blitz";
import { blitzCountSlots, blitzFrameOffset, blitzPublicationBytes, blitzStampTableBytes,
    checkBlitzCapacity, packBlitzPart, uploadBlitzMesh } from "./mesh";
import { prepareBlitzFrames } from "./wall-frames";
import { allocateBlitzWall, bindBlitzFrames, bindBlitzGate, initializeBlitzWalls, inputStride, vecStride } from "./wall-gpu";

function revision(world: World, eid: number) {
    const frame = world.exists(eid) && world.has(eid, RideHeader) ? world.resource(RideExecutions).get(eid) : undefined;
    return { frame, generation: frame?.pathSource?.generation() ?? 0 };
}
type Revision = { frame?: RideFrame; generation: number };
const same = (a: Revision | undefined, b: Revision) => a?.frame === b.frame && a?.generation === b.generation;
type Release = () => void;
type State = { seen?: Revision; release?: Release; diagnostic?: string; retry?: boolean };

/** A changed revision invalidates the previous draw, even when the replacement fails.
 * A transient submission failure gets one retry; deterministic refusals wait for a new input. */
export function syncBlitz(state: State, current: () => Revision,
    prepare: (frame: RideFrame, canRetry: boolean) => () => Release) {
    const next = current(), unchanged = same(state.seen, next);
    if (unchanged && !state.retry) return;
    state.release?.();
    state.release = undefined;
    state.seen = next;
    state.diagnostic = undefined;
    state.retry = false;
    if (!next.frame) return;
    let commit: () => Release;
    try {
        commit = prepare(next.frame, !unchanged);
    } catch (error) {
        state.diagnostic = String(error);
        return;
    }
    try {
        if (same(next, current())) {
            const release = commit();
            if (same(next, current())) {
                state.release = release;
                return;
            }
            release();
        }
        state.diagnostic = "Blitz track: publication changed during construction";
        state.seen = undefined;
    } catch (error) {
        state.diagnostic = String(error);
        state.retry = !unchanged;
    }
}

type RegisteredMesh = { handle: MeshHandle; release: Release };
type Staged = { mesh: Mesh; dispose: Release };
type Wall = ReturnType<typeof allocateBlitzWall>;
type Prepared = ReturnType<typeof prepareBlitzFrames>;
type Retained = { rings: number; walls: Wall[]; registered: RegisteredMesh[]; dispose: Release;
    input: GPUBuffer; publication: GPUBuffer; frames: GPUBindGroup; gate: ReturnType<typeof bindBlitzGate>; stamp: number };
type Pending = {
    assembly: BlitzAssembly; bounds: NonNullable<Mesh["bounds"]>[]; warm: boolean; canRetry: boolean; run: () => void;
    task?: Promise<void>; ready?: true; error?: string; cancelled: boolean; discard?: Release;
    pool?: Retained; parts: Map<TrackPart, Staged>;
};
const owners = ["rail", "spine", "tie"] as const;
export const BlitzView = { create(world: World) {
    const view = {
        ride: -1, pending: undefined as Pending | undefined, state: {} as State,
        pool: undefined as Retained | undefined, counts: undefined as GPUBuffer | undefined,
        stamp: 0, stampTable: undefined as GPUBuffer | undefined, expected: undefined as GPUBuffer | undefined,
        instances: [] as EntityRef[], warmCounts: undefined as Release | undefined,
        parts: new Map<TrackPart, RegisteredMesh>(),
        slots: new Map<TrackPart, number>(),
        paints: new Map<BlitzOwner, MaterialHandle>(),
        style: {} as TrackStyle,
    };
    world.onDispose(() => {
        view.state.release?.();
        view.warmCounts?.();
        view.pool?.dispose();
        view.pool = undefined;
        for (const part of view.parts.values()) part.release();
        view.counts?.destroy(); view.expected?.destroy(); view.stampTable?.destroy();
        view.instances.length = 0;
        view.parts.clear();
        view.paints.clear();
        view.state = {};
    });
    return view;
} };

type View = ReturnType<typeof BlitzView.create>;
export type TrackStyle = Partial<Record<BlitzOwner, readonly [number, number, number]>>;
const defaultSwatch = [0.48, 0.16, 0.18] as const;
const linear = (v: number) => v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
const baseColor = ([r, g, b]: readonly [number, number, number]): [number, number, number, number] =>
    [linear(r), linear(g), linear(b), 1];

/** Update the existing material rows, including those shared by closures. */
export function setBlitzStyle(world: World, style: TrackStyle = {}) {
    const view = world.resource(BlitzView);
    for (const owner of owners) {
        const handle = view.paints.get(owner);
        if (!handle) continue;
        const before = view.style[owner] ?? defaultSwatch, after = style[owner] ?? defaultSwatch;
        if (before.some((value, i) => value !== after[i]))
            world.resource(Materials).update(handle, { baseColor: baseColor(after) });
    }
    view.style = style;
}

function register(world: World, mesh: Mesh): RegisteredMesh {
    const registry = world.resource(Meshes), handle = registry.add(mesh);
    return { handle, release: () => { if (!world.disposed) registry.remove(handle); } };
}

function trim(world: World, view: View, length = 0) {
    while (view.instances.length > length) {
        const eid = world.resolve(view.instances.pop()!);
        if (eid) world.destroy(eid);
    }
}

function placeAssembly(world: World, view: View, assembly: BlitzAssembly, bounds: Pending["bounds"]) {
    for (const owner of owners) if (!view.paints.has(owner)) {
        view.paints.set(owner, world.resource(Materials).add(StandardMaterial({
            baseColor: baseColor(view.style[owner] ?? defaultSwatch), perceptualRoughness: 0.5,
        })));
    }
    const transform = world.storage(Transform), instance = world.storage(MeshInstance), material = world.storage(MeshMaterial);
    let at = 0;
    function place(owner: BlitzOwner, mesh: MeshHandle, frame?: TrackFrame, cullBounds?: NonNullable<Mesh["bounds"]>) {
        const ref = view.instances[at], eid = ref && world.resolve(ref);
        const paint = view.paints.get(owner)!;
        if (!eid) {
            const created = world.create();
            view.instances[at] = world.ref(created);
            world.add(created, Transform, frame && { translation: frame.position, rotation: frame.rotation });
            world.add(created, MeshInstance, { mesh, cullBounds });
            world.add(created, MeshMaterial, paint);
        } else {
            if (!world.has(eid, MeshInstance)) world.add(eid, MeshInstance, { mesh, cullBounds });
            else {
                if (instance.mesh.get(eid) !== mesh) instance.mesh.set(eid, mesh);
                if (cullBounds) instance.cullBounds.set(eid, ...cullBounds);
            }
            if (!world.has(eid, MeshMaterial) || material.material.get(eid) !== paint.material)
                world.add(eid, MeshMaterial, paint);
            if (frame) {
                transform.translation.set(eid, ...frame.position);
                transform.rotation.set(eid, ...frame.rotation);
            }
        }
        at++;
    }
    // The culler reads instance bounds, so a translated or reshaped sweep
    // does not have to replace its mesh or invalidate the mesh registry.
    assembly.walls.forEach(({ owner }, i) => place(owner, view.pool!.registered[i].handle, undefined, bounds[i]));
    for (const { owner, mesh, frame } of assembly.parts) place(owner, view.parts.get(mesh)!.handle, frame);
    trim(world, view, at);
}

function retain(world: World, view: View, assembly: BlitzAssembly, input: Prepared): Retained {
    const { device } = world.gpu;
    const rings = input.rings, offset = input.rows.byteOffset;
    const walls: Wall[] = [], registered: RegisteredMesh[] = [], buffers: GPUBuffer[] = [];
    const dispose = () => {
        for (const mesh of registered) mesh.release();
        for (const wall of walls) wall.dispose();
        for (const buffer of buffers) buffer.destroy();
    };
    try {
        const frameUpload = device.createBuffer({ label: "Blitz frame upload", size: offset+rings*inputStride*4,
            usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_SRC | GPUBufferUsage.COPY_DST });
        buffers.push(frameUpload);
        const publication = device.createBuffer({ label: "Blitz producer publication", size: blitzPublicationBytes,
            usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_DST });
        buffers.push(publication);
        const frames = bindBlitzFrames(world, frameUpload, rings, offset);
        const gate = bindBlitzGate(world, publication, view.expected!, view.counts!);
        assembly.walls.forEach(({ owner }, i) => {
            const { bounds, corners } = input.walls[i];
            walls.push(allocateBlitzWall(world, `Blitz ${owner} walls`, rings, corners, i,
                bounds, { buffer: view.counts!, offset: i*4 }));
        });
        return { rings, walls, registered, dispose, input: frameUpload, publication, frames, gate, stamp: 0 };
    } catch (error) { dispose(); throw error; }
}

function emit(world: World, view: View, pool: Retained, input: Prepared) {
    const { device } = world.gpu;
    const { rings, rows } = input;
    // One queue write updates the stamp, topology counts and frames together.
    // If it fails validation without throwing, the producer can only copy the
    // old stamp; the draw gate then rejects the entire assembly.
    const header = new Uint32Array(rows.buffer, 0, 1+blitzCountSlots);
    header[0] = pool.stamp;
    input.walls.forEach(({ corners }, i) => { header[1+i] = (rings-1)*(corners.length/vecStride)*3; });
    for (const [mesh, slot] of view.slots) header[1+slot] = mesh.indices.length;
    device.queue.writeBuffer(pool.input, 0, rows.buffer as ArrayBuffer);
    const encoder = device.createCommandEncoder({ label: "Blitz wall publication" });
    for (const wall of pool.walls) wall.encode(encoder, pool.frames, rings);
    encoder.copyBufferToBuffer(pool.input, 0, pool.publication, 0, blitzPublicationBytes);
    device.queue.submit([encoder.finish()]);
}

/** The producer submits before preprocessing but uses a separate encoder so
 * its error scopes cannot catch unrelated renderer errors. The renderer only
 * consumes the commit stamp copied after both walls finish emitting. */
function stage(world: World, view: View, assembly: BlitzAssembly, canRetry: boolean, input: Prepared) {
    const stamp = (view.stamp+1) >>> 0;
    const warm = stamp !== 0 && !!view.pool && input.rings <= view.pool.rings;
    view.stamp = stamp || 1; // A wrap starts with an empty producer publication.
    const pending: Pending = {
        assembly, bounds: input.walls.map(wall => wall.bounds), canRetry, warm, parts: new Map(), cancelled: false,
        run() {
            const { device } = world.gpu;
            device.pushErrorScope("internal");
            device.pushErrorScope("out-of-memory");
            device.pushErrorScope("validation");
            let syncError: string | undefined;
            pending.discard = () => {
                pending.pool?.dispose(); pending.pool = undefined;
                for (const mesh of pending.parts.values()) mesh.dispose();
                pending.parts.clear(); pending.discard = undefined;
            };
            try {
                if (!warm) for (const { mesh } of assembly.parts) {
                    if (!view.slots.has(mesh)) view.slots.set(mesh, view.slots.size+assembly.walls.length);
                    if (!view.parts.has(mesh) && !pending.parts.has(mesh)) {
                        const part = uploadBlitzMesh(world, "Blitz rigid part", packBlitzPart(mesh));
                        pending.parts.set(mesh, { ...part, mesh: { ...part.mesh,
                            indirectIndexCount: { buffer: view.counts!, offset: view.slots.get(mesh)!*4 } } });
                    }
                }
                if (!warm) pending.pool = retain(world, view, assembly, input);
                const pool = pending.pool ?? view.pool!;
                pool.stamp = stamp || 1;
                emit(world, view, pool, input);
            } catch (error) { syncError = String(error); }
            const scopes = [device.popErrorScope(), device.popErrorScope(), device.popErrorScope()];
            pending.task = (async () => {
                let failure = syncError;
                try {
                    const errors = await Promise.all(scopes);
                    const gpuError = errors.find(error => error !== null);
                    if (gpuError) failure ??= gpuError.message || gpuError.constructor.name || "WebGPU rejected construction";
                } catch (error) { failure ??= String(error); }
                if (pending.cancelled || failure) pending.discard?.();
                else pending.ready = true;
                pending.error = failure;
            })();
        },
    };
    if (warm) placeAssembly(world, view, assembly, pending.bounds);
    else {
        trim(world, view);
        view.pool?.dispose(); view.pool = undefined;
    }
    view.pending = pending;
    return () => {
        pending.cancelled = true;
        pending.discard?.();
        pending.ready = undefined;
        if (view.pending === pending) view.pending = undefined;
    };
}

function publish(world: World, view: View, pending: Pending) {
    const pool = pending.pool!;
    const parts = new Map<TrackPart, RegisteredMesh>();
    try {
        for (const wall of pool.walls) pool.registered.push(register(world, wall.mesh));
        for (const [key, part] of pending.parts) {
            const registered = register(world, part.mesh);
            parts.set(key, { handle: registered.handle, release: () => { registered.release(); part.dispose(); } });
        }
        for (const [key, part] of parts) view.parts.set(key, part);
        view.pool = pool;
        placeAssembly(world, view, pending.assembly, pending.bounds);
        pending.pool = undefined; pending.parts.clear(); pending.discard = undefined;
    } catch (error) {
        for (const [key, part] of parts) { part.release(); view.parts.delete(key); pending.parts.delete(key); }
        view.pool = undefined;
        pending.discard?.();
        throw error;
    }
}

export const BlitzSyncSystem: System = {
    name: "KexEditBlitzSync", group: "simulation",
    update(world) {
        const view = world.resource(BlitzView);
        if (!world.gpu.device) return;
        view.warmCounts?.(); view.warmCounts = undefined;
        syncBlitz(view.state, () => revision(world, view.ride), ({ trajectory }, canRetry) => {
            const assembly = resolveBlitz(trajectory);
            checkBlitzCapacity(assembly, world.gpu.device.limits);
            const input = prepareBlitzFrames(assembly, blitzFrameOffset(world.gpu.device.limits.minStorageBufferOffsetAlignment));
            return () => stage(world, view, assembly, canRetry, input);
        });
        if (!view.state.seen?.frame || view.state.diagnostic) trim(world, view);
        const pending = view.pending;
        if (!pending || (!pending.ready && !pending.error)) return;
        view.pending = undefined;
        view.state.release = undefined;
        if (pending.ready) {
            try {
                if (!pending.warm) publish(world, view, pending);
                return;
            } catch (error) { view.state.diagnostic = `Blitz publication: ${String(error)}`; }
        } else view.state.diagnostic = `Blitz GPU: ${pending.error}`;
        trim(world, view);
        view.pool?.dispose(); view.pool = undefined;
        view.state.retry = pending.canRetry;
    },
};

export const BlitzEmitSystem: System = {
    name: "KexEditBlitzEmit", group: "draw", before: [MeshPreprocessSystem],
    update(world) {
        const view = world.resource(BlitzView), pending = view.pending;
        if (!pending || pending.task || !same(view.state.seen, revision(world, view.ride))) return;
        if (pending.warm) pending.run();
        else world.onFrameSubmit(() => {
            if (!pending.cancelled && same(view.state.seen, revision(world, view.ride))) pending.run();
        });
    },
};

/** Revision cutoff for this draw: ride publishers in draw must precede this gate. */
export const BlitzGateSystem: System = {
    name: "KexEditBlitzGate", group: "draw", after: [BlitzEmitSystem], before: [MeshPreprocessSystem],
    update(world) {
        const view = world.resource(BlitzView);
        const pool = view.pool;
        if (!pool || !view.instances.length) return;
        const encoder = world.frameEncoder()!, stamp = pool.stamp;
        if (!same(view.state.seen, revision(world, view.ride))) {
            encoder.clearBuffer(view.counts!);
            return;
        }
        // Derive the desired stamp from immutable GPU data. A second queue
        // write could fail with the frame upload and leave both stamps stale.
        for (let i = 0; i < 4; i++)
            encoder.copyBufferToBuffer(view.stampTable!, ((stamp >>> (8*i)) & 255)*4, view.expected!, i*4, 4);
        pool.gate(encoder);
    },
};

/** Headless capture has no next animation frame to publish acknowledgements or retries. */
export async function settleBlitz(world: World) {
    const view = world.resource(BlitzView);
    while (!world.disposed && (view.pending || view.state.retry || !same(view.state.seen, revision(world, view.ride)))) {
        await view.pending?.task;
        if (world.disposed) return;
        world.step(0);
    }
    if (!world.disposed) return view.state.diagnostic;
}

export const BlitzPlugin: Plugin = {
    name: "KexEditBlitz", dependencies: [RidePlugin, StandardRenderingPlugin],
    systems: [BlitzSyncSystem, BlitzEmitSystem, BlitzGateSystem],
    initialize(world) {
        initializeBlitzWalls(world);
        const { device } = world.gpu;
        if (!device) return;
        // 0.10.2 warms the standard count pipeline only when its registry
        // already contains a count source. No entity draws this mesh.
        const view = world.resource(BlitzView);
        const buffer = view.counts = device.createBuffer({ label: "Blitz draw counts", size: blitzCountSlots*4,
            usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_DST });
        view.expected = device.createBuffer({ label: "Blitz expected stamp", size: 16,
            usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_DST });
        view.stampTable = device.createBuffer({ label: "Blitz stamp bytes", size: blitzStampTableBytes,
            usage: GPUBufferUsage.COPY_SRC, mappedAtCreation: true });
        new Uint32Array(view.stampTable.getMappedRange()).forEach((_, i, words) => { words[i] = i; });
        view.stampTable.unmap();
        const warm = uploadBlitzMesh(world, "Count pipeline warmup", packBlitzPart({
            positions: [0,0,0], normals: [0,1,0], indices: [0,0,0],
        }));
        try {
            const mesh = register(world, { ...warm.mesh, indirectIndexCount: { buffer } });
            view.warmCounts = () => { mesh.release(); warm.dispose(); };
        } catch (error) { warm.dispose(); throw error; }
    },
};
