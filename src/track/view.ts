import { Materials, Meshes, MeshInstance, MeshMaterial, StandardMaterial, Transform,
    type EntityRef, type Plugin, type System, type World } from "@dylanebert/shallot";
import type { Mesh, MeshHandle } from "@dylanebert/shallot/mesh";
import { MeshPreprocessSystem, StandardRenderingPlugin, type MaterialHandle } from "@dylanebert/shallot/standard/rendering";
import { RideExecutions, RideHeader, RidePlugin, type RideFrame } from "../ride";
import { resolveBlitz, type BlitzAssembly, type BlitzOwner, type TrackPart, type TrackFrame } from "./blitz";
import { checkBlitzCapacity, packBlitzPart, uploadBlitzMesh } from "./mesh";
import { allocateBlitzWall, initializeBlitzWalls, prepareBlitzWall } from "./wall-gpu";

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
type Pending = {
    assembly: BlitzAssembly; canRetry: boolean;
    run: () => void; task?: Promise<void>; ready?: { walls: Staged[]; parts: Map<TrackPart, Staged> };
    error?: string; cancelled: boolean; discard?: Release;
};
export const BlitzView = { create(world: World) {
    const view = {
        ride: -1, pending: undefined as Pending | undefined, state: {} as State,
        parts: new Map<TrackPart, RegisteredMesh>(),
        paints: new Map<BlitzOwner, MaterialHandle>(),
        style: {} as TrackStyle,
    };
    world.onDispose(() => {
        view.state.release?.();
        for (const part of view.parts.values()) part.release();
        view.parts.clear();
        view.paints.clear();
        view.state = {};
    });
    return view;
} };

type View = ReturnType<typeof BlitzView.create>;
export type TrackStyle = Partial<Record<BlitzOwner, readonly [number, number, number]>>;
const owners = ["rail", "spine", "tie"] as const;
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

function register(world: World, { mesh, dispose }: { mesh: Mesh; dispose: Release }): RegisteredMesh {
    const registry = world.resource(Meshes);
    try {
        const handle = registry.add(mesh);
        return { handle, release: () => {
            if (!world.disposed) registry.remove(handle);
            dispose();
        } };
    } catch (error) {
        dispose();
        throw error;
    }
}

function publish(world: World, view: View, assembly: BlitzAssembly, { walls, parts }: NonNullable<Pending["ready"]>) {
    const entities: EntityRef[] = [], sweeps: RegisteredMesh[] = [], rigid = new Map<TrackPart, RegisteredMesh>();
    const release = () => {
        if (!world.disposed) for (const ref of entities) {
            const eid = world.resolve(ref);
            if (eid) world.destroy(eid);
        }
        for (const mesh of sweeps) mesh.release();
    };
    function place(owner: BlitzOwner, mesh: MeshHandle, frame?: TrackFrame) {
        const eid = world.create();
        entities.push(world.ref(eid));
        world.add(eid, Transform, frame && { translation: frame.position, rotation: frame.rotation });
        world.add(eid, MeshInstance, { mesh });
        world.add(eid, MeshMaterial, view.paints.get(owner)!);
    }
    try {
        for (const owner of owners) if (!view.paints.has(owner)) {
            view.paints.set(owner, world.resource(Materials).add(StandardMaterial({
                baseColor: baseColor(view.style[owner] ?? defaultSwatch), perceptualRoughness: 0.5,
            })));
        }
        for (const [part, staged] of parts) rigid.set(part, register(world, staged));
        assembly.walls.forEach(({ owner }, i) => {
            const mesh = register(world, walls[i]);
            sweeps.push(mesh);
            place(owner, mesh.handle);
        });
        for (const { owner, mesh, frame } of assembly.parts) place(owner, (rigid.get(mesh) ?? view.parts.get(mesh))!.handle, frame);
        for (const [part, registered] of rigid) view.parts.set(part, registered);
        return release;
    } catch (error) {
        release();
        for (const part of rigid.values()) part.release();
        disposeStaged({ walls, parts });
        throw error;
    }
}

function disposeStaged({ walls, parts }: NonNullable<Pending["ready"]>) {
    for (const mesh of walls) mesh.dispose();
    for (const mesh of parts.values()) mesh.dispose();
}

/** Scope only Blitz allocations, encoding and submission. The host draw uses a separate
 * encoder and finishes outside these scopes. Never expose an unacknowledged mesh to it. */
function stage(world: World, view: View, assembly: BlitzAssembly, canRetry: boolean,
    walls: ReturnType<typeof prepareBlitzWall>[], parts: Map<TrackPart, ReturnType<typeof packBlitzPart>>) {
    const pending: Pending = {
        assembly, canRetry, cancelled: false,
        run() {
            const { device } = world.gpu;
            const staged = { walls: [] as ReturnType<typeof allocateBlitzWall>[], parts: new Map<TrackPart, Staged>() };
            pending.discard = () => { disposeStaged(staged); pending.discard = undefined; };
            device.pushErrorScope("internal");
            device.pushErrorScope("out-of-memory");
            device.pushErrorScope("validation");
            let syncError: string | undefined;
            try {
                for (const [part, packed] of parts) staged.parts.set(part, uploadBlitzMesh(world, "Blitz rigid part", packed));
                const encoder = device.createCommandEncoder({ label: "Blitz wall publication" });
                assembly.walls.forEach(({ owner }, i) => {
                    const wall = allocateBlitzWall(world, `Blitz ${owner} walls`, walls[i]);
                    staged.walls.push(wall);
                    wall.emit(encoder);
                });
                device.queue.submit([encoder.finish()]);
            } catch (error) { syncError = String(error); }
            // Pop synchronously, before any other system can issue GPU calls.
            const scopes = [device.popErrorScope(), device.popErrorScope(), device.popErrorScope()];
            pending.task = (async () => {
                let failure = syncError;
                try {
                    const errors = await Promise.all(scopes);
                    const gpuError = errors.find(error => error !== null);
                    if (gpuError) failure ??= gpuError.message || gpuError.constructor.name || "WebGPU rejected construction";
                }
                catch (error) { failure ??= String(error); }
                walls.length = 0; parts.clear();
                if (pending.cancelled || failure) pending.discard?.();
                else {
                    for (const wall of staged.walls) wall.releaseInputs();
                    pending.ready = staged;
                }
                pending.error = failure;
            })();
        },
    };
    view.pending = pending;
    return () => {
        pending.cancelled = true;
        pending.discard?.();
        pending.ready = undefined;
        if (view.pending === pending) view.pending = undefined;
    };
}

export const BlitzSyncSystem: System = {
    // Publish before draw derives transforms and MeshPreprocessSystem reads instances.
    name: "KexEditBlitzSync", group: "simulation",
    update(world) {
        const view = world.resource(BlitzView);
        if (!world.gpu.device) return;
        syncBlitz(view.state, () => revision(world, view.ride), ({ trajectory }, canRetry) => {
            const assembly = resolveBlitz(trajectory);
            checkBlitzCapacity(assembly, world.gpu.device.limits);
            const walls = assembly.walls.map(({ profile }) => prepareBlitzWall(assembly.frames, profile));
            const parts = new Map<TrackPart, ReturnType<typeof packBlitzPart>>();
            for (const { mesh } of assembly.parts) if (!view.parts.has(mesh) && !parts.has(mesh))
                parts.set(mesh, packBlitzPart(mesh));
            return () => stage(world, view, assembly, canRetry, walls, parts);
        });
        const pending = view.pending;
        if (!pending || (!pending.ready && !pending.error)) return;
        view.pending = undefined;
        view.state.release = undefined;
        if (pending.ready) {
            const ready = pending.ready;
            pending.ready = pending.discard = undefined;
            try {
                view.state.release = publish(world, view, pending.assembly, ready);
                return;
            } catch (error) { view.state.diagnostic = `Blitz publication: ${String(error)}`; }
        } else view.state.diagnostic = `Blitz GPU: ${pending.error}`;
        view.state.retry = pending.canRetry;
    },
};

export const BlitzEmitSystem: System = {
    name: "KexEditBlitzEmit", group: "draw", before: [MeshPreprocessSystem],
    update(world) {
        const pending = world.resource(BlitzView).pending;
        if (!pending || pending.task) return;
        world.onFrameSubmit(() => { if (!pending.cancelled) pending.run(); });
    },
};

/** Headless capture has no next animation frame to publish acknowledgements or retries. */
export async function settleBlitz(world: World) {
    const view = world.resource(BlitzView);
    while (view.pending || view.state.retry) {
        await view.pending?.task;
        if (world.disposed) return;
        world.step(0);
    }
    return view.state.diagnostic;
}

export const BlitzPlugin: Plugin = {
    name: "KexEditBlitz", dependencies: [RidePlugin, StandardRenderingPlugin], systems: [BlitzSyncSystem, BlitzEmitSystem],
    initialize: initializeBlitzWalls,
};
