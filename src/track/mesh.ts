import { MeshQuant, type Mesh } from "@dylanebert/shallot/mesh";
import { octEncode, packUnorm2 } from "@dylanebert/shallot/utils";
import type { World } from "@dylanebert/shallot";
import * as d from "typegpu/data";
import { rotate, type Vec3 } from "../path/path";
import { BLITZ_WALL_ERROR, type BlitzAssembly, type TrackPart } from "./blitz";

const vertexSchema = d.vec4u, positionSchema = d.vec2u, indexSchema = d.u32;
const quantStride = d.sizeOf(MeshQuant) / d.sizeOf(d.f32);
const fail = (why: string): never => { throw new Error(`Blitz mesh: ${why}`); };

type Size = readonly [vertices: number, indices: number, quantRows: number];
const schemas = ([vertices, indices, quantRows]: Size) => [
    d.arrayOf(vertexSchema, vertices), d.arrayOf(positionSchema, vertices),
    d.arrayOf(indexSchema, indices), d.arrayOf(MeshQuant, quantRows),
] as const;
const wallSize = (frames: number, edges: number): Size => [frames * edges * 2, (frames - 1) * edges * 6, frames];
const partSize = (part: TrackPart): Size => [part.positions.length / 3, part.indices.length, 1];

/** Preflight the entire publication before allocating any stream. Each quant row is addressed
 * by a 16-bit ID. Bound aggregate memory independently of the device's per-buffer limits. */
export function checkBlitzCapacity(assembly: BlitzAssembly,
    limits: Pick<GPUSupportedLimits, "maxBufferSize" | "maxStorageBufferBindingSize">): number {
    const sizes = [
        ...assembly.walls.map(wall => wallSize(assembly.frames.length, wall.profile.contours.flat().length)),
        ...[...new Set(assembly.parts.map(p => p.mesh))].map(partSize),
    ];
    let total = 0;
    for (const size of sizes) {
        if (size[2] > 65536) fail("quantization table exceeds 16-bit addressing");
        for (const schema of schemas(size)) {
            const bytes = d.sizeOf(schema);
            if (bytes > Math.min(limits.maxBufferSize, limits.maxStorageBufferBindingSize))
                fail(`stream of ${bytes} bytes exceeds device storage capacity`);
            total += bytes;
        }
    }
    if (total > 128 * 1024 ** 2) fail(`publication of ${total} bytes exceeds 128 MiB`);
    return total;
}

function pack(size: Size, visit: (quantRow: number, emit: (p: Vec3, n: Vec3) => void) => void,
    index: (dst: Uint32Array) => void, checkRow?: (id: number, xyz: Float64Array) => void) {
    const [v, p, i, q] = schemas(size);
    const vertices = new Uint32Array(d.sizeOf(v) / 4), position = new Uint32Array(d.sizeOf(p) / 4);
    const indices = new Uint32Array(d.sizeOf(i) / 4), quant = new Float32Array(d.sizeOf(q) / 4);
    const low = [Infinity, Infinity, Infinity], high = [-Infinity, -Infinity, -Infinity];
    const row: { p: Vec3; n: Vec3 }[] = [];
    const xyz = checkRow && new Float64Array(size[0] / size[2] * 3);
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
        let k = 0;
        for (const { p, n } of row) {
            const xy = packUnorm2(lane(p[0], 0), lane(p[1], 1));
            const z = packUnorm2(lane(p[2], 2), 0) & 65535;
            const zId = (z | (id << 16)) >>> 0;
            let error2 = 0;
            for (let a = 0; a < 3; a++) {
                const word = a === 0 ? xy & 65535 : a === 1 ? xy >>> 16 : z;
                const offset = quant[base + a], delta = Math.fround(Math.fround(word / 65535) * quant[base + 4 + a]);
                const value = Math.fround(offset + delta);
                if (xyz) xyz[k++] = value;
                error2 += (value - p[a]) ** 2;
                low[a] = Math.min(low[a], value); high[a] = Math.max(high[a], value);
            }
            if (!(error2 <= BLITZ_WALL_ERROR ** 2)) fail("packed position exceeds 0.25 mm precision budget");
            vertices[4 * vertex] = position[2 * vertex] = xy;
            vertices[4 * vertex + 1] = position[2 * vertex + 1] = zId;
            vertices[4 * vertex + 2] = octEncode(...n);
            vertex++;
        }
        if (xyz) checkRow!(id, xyz);
    }
    index(indices);
    const bounds: NonNullable<Mesh["bounds"]> = [
        (low[0] + high[0]) / 2, (low[1] + high[1]) / 2, (low[2] + high[2]) / 2,
        Math.hypot(...high.map((x, a) => x - low[a])) / 2 + BLITZ_WALL_ERROR,
    ];
    return { v, p, i, q, vertices, position, indices, quant, bounds };
}

/** One quantization box per ring, not one per ride. Reused ring vertices share the
 * exact packed position at every joint and carry one authored normal per edge corner. */
export function packBlitzWall(frames: BlitzAssembly["frames"], profile: BlitzAssembly["walls"][number]["profile"]) {
    const edges = profile.contours.flat();
    const previous = new Float64Array(edges.length * 6);
    const outward = edges.map(({ from, to }): Vec3 => [
        profile.points[to][1] - profile.points[from][1], profile.points[from][0] - profile.points[to][0], 0,
    ]);
    function facing(a: Float64Array, i: number, b: Float64Array, j: number,
        c: Float64Array, k: number, [nx, ny, nz]: Vec3) {
        const ux = b[j]-a[i], uy = b[j+1]-a[i+1], uz = b[j+2]-a[i+2];
        const vx = c[k]-a[i], vy = c[k+1]-a[i+1], vz = c[k+2]-a[i+2];
        return nx*(uy*vz-uz*vy) + ny*(uz*vx-ux*vz) + nz*(ux*vy-uy*vx);
    }
    return pack(wallSize(frames.length, edges.length), (id, emit) => {
        const { position, rotation } = frames[id];
        for (const { from, to, normals } of edges) {
            for (let c = 0; c < 2; c++) {
                const [x, y] = profile.points[c === 0 ? from : to], [nx, ny] = normals[c];
                const [u, v, w] = rotate(rotation, [x, y, 0]);
                emit([position[0] + u, position[1] + v, position[2] + w], rotate(rotation, [nx, ny, 0]));
            }
        }
    }, indices => {
        const stride = edges.length * 2;
        for (let j = 0, i = 0; j < frames.length - 1; j++) for (let e = 0; e < stride; e += 2) {
            const a = j * stride + e, b = a + stride;
            indices[i++] = b; indices[i++] = b + 1; indices[i++] = a + 1;
            indices[i++] = b; indices[i++] = a + 1; indices[i++] = a;
        }
    }, (id, row) => {
        // A reference chord may advance while an inside rail folds back on tight turns.
        // Test the actual packed triangles against the two rings' outward edge directions.
        if (id > 0) for (let e = 0; e < edges.length; e++) {
            const a = 6 * e, b = a + 3;
            if (!(facing(row, a, row, b, previous, b, rotate(frames[id].rotation, outward[e])) > 0 &&
                facing(row, a, previous, b, previous, a, rotate(frames[id - 1].rotation, outward[e])) > 0))
                fail(`wall folds or collapses at ring ${id}, edge ${e}`);
        }
        previous.set(row);
    });
}

export function packBlitzPart(part: TrackPart) {
    return pack(partSize(part), (_, emit) => {
        const { positions: p, normals: n } = part;
        for (let i = 0; i < p.length; i += 3) emit([p[i], p[i + 1], p[i + 2]], [n[i], n[i + 1], n[i + 2]]);
    }, indices => indices.set(part.indices));
}

function mappedCopy(source: Uint32Array | Float32Array) {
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
