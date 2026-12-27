import { MeshQuant, type Mesh } from "@dylanebert/shallot/mesh";
import { octEncode, packUnorm2 } from "@dylanebert/shallot/utils";
import type { World } from "@dylanebert/shallot";
import * as d from "typegpu/data";
import { type Vec3 } from "../path/path";
import { BLITZ_WALL_ERROR, type BlitzAssembly, type TrackPart } from "./blitz";

const vertexSchema = d.vec4u, positionSchema = d.vec2u, indexSchema = d.u32;
const quantStride = d.sizeOf(MeshQuant) / d.sizeOf(d.f32);
export const WallBasis = d.struct({ origin: d.vec4f, right: d.vec4f, up: d.vec4f });
export const WallInput = d.struct({ basis: WallBasis, boxes: d.arrayOf(d.f32, 12) });
export const wallSection = (corners: number) => d.arrayOf(d.vec4f, corners);
export const blitzCountSlots = 9; // Two sweeps, six end pieces and a shared tie.
export const blitzPublicationBytes = (1+blitzCountSlots)*4; // Stamp followed by source counts.
export const blitzStampTableBytes = 256*4;
export const blitzFrameOffset = (alignment: number) => Math.ceil(blitzPublicationBytes/alignment)*alignment;
const fail = (why: string): never => { throw new Error(`Blitz mesh: ${why}`); };

type Size = readonly [vertices: number, indices: number, quantRows: number];
export const schemas = ([vertices, indices, quantRows]: Size) => [
    d.arrayOf(vertexSchema, vertices), d.arrayOf(positionSchema, vertices),
    d.arrayOf(indexSchema, indices), d.arrayOf(MeshQuant, quantRows),
] as const;
export const wallSize = (frames: number, edges: number): Size => [frames * edges * 2, (frames - 1) * edges * 6, frames];
const partSize = (part: TrackPart): Size => [part.positions.length / 3, part.indices.length, 1];

/** Preflight the entire publication before allocating any stream. Each quant row is addressed
 * by a 16-bit ID. Bound the buffers owned by one publication independently of the
 * device's per-buffer limits; submitted work may still hold retired buffers during growth. */
export function checkBlitzCapacity(assembly: BlitzAssembly,
    limits: Pick<GPUSupportedLimits, "maxBufferSize" | "maxStorageBufferBindingSize"> &
        Partial<Pick<GPUSupportedLimits, "minStorageBufferOffsetAlignment">>): number {
    const wallSizes = assembly.walls.map(wall => wallSize(assembly.frames.length, wall.profile.contours.flat().length));
    const sizes = [...wallSizes, ...[...new Set(assembly.parts.map(p => p.mesh))].map(partSize)];
    function checked(bytes: number) {
        if (bytes > Math.min(limits.maxBufferSize, limits.maxStorageBufferBindingSize))
            fail(`stream of ${bytes} bytes exceeds device storage capacity`);
        return bytes;
    }
    let retained = 0, temporary = 0;
    for (const size of sizes) {
        if (size[2] > 65536) fail("quantization table exceeds 16-bit addressing");
        for (const schema of schemas(size)) retained += checked(d.sizeOf(schema));
    }
    const rings = assembly.frames.length;
    const frames = checked(d.sizeOf(d.arrayOf(WallInput, rings)));
    const upload = frames + blitzFrameOffset(limits.minStorageBufferOffsetAlignment ?? 256);
    if (upload > limits.maxBufferSize) fail("frame upload exceeds device capacity");
    temporary += upload + blitzPublicationBytes + blitzCountSlots*4 + blitzStampTableBytes + 16;
    for (const [vertices] of wallSizes)
        temporary += checked(d.sizeOf(wallSection(vertices/rings))) + d.sizeOf(d.vec4u);
    const peak = retained + temporary;
    if (peak > 128 * 1024 ** 2) fail(`publication peak of ${peak} bytes exceeds 128 MiB`);
    return retained;
}

function pack(size: Size, visit: (quantRow: number, emit: (p: Vec3, n: Vec3) => void) => void,
    index: (dst: Uint32Array) => void) {
    const [v, p, i, q] = schemas(size);
    const vertices = new Uint32Array(d.sizeOf(v) / 4), position = new Uint32Array(d.sizeOf(p) / 4);
    const indices = new Uint32Array(d.sizeOf(i) / 4), quant = new Float32Array(d.sizeOf(q) / 4);
    const low = [Infinity, Infinity, Infinity], high = [-Infinity, -Infinity, -Infinity];
    const row: { p: Vec3; n: Vec3 }[] = [];
    let vertex = 0;
    for (let id = 0; id < size[2]; id++) {
        row.length = 0;
        const lo = [Infinity, Infinity, Infinity], hi = [-Infinity, -Infinity, -Infinity];
        visit(id, (p, n) => {
            row.push({ p, n });
            for (let a = 0; a < 3; a++) {
                lo[a] = Math.min(lo[a], p[a]); hi[a] = Math.max(hi[a], p[a]);
            }
        });
        const ext = hi.map((x, a) => x - lo[a]);
        const base = id * quantStride;
        quant.set([...lo, 0, ...ext, 0], base);
        const lane = (x: number, a: number) => ext[a] === 0 ? 0 : (x - quant[base + a]) / quant[base + 4 + a];
        for (const { p, n } of row) {
            const xy = packUnorm2(lane(p[0], 0), lane(p[1], 1));
            const z = packUnorm2(lane(p[2], 2), 0) & 65535;
            const zId = (z | (id << 16)) >>> 0;
            let error2 = 0;
            for (let a = 0; a < 3; a++) {
                const word = a === 0 ? xy & 65535 : a === 1 ? xy >>> 16 : z;
                const offset = quant[base + a], delta = Math.fround(Math.fround(word / 65535) * quant[base + 4 + a]);
                const value = Math.fround(offset + delta);
                error2 += (value - p[a]) ** 2;
                low[a] = Math.min(low[a], value); high[a] = Math.max(high[a], value);
            }
            if (!(error2 <= BLITZ_WALL_ERROR ** 2)) fail("packed position exceeds 0.25 mm precision budget");
            vertices[4 * vertex] = position[2 * vertex] = xy;
            vertices[4 * vertex + 1] = position[2 * vertex + 1] = zId;
            vertices[4 * vertex + 2] = octEncode(...n);
            vertex++;
        }
    }
    index(indices);
    const bounds: NonNullable<Mesh["bounds"]> = [
        (low[0] + high[0]) / 2, (low[1] + high[1]) / 2, (low[2] + high[2]) / 2,
        Math.hypot(...high.map((x, a) => x - low[a])) / 2 + BLITZ_WALL_ERROR,
    ];
    return { v, p, i, q, vertices, position, indices, quant, bounds };
}

export function packBlitzPart(part: TrackPart) {
    return pack(partSize(part), (_, emit) => {
        const { positions: p, normals: n } = part;
        for (let i = 0; i < p.length; i += 3) emit([p[i], p[i + 1], p[i + 2]], [n[i], n[i + 1], n[i + 2]]);
    }, indices => indices.set(part.indices));
}

export function mappedCopy(source: Uint32Array | Float32Array) {
    let bytes: Uint8Array | undefined = new Uint8Array(source.buffer, source.byteOffset, source.byteLength);
    return (buffer: { arrayBuffer: ArrayBuffer }) => {
        const data = bytes!;
        // TypeGPU keeps the initializer on the buffer after materialization.
        bytes = undefined;
        new Uint8Array(buffer.arrayBuffer).set(data);
    };
}

export function uploadBlitzMesh(world: World, name: string, packed: ReturnType<typeof pack>) {
    const { root } = world.gpu;
    const { v, p, i, q, indices, bounds } = packed;
    const indexCount = indices.length;
    // Mapped initialization copies stream bytes once; do not retain staging arrays in the mesh.
    const vertices = root.createBuffer(v, mappedCopy(packed.vertices))
        .$usage("storage").$name(`${name} vertices`);
    const position = root.createBuffer(p, mappedCopy(packed.position))
        .$usage("storage").$name(`${name} depth positions`);
    const index = root.createBuffer(i, mappedCopy(indices))
        .$usage("storage", "index").$name(`${name} indices`);
    const quant = root.createBuffer(q, mappedCopy(packed.quant))
        .$usage("storage").$name(`${name} quantization`);
    const buffers = [vertices, position, index, quant];
    const dispose = () => { for (const b of buffers) b.destroy(); };
    try {
        for (const b of buffers) void b.buffer;
    } catch (error) {
        dispose();
        throw error;
    }
    return { mesh: { name, vertices, position, indices: index, quant, indexBase: 0, indexCount, bounds }, dispose };
}
