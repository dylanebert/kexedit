import type { Mesh } from "@dylanebert/shallot/mesh";
import { rotate } from "../path/path";
import { BLITZ_SHORT_STRIP, BLITZ_WALL_ERROR, rotationAngle, type BlitzAssembly, type TrackFrame, type TrackProfile } from "./blitz";
import { basisStride, f, flush, inputStride, minNormal, prepareBlitzWall, quantStride, rounding, vecStride } from "./wall-gpu";

function section(profile: TrackProfile) {
    let x = 0, y = 0, dx = 0, dy = 0, minEdge = Infinity, maxEdge = 0;
    const corners = new Float32Array(profile.contours.flatMap(edges => edges.flatMap(edge => {
        const [a, b] = profile.points[edge.from], [c, d] = profile.points[edge.to];
        const length = Math.hypot(c-a, d-b);
        minEdge = Math.min(minEdge, length); maxEdge = Math.max(maxEdge, length);
        for (const [u, v] of [[a,b], [c,d]]) {
            x = Math.max(x, Math.abs(f(u))); y = Math.max(y, Math.abs(f(v)));
            dx = Math.max(dx, Math.abs(u-f(u))); dy = Math.max(dy, Math.abs(v-f(v)));
        }
        return [a,b,...edge.normals[0],c,d,...edge.normals[1]];
    })));
    return { corners, x, y, dx, dy, radius: Math.hypot(x+dx, y+dy), minEdge, maxEdge };
}
const sections = new WeakMap<TrackProfile, ReturnType<typeof section>>();

// Upper bound on rounding a value of this magnitude to f32. Flush-to-zero
// near zero is handled separately in the interval arithmetic below.
const word = new Float32Array(1), bits = new Uint32Array(word.buffer);
const halfUlps = Float64Array.from({ length: 256 }, (_, e) => 2 ** (Math.max(1, e) - 151));
function halfUlp(magnitude: number) {
    word[0] = magnitude;
    return halfUlps[bits[0] >>> 23];
}

// Very short, forward strips can have no provable facing after packing. Thin
// only the wall rings, not the rail stations or rigid parts. Every omitted
// ring stays within this sweep bound of a retained ring, including at the cuts.
function wallRings({ frames, nearStop }: BlitzAssembly, radius: number) {
    if (!nearStop?.size) return frames;
    const sweep = (a: TrackFrame, b: TrackFrame) => radius * rotationAngle(a.rotation, b.rotation);
    const near = (a: TrackFrame, b: TrackFrame) => {
        const limit = BLITZ_SHORT_STRIP;
        return Math.abs(a.distance - b.distance) <= limit &&
            Math.hypot(...a.position.map((v, i) => v - b.position[i])) + sweep(a, b) <= limit;
    };
    const forward = (a: TrackFrame, b: TrackFrame) => {
        const chord = b.position.map((v, i) => v - a.position[i]);
        const along = (frame: TrackFrame) => rotate(frame.rotation, [0, 0, -1])
            .reduce((sum, v, i) => sum + v*chord[i], 0);
        return Math.min(along(a), along(b)) > sweep(a, b);
    };
    const end = frames.length - 1;
    const removable = (i: number, anchor: TrackFrame) => nearStop.has(frames[i]) && near(frames[i], anchor) &&
        forward(frames[i-1], frames[i]) && forward(frames[i], frames[i+1]);
    let tail = end;
    while (tail > 1 && removable(tail-1, frames[end])) tail--;
    const kept = [frames[0]];
    for (let i = 1; i < tail; i++) {
        if (!removable(i, kept[kept.length-1])) kept.push(frames[i]);
    }
    kept.push(frames[end]);
    return kept;
}

/** Prepare both walls in one frame walk. An inconclusive certificate is not
 * a refusal: reuse the exact interval and facing checks (and their quant rows). */
export function prepareBlitzFrames(assembly: BlitzAssembly, headerBytes = 0) {
    const { walls } = assembly;
    const plans = walls.map(({ profile }, i) => {
        const shape = sections.get(profile) ?? section(profile);
        sections.set(profile, shape);
        return { shape, offset: basisStride+i*6, uncertain: false, previousError: 0 };
    });
    const frames = wallRings(assembly, Math.max(...plans.map(p => p.shape.radius)));
    const rings = frames.length;
    const rows = new Float32Array(new ArrayBuffer(headerBytes+rings*inputStride*4), headerBytes);
    rows[3] = rings;
    const low = [Infinity, Infinity, Infinity], high = [-Infinity, -Infinity, -Infinity];
    let pos0 = frames[0].position, r0 = rotate(frames[0].rotation, [1,0,0]),
        u0 = rotate(frames[0].rotation, [0,1,0]), n0 = rotate(frames[0].rotation, [0,0,-1]);
    for (let ring = 0; ring < rings; ring++) {
        const { position: pos, rotation } = frames[ring];
        const r = rotate(rotation, [1,0,0]), u = rotate(rotation, [0,1,0]), n = rotate(rotation, [0,0,-1]);
        const base = ring*inputStride;
        for (let a = 0; a < 3; a++) {
            rows[base+a] = pos[a]; rows[base+vecStride+a] = r[a]; rows[base+2*vecStride+a] = u[a];
            low[a] = Math.min(low[a], pos[a]); high[a] = Math.max(high[a], pos[a]);
        }
        const x = pos[0]-pos0[0], y = pos[1]-pos0[1], z = pos[2]-pos0[2];
        const chord = Math.sqrt(x*x+y*y+z*z);
        const advance = Math.min(x*n[0]+y*n[1]+z*n[2], x*n0[0]+y*n0[1]+z*n0[2]);
        let change2 = 0;
        for (let a = 0; a < 3; a++) change2 += (r[a]-r0[a]) ** 2 + (u[a]-u0[a]) ** 2;
        const change = Math.sqrt(change2);
        for (const plan of plans) {
            if (plan.uncertain) continue;
            const { shape, offset: box } = plan;
            const q = base+box;
            let err2 = 0;
            for (let a = 0; a < 3; a++) {
                const origin = rows[base+a], rx = rows[base+vecStride+a], uy = rows[base+2*vecStride+a];
                const radius = shape.x*Math.abs(r[a]) + shape.y*Math.abs(u[a]);
                const start = origin-radius, offset = f(start);
                const scale = radius === 0 ? 0 : Math.max(2*radius+Math.abs(start-offset), minNormal);
                rows[q+a] = offset; rows[q+3+a] = scale;
                const drift = Math.abs(origin-pos[a]);
                const localError = shape.x*Math.abs(rx-r[a])+shape.y*Math.abs(uy-u[a]) +
                    shape.dx*Math.abs(r[a])+shape.dy*Math.abs(u[a]);
                // Both this box and the exact profile box lie within origin ± radius.
                // Their f32 low endpoint has at most `ulp` rounding; padding compensates
                // a downward round, so only rounding the scale can clip the high end.
                const ulp = halfUlp(Math.abs(origin)+radius+BLITZ_WALL_ERROR);
                const extent = Math.max(2*radius+ulp, minNormal)*(1+2**-24);
                const decode = rounding*extent + flush;
                // Include rounding the origin-minus-offset shift itself, in
                // addition to the oracle's interval around the rounded shift.
                const encode = rounding*(2*radius+ulp+extent+localError) + 2**-23*(radius+ulp) + flush;
                const lattice = extent/131070;
                // At the low endpoint the decoder rounds low ± decode. If that
                // interval stays inside the endpoint's rounding cell, it rounds
                // back to low; otherwise allow both rounds. This matters at 7.5 km.
                const smallerCell = halfUlp(Math.max(0, Math.abs(origin)-radius-ulp))/2;
                const lowError = decode < smallerCell ? ulp : 2*ulp + decode;
                const error = drift + localError + Math.max(lowError,
                    encode + lattice + 2*decode + ulp) + 1e-11;
                err2 += (radius === 0 ? drift + localError + flush : error) ** 2;
            }
            const error = Math.sqrt(err2);
            // For an ideal triangle the signed area divided by edge length²
            // is at least the longitudinal advance less the sweep of a point
            // (bounded by radius times the Frobenius norm of the basis change).
            // For the exact oracle allow BOTH center displacement and interval
            // radius, each <= error. The cross-product perturbation bound uses
            // the two largest side lengths, including the diagonal. The
            // last term also allows for projecting onto f32 basis directions
            // in the oracle instead of the ideal outward direction.
            const sweep = shape.radius * change, span = chord + sweep;
            const edgeError = 4 * Math.max(error, plan.previousError);
            const loss = edgeError * (2 + (2*span + edgeError)/shape.minEdge) +
                1e-6*(span + shape.maxEdge) + 1e-11;
            plan.uncertain = !(error <= BLITZ_WALL_ERROR && (!ring || advance-sweep > loss));
            plan.previousError = error;
        }
        pos0 = pos; r0 = r; u0 = u; n0 = n;
    }
    const center = low.map((v, a) => f((v+high[a])/2));
    const pathRadius = Math.hypot(...low.map((v, a) => Math.max(center[a]-v, high[a]-center[a])));
    return { rows, rings, walls: plans.map(({ shape, offset, uncertain }, i) => {
        const bounds: NonNullable<Mesh["bounds"]> = [center[0], center[1], center[2],
            (pathRadius + shape.radius + BLITZ_WALL_ERROR)*(1+2**-23)];
        if (uncertain) {
            const { quant } = prepareBlitzWall(frames, walls[i].profile);
            for (let ring = 0; ring < rings; ring++) {
                const base = ring*quantStride;
                const box = ring*inputStride+offset;
                for (let a = 0; a < 3; a++) {
                    rows[box+a] = quant[base+a];
                    rows[box+3+a] = quant[base+vecStride+a];
                }
            }
        }
        return { corners: shape.corners, bounds, exact: uncertain };
    }) };
}
