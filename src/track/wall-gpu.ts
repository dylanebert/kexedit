import { MeshQuant, encodePos, type Mesh } from "@dylanebert/shallot/mesh";
import { octEncodeNormal } from "@dylanebert/shallot/utils";
import { precompile, type World } from "@dylanebert/shallot";
import tgpu from "typegpu";
import * as d from "typegpu/data";
import { rotate, type Vec3 } from "../path/path";
import { BLITZ_WALL_ERROR, type TrackFrame, type TrackProfile } from "./blitz";
import { blitzCountSlots, mappedCopy, schemas, wallSection, wallSize, WallBasis, WallInput } from "./mesh";
const frameLayout = tgpu.bindGroupLayout({ frames: { storage: d.arrayOf(WallInput) } }).$idx(0);
const layout = tgpu.bindGroupLayout({
    corners: { storage: d.arrayOf(d.vec4f) }, size: { uniform: d.vec4u },
    quant: { storage: d.arrayOf(MeshQuant), access: "mutable" },
    vertices: { storage: d.arrayOf(d.vec4u), access: "mutable" },
    position: { storage: d.arrayOf(d.vec2u), access: "mutable" },
}).$idx(1);
const workgroup = 64;
const emit = tgpu.computeFn({ workgroupSize: [workgroup], in: { gid: d.builtin.globalInvocationId } })(input => {
    "use gpu";
    const stride = layout.$.size.x;
    const rings = d.u32(frameLayout.$.frames[0].basis.origin.w);
    const at = input.gid.x;
    if (at >= stride * rings) return;
    const ring = d.u32(at / stride);
    const corner = at % stride;
    const frame = frameLayout.$.frames[ring].basis;
    const c = layout.$.corners[corner];
    const box = layout.$.size.y;
    const values = frameLayout.$.frames[ring].boxes;
    const offset = d.vec3f(values[box], values[box+1], values[box+2]);
    const scale = d.vec4f(values[box+3], values[box+4], values[box+5], 0);
    const zero = d.vec4f(0);
    if (corner === 0) layout.$.quant[ring] = MeshQuant({ posOffset: d.vec4f(offset, 0), posScale: scale, uvScale: zero });
    // Work near zero until decode: adding the world origin here would quantize
    // distant vertices twice and could collapse a thin section.
    const relative = frame.origin.xyz.sub(offset).add(frame.right.xyz.mul(c.x).add(frame.up.xyz.mul(c.y)));
    const packed = encodePos(relative, ring, { posOffset: zero, posScale: scale, uvScale: zero });
    const normal = octEncodeNormal(frame.right.xyz.mul(c.z).add(frame.up.xyz.mul(c.w)));
    layout.$.position[at] = d.vec2u(packed);
    layout.$.vertices[at] = d.vec4u(packed.x, packed.y, normal, 0);
}).$name("BlitzEmitWalls");

export const f = Math.fround, vecStride = d.sizeOf(d.vec4f) / d.sizeOf(d.f32);
export const basisStride = d.sizeOf(WallBasis) / d.sizeOf(d.f32), quantStride = d.sizeOf(MeshQuant) / d.sizeOf(d.f32);
const fail = (why: string): never => { throw Error(`Blitz mesh: ${why}`); };
// Allow f32 contraction or separate operations, division error, and the
// half-way cases in WGSL unorm packing. Scale this before division so a
// nearly flat ring axis does not hide absolute error in the basis products.
export const rounding = 8 * 2 ** -24;
export const minNormal = 2 ** -126, flush = 8 * minNormal;

function facing(a: Float64Array, i: number, b: Float64Array, j: number,
    c: Float64Array, k: number, [nx, ny, nz]: Vec3) {
    const ux = b[j]-a[i], uy = b[j+1]-a[i+1], uz = b[j+2]-a[i+2];
    const vx = c[k]-a[i], vy = c[k+1]-a[i+1], vz = c[k+2]-a[i+2];
    // Each point lies within its stored radius. Bound the change in u × v
    // by |du||v| + |u||dv| + |du||dv| before projecting onto the outward normal.
    const du = a[i+3]+b[j+3], dv = a[i+3]+c[k+3];
    const error = du === 0 && dv === 0 ? 0 : (du*Math.sqrt(vx*vx + vy*vy + vz*vz) +
        dv*Math.sqrt(ux*ux + uy*uy + uz*uz) + du*dv)*Math.sqrt(nx*nx + ny*ny + nz*nz);
    return nx*(uy*vz-uz*vy) + ny*(uz*vx-ux*vz) + nz*(ux*vy-uy*vx) - error;
}

/** Prepare compact frame, section and quantization inputs, not mesh streams.
 * Validate precision and facing with two reusable rings of decoded position scratch. */
export function prepareBlitzWall(frames: readonly TrackFrame[], profile: TrackProfile) {
    const edges = profile.contours.flat(), count = edges.length * 2;
    const corners = new Float32Array(count * vecStride);
    // Shading needs both corners per edge, but validation only needs each referenced position once.
    const slots = new Map<number, number>();
    for (const [i, edge] of edges.entries()) for (let c = 0; c < 2; c++) {
        const index = c ? edge.to : edge.from;
        corners.set([...profile.points[index], ...edge.normals[c]], (i*2+c)*vecStride);
        if (!slots.has(index)) slots.set(index, slots.size);
    }
    const points = Array.from(slots.keys(), index => profile.points[index]);
    const xy = new Float32Array(points.flatMap(([x, y]) => [x, y]));
    const axes = new Float32Array(frames.length * basisStride), quant = new Float32Array(frames.length * quantStride);
    const lo = [Infinity, Infinity, Infinity], hi = [-Infinity, -Infinity, -Infinity];
    let row = new Float64Array(points.length*4), prev = new Float64Array(points.length*4);
    const pointError2 = new Float64Array(points.length), radius2 = new Float64Array(points.length);
    const directions = edges.map(({ from, to }) => ({
        a: slots.get(from)!*4, b: slots.get(to)!*4,
        dx: profile.points[to][1] - profile.points[from][1], dy: profile.points[from][0] - profile.points[to][0],
    }));
    const expected = (base: number, dx: number, dy: number): Vec3 => [
        dx * axes[base+vecStride] + dy * axes[base+2*vecStride],
        dx * axes[base+vecStride+1] + dy * axes[base+2*vecStride+1],
        dx * axes[base+vecStride+2] + dy * axes[base+2*vecStride+2],
    ];
    for (const [ring, { position, rotation }] of frames.entries()) {
        const right = rotate(rotation, [1, 0, 0]), up = rotate(rotation, [0, 1, 0]);
        const origin = position.map(f);
        const base = ring * basisStride;
        axes.set([...origin, 0, ...right, 0, ...up, 0], base);
        const q = ring * quantStride;
        pointError2.fill(0); radius2.fill(0);
        for (let a = 0; a < 3; a++) {
            const rAxis = right[a], uAxis = up[a], pos = position[a];
            let min = Infinity, max = -Infinity;
            for (let i = 0; i < points.length; i++) {
                const x = xy[i*2], y = xy[i*2+1];
                const local = x*rAxis + y*uAxis;
                min = Math.min(min, local); max = Math.max(max, local);
            }
            const low = f(origin[a] + min), padding = Math.abs(low - (origin[a] + min));
            quant[q+a] = low;
            const extent = max - min + padding;
            // A positive divisor must survive shader implementations that flush subnormals.
            quant[q+vecStride+a] = extent === 0 ? 0 : Math.max(extent, minNormal);
            const scale = quant[q+vecStride+a], rx = f(rAxis), uy = f(uAxis), shift = f(origin[a]-low);
            let lower = lo[a], upper = hi[a];
            for (let i = 0; i < points.length; i++) {
                const x = xy[i*2], y = xy[i*2+1];
                const u = rx*x, v = uy*y, relative = shift + u + v;
                const error = rounding*(Math.abs(shift) + Math.abs(u) + Math.abs(v) + scale) + flush;
                const first = scale === 0 ? 0 : Math.max(0, Math.min(65535, Math.ceil((relative-error)/scale*65535-0.5)));
                const last = scale === 0 ? 0 : Math.max(0, Math.min(65535, Math.floor((relative+error)/scale*65535+0.5)));
                const p0 = f(low + (scale*(first/65535 - rounding) - flush));
                const p1 = f(low + (scale*(last/65535 + rounding) + flush));
                const center = (p0+p1)/2;
                row[i*4+a] = center;
                const [px, py] = points[i], ideal = pos + px*rAxis + py*uAxis;
                pointError2[i] += Math.max(Math.abs(p0-ideal), Math.abs(p1-ideal)) ** 2;
                radius2[i] += ((p1-p0)/2) ** 2;
                lower = Math.min(lower, p0); upper = Math.max(upper, p1);
            }
            lo[a] = lower; hi[a] = upper;
        }
        for (let i = 0; i < points.length; i++) {
            if (!(pointError2[i] <= BLITZ_WALL_ERROR ** 2))
                fail(`packed position exceeds 0.25 mm precision budget at ring ${ring}`);
            row[i*4+3] = Math.sqrt(radius2[i]);
        }
        if (ring) for (let i = 0; i < directions.length; i++) {
            const { dx, dy, a, b } = directions[i];
            if (!(facing(row, a, row, b, prev, b, expected(base, dx, dy)) > 0 &&
                facing(row, a, prev, b, prev, a, expected(base-basisStride, dx, dy)) > 0))
                fail(`wall folds or collapses at ring ${ring}, edge ${i}`);
        }
        [prev, row] = [row, prev];
    }
    const bounds: NonNullable<Mesh["bounds"]> = [
        (lo[0]+hi[0])/2, (lo[1]+hi[1])/2, (lo[2]+hi[2])/2,
        Math.hypot(...hi.map((x, a) => x-lo[a])) / 2 + BLITZ_WALL_ERROR,
    ];
    return { axes, corners, quant, count, rings: frames.length, bounds };
}

const gateLayout = tgpu.bindGroupLayout({
    published: { storage: d.arrayOf(d.u32) }, expected: { storage: d.vec4u },
    counts: { storage: d.arrayOf(d.u32), access: "mutable" },
});
const gate = tgpu.computeFn({ workgroupSize: [16], in: { gid: d.builtin.globalInvocationId } })(input => {
    "use gpu";
    if (input.gid.x >= blitzCountSlots) return;
    const bytes = gateLayout.$.expected;
    const stamp = bytes.x | (bytes.y << 8) | (bytes.z << 16) | (bytes.w << 24);
    const i = input.gid.x;
    gateLayout.$.counts[i] = stamp === gateLayout.$.published[0] ? gateLayout.$.published[i+1] : d.u32(0);
}).$name("BlitzGateDrawCounts");

const Pipeline = { create(world: World) {
    const { root } = world.gpu;
    return { emit: root.unwrap(root.createComputePipeline({ compute: emit })),
        gate: root.unwrap(root.createComputePipeline({ compute: gate })) };
} };

export function initializeBlitzWalls(world: World) {
    if (!world.gpu.device) return;
    const pipeline = world.resource(Pipeline);
    precompile(world, "Blitz walls", () => [pipeline.emit]);
    precompile(world, "Blitz draw gate", () => [pipeline.gate]);
}

export const inputStride = d.sizeOf(WallInput) / d.sizeOf(d.f32);

export function bindBlitzFrames(world: World, buffer: GPUBuffer, rings: number, offset: number) {
    const { device, root } = world.gpu;
    return device.createBindGroup({ layout: root.unwrap(frameLayout), entries: [
        { binding: 0, resource: { buffer, offset, size: rings*inputStride*4 } },
    ] });
}

export function bindBlitzGate(world: World, published: GPUBuffer, expected: GPUBuffer, counts: GPUBuffer) {
    const { root } = world.gpu;
    const group = root.unwrap(root.createBindGroup(gateLayout, { published, expected, counts }));
    const { gate } = world.resource(Pipeline);
    return (encoder: GPUCommandEncoder) => {
        const label = "Blitz draw gate";
        const pass = encoder.beginComputePass({ label, timestampWrites: world.gpu.span?.(label) });
        pass.setPipeline(gate);
        pass.setBindGroup(0, group);
        pass.dispatchWorkgroups(1);
        pass.end();
    };
}

export function allocateBlitzWall(world: World, name: string, rings: number, section: Float32Array,
    wall: number, bounds: Mesh["bounds"], indirectIndexCount: NonNullable<Mesh["indirectIndexCount"]>) {
    const { root, device } = world.gpu;
    const count = section.length / vecStride;
    const [v, p, i, q] = schemas(wallSize(rings, count/2));
    if (Math.ceil(v.elementCount/workgroup) > device.limits.maxComputeWorkgroupsPerDimension)
        fail("wall dispatch exceeds device capacity");
    const vertices = root.createBuffer(v).$usage("storage").$name(`${name} vertices`);
    const position = root.createBuffer(p).$usage("storage").$name(`${name} depth positions`);
    const indices = root.createBuffer(i, ({ arrayBuffer }) => {
        const words = new Uint32Array(arrayBuffer);
        for (let a = 0; a < i.elementCount / 3; a += 2) {
            const b = a + count, j = a * 3;
            words[j] = b; words[j+1] = b+1; words[j+2] = a+1;
            words[j+3] = b; words[j+4] = a+1; words[j+5] = a;
        }
    }).$usage("storage", "index").$name(`${name} indices`);
    const quant = root.createBuffer(q).$usage("storage").$name(`${name} quantization`);
    const corners = root.createBuffer(wallSection(count), mappedCopy(section)).$usage("storage");
    const size = root.createBuffer(d.vec4u, d.vec4u(count, wall*6, 0, 0)).$usage("uniform");
    const buffers = [vertices, position, indices, quant, corners, size];
    const dispose = () => { for (const b of buffers) b.destroy(); };
    try {
        for (const b of buffers) void b.buffer;
        const binding = root.unwrap(root.createBindGroup(layout, { corners, quant, size, vertices, position }));
        const { emit: pipeline } = world.resource(Pipeline);
        const mesh: Mesh = { name, vertices, position, indices, quant, indexBase: 0, indexCount: i.elementCount,
            bounds, indirectIndexCount };
        return {
            mesh, dispose,
            encode(encoder: GPUCommandEncoder, frames: GPUBindGroup, active: number) {
                const pass = encoder.beginComputePass({ label: name, timestampWrites: world.gpu.span?.(name) });
                pass.setPipeline(pipeline);
                pass.setBindGroup(0, frames);
                pass.setBindGroup(1, binding);
                pass.dispatchWorkgroups(Math.ceil(active * count / workgroup));
                pass.end();
            },
        };
    } catch (error) { dispose(); throw error; }
}
