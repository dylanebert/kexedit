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
    prepare: (frame: RideFrame) => () => Release) {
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
        commit = prepare(next.frame);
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
export const BlitzView = { create(world: World) {
    const view = {
        ride: -1, emitters: [] as ((world: World) => void)[], state: {} as State,
        parts: new Map<TrackPart, RegisteredMesh>(),
        paints: new Map<BlitzOwner, MaterialHandle>(),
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
const linear = (v: number) => v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;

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

function submit(world: World, view: View, assembly: BlitzAssembly,
    walls: ReturnType<typeof prepareBlitzWall>[], parts: Map<TrackPart, ReturnType<typeof packBlitzPart>>) {
    const entities: EntityRef[] = [], sweeps: RegisteredMesh[] = [];
    const release = () => {
        view.emitters.length = 0;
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
        for (const owner of ["rail", "spine", "tie"] as const) if (!view.paints.has(owner)) {
            // Legacy authored RGB swatch is interpreted as sRGB; Shallot takes linear RGB.
            const [r, g, b, a] = assembly.swatches[owner];
            view.paints.set(owner, world.resource(Materials).add(StandardMaterial({
                baseColor: [linear(r), linear(g), linear(b), a], perceptualRoughness: 0.5,
            })));
        }
        for (const [part, packed] of parts) view.parts.set(part, register(world, uploadBlitzMesh(world, "Blitz rigid part", packed)));
        assembly.walls.forEach(({ owner }, i) => {
            const wall = allocateBlitzWall(world, `Blitz ${owner} walls`, walls[i]);
            const mesh = register(world, wall);
            view.emitters.push(wall.emit);
            sweeps.push(mesh);
            place(owner, mesh.handle);
        });
        for (const { owner, mesh, frame } of assembly.parts) place(owner, view.parts.get(mesh)!.handle, frame);
        return release;
    } catch (error) {
        release();
        throw error;
    }
}

export const BlitzSyncSystem: System = {
    // Publish before draw derives transforms and MeshPreprocessSystem reads instances.
    name: "KexEditBlitzSync", group: "simulation",
    update(world) {
        const view = world.resource(BlitzView);
        if (!world.gpu.device) return;
        syncBlitz(view.state, () => revision(world, view.ride), ({ trajectory }) => {
            const assembly = resolveBlitz(trajectory);
            checkBlitzCapacity(assembly, world.gpu.device.limits);
            const walls = assembly.walls.map(({ profile }) => prepareBlitzWall(assembly.frames, profile));
            const parts = new Map<TrackPart, ReturnType<typeof packBlitzPart>>();
            for (const { mesh } of assembly.parts) if (!view.parts.has(mesh) && !parts.has(mesh))
                parts.set(mesh, packBlitzPart(mesh));
            return () => submit(world, view, assembly, walls, parts);
        });
    },
};

export const BlitzEmitSystem: System = {
    name: "KexEditBlitzEmit", group: "draw", before: [MeshPreprocessSystem],
    update(world) {
        const { emitters } = world.resource(BlitzView);
        if (!emitters.length) return;
        for (const emit of emitters) emit(world);
        world.onFrameSubmit(() => { emitters.length = 0; });
    },
};

export const BlitzPlugin: Plugin = {
    name: "KexEditBlitz", dependencies: [RidePlugin, StandardRenderingPlugin], systems: [BlitzSyncSystem, BlitzEmitSystem],
    initialize: initializeBlitzWalls,
};
