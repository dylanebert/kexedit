import { rotate, slerp, type Quat, type Vec3 } from "../path/path";
import { tickAt, type Trajectory } from "../trajectory/trajectory";
import rail from "./assets/ModernRail.json";
import spine from "./assets/ModernSpine_1.json";
import railStart from "./assets/ModernRail_StartCap.json";
import railEnd from "./assets/ModernRail_EndCap.json";
import spineStart from "./assets/ModernSpine_1_StartCap.json";
import spineEnd from "./assets/ModernSpine_1_EndCap.json";
import tieStart from "./assets/Modern_StartTie.json";
import tieEnd from "./assets/Modern_EndTie.json";
import tie from "./assets/ModernTie_Med.json";

export type BlitzOwner = "rail" | "spine" | "tie";

export interface TrackFrame {
    readonly position: Vec3;
    readonly rotation: Quat;
    /** Meters on the sampled rail reference, relative to the start cut. */
    readonly distance: number;
}

export interface TrackProfile {
    /** Cross-section coordinates as [x, y] in meters. */
    readonly points: readonly (readonly number[])[];
    /** CCW in local XY; the two authored [nx, ny] normals belong to from/to respectively. */
    readonly contours: readonly (readonly {
        readonly from: number;
        readonly to: number;
        readonly normals: readonly (readonly number[])[];
    }[])[];
}

/** Static opaque indexed triangles in metres; flat XYZ arrays, CCW front faces. */
export interface TrackPart {
    readonly positions: readonly number[];
    readonly normals: readonly number[];
    readonly indices: readonly number[];
}

export interface BlitzAssembly {
    /** Local +X right, +Y up, −Z forward. Both cuts are included. */
    readonly frames: readonly TrackFrame[];
    /** Tick-end frames eligible for wall-only thinning near a stop. */
    readonly nearStop?: ReadonlySet<TrackFrame>;
    /** Emit walls only, with the authored corner normals. Along −Z, one outward quad
     * is (later.from, later.to, earlier.to, earlier.from) around its perimeter. */
    readonly walls: readonly { readonly owner: BlitzOwner; readonly profile: TrackProfile }[];
    /** Mesh objects are shared; each placement uses a frame directly, without recentering. */
    readonly parts: readonly { readonly owner: BlitzOwner; readonly mesh: TrackPart; readonly frame: TrackFrame }[];
}

const walls = [{ owner: "rail", profile: rail }, { owner: "spine", profile: spine }] as const;
const radius = Math.max(...walls.flatMap(({ profile }) => profile.points.map(([x, y]) => Math.hypot(x, y))));
const edgeLength = Math.max(...walls.flatMap(({ profile }) => profile.contours.flat().map(({ from, to }) => {
    const [x, y] = profile.points[from], [u, v] = profile.points[to];
    return Math.hypot(x - u, y - v);
})));
const fail = (why: string): never => { throw new Error(`Blitz track: ${why}`); };
const lerp = (a: Vec3, b: Vec3, u: number): Vec3 => [
    a[0] + u * (b[0] - a[0]), a[1] + u * (b[1] - a[1]), a[2] + u * (b[2] - a[2]),
];
const unit = ([x, y, z, w]: Quat): Quat => {
    const n = Math.hypot(x, y, z, w);
    return [x / n, y / n, z / n, w / n];
};
const dot = (a: Vec3, b: Vec3) => a[0]*b[0] + a[1]*b[1] + a[2]*b[2];
export const rotationAngle = (a: Quat, b: Quat) => {
    const difference = Math.hypot(...a.map((v, i) => v - b[i]));
    const sum = Math.hypot(...a.map((v, i) => v + b[i]));
    return 4 * Math.atan2(Math.min(difference, sum), Math.max(difference, sum));
};
const noAdvance = "rail reference does not advance along both frame directions";

/** Maximum triangulated wall error in metres relative to the published tick interpolant,
 * not the solver's integration error or Float32 publication error. */
export const BLITZ_WALL_ERROR = 0.00025;
export const BLITZ_SHORT_STRIP = BLITZ_WALL_ERROR / 2;

// At 56 edges, a ring with two corners per edge plus six indices per quad
// costs about 126 MiB at this limit (float32 XYZ/normal and uint32 indices).
// The limit leaves room for over five minutes of 100 Hz unsubdivided motion.
const MAX_WALL_FRAMES = 32_768;
// About 8 km at legacy spacing; bound rigid instances separately from wall rings.
const MAX_REPEAT_TIES = 8_192;

/** Bind an inclusive tick cut of a validated trajectory, defaulting to the entire solved prefix.
 * Heart position is linear and attitude follows the shortest arc within each tick.
 * Apply the signed offset in local +Y, including at inverted frames. An omitted
 * offset uses the legacy visual drop (HEART_BASE); solver loss and COM are untouched.
 * Stations measure chord lengths on the sampled offset reference, not heart distance.
 */
export function bindBlitzFrames(trajectory: Trajectory, cut?: readonly [number, number]): TrackFrame[] {
    return bindFrames(trajectory, cut);
}

function bindFrames(trajectory: Trajectory, cut?: readonly [number, number], nearStop?: Set<TrackFrame>): TrackFrame[] {
    const [start, end] = cut ?? [0, trajectory.header.endTick];
    if (!Number.isInteger(start) || !Number.isInteger(end) || start < 0 || end > trajectory.header.endTick || start >= end)
        fail(`expected a nonempty tick cut within solved ticks 0–${trajectory.header.endTick}`);
    const offset = trajectory.header.constants.heartToRail ?? -1.1;
    // Each rotated point contributes chord error <= (|offset| + radius) * delta² / 8.
    // Triangulating the bilinear quad adds at most |rotatedEdgeEnd - rotatedEdgeStart|/4,
    // or edgeLength * delta / 4. Budget half the error to each, with delta = angle / steps.
    const rotationPerStep = Math.min(
        Math.sqrt(4 * BLITZ_WALL_ERROR / (Math.abs(offset) + radius)),
        2 * BLITZ_WALL_ERROR / edgeLength,
    );
    // Allow a few Float32 quaternion ulps of attitude drift only when the
    // published heart position and station are unchanged.
    // Compare against the retained frame so small changes cannot accumulate unchecked.
    const dwellAngle = Math.min(2 ** -21, BLITZ_WALL_ERROR / (4 * (Math.abs(offset) + radius)));
    // At this speed one tick of travel fits inside the short-strip allowance.
    const stopSpeed = BLITZ_SHORT_STRIP * trajectory.header.rate;
    const slow = (speed: number) => speed >= 0 && speed <= stopSpeed;
    const subdivisions = new Uint16Array(end - start);
    const first = tickAt(trajectory, start), firstRotation = unit(first.rotation);
    let framesNeeded = 1, previous = first, previousRotation = firstRotation, retainedRotation = firstRotation;
    for (let tick = start + 1; tick <= end; tick++) {
        const next = tickAt(trajectory, tick), rotation = unit(next.rotation);
        const dwell = slow(previous.speed) && slow(next.speed) && previous.distance === next.distance &&
            next.position.every((v, i) => v === previous.position[i]);
        const angle = rotationAngle(previousRotation, rotation);
        previous = next;
        previousRotation = rotation;
        if (dwell) {
            if (!(rotationAngle(retainedRotation, rotation) <= dwellAngle)) fail(noAdvance);
            continue;
        }
        const steps = Math.max(1, Math.ceil(angle / rotationPerStep));
        if (!Number.isFinite(steps) || steps > 4096) fail(`surface sampling budget exceeded at tick ${tick}`);
        framesNeeded += steps;
        if (framesNeeded > MAX_WALL_FRAMES) fail(`wall frame budget exceeded (${MAX_WALL_FRAMES} frames) at tick ${tick}`);
        subdivisions[tick - start - 1] = steps;
        retainedRotation = rotation;
    }
    if (framesNeeded === 1) fail(noAdvance);

    const frames: TrackFrame[] = [];
    function append(heart: Vec3, rotation: Quat) {
        const up = rotate(rotation, [0, 1, 0]);
        const position: Vec3 = [heart[0] + offset*up[0], heart[1] + offset*up[1], heart[2] + offset*up[2]];
        const previous = frames.at(-1);
        let distance = 0;
        if (previous) {
            const chord: Vec3 = [position[0] - previous.position[0], position[1] - previous.position[1], position[2] - previous.position[2]];
            distance = previous.distance + Math.hypot(...chord);
            if (!Number.isFinite(distance) || distance <= previous.distance ||
                !(dot(chord, rotate(previous.rotation, [0, 0, -1])) > 0 && dot(chord, rotate(rotation, [0, 0, -1])) > 0))
                fail(noAdvance);
        }
        frames.push({ position, rotation, distance });
    }
    let a = first, qa = firstRotation;
    append(a.position, qa);
    for (let tick = start + 1; tick <= end; tick++) {
        const b = tickAt(trajectory, tick), qb = unit(b.rotation);
        const steps = subdivisions[tick - start - 1];
        if (steps) {
            for (let i = 1; i < steps; i++) {
                const u = i / steps;
                append(lerp(a.position, b.position, u), slerp(qa, qb, u));
            }
            append(b.position, qb);
            if (slow(b.speed)) nearStop?.add(frames[frames.length-1]);
        }
        a = b;
        qa = qb;
    }
    return frames;
}

/** Interpolate a placement on the bound rail polyline; never clamp or extrapolate. */
export function frameAtTrackDistance(frames: readonly TrackFrame[], distance: number): TrackFrame {
    const last = frames.at(-1);
    if (!last || !(distance >= 0 && distance <= last.distance))
        return fail("station outside the bound rail reference");
    let lo = 0, hi = frames.length - 1;
    while (hi - lo > 1) {
        const mid = Math.floor((lo + hi) / 2);
        if (frames[mid].distance <= distance) lo = mid;
        else hi = mid;
    }
    const a = frames[lo], b = frames[hi];
    if (distance === a.distance) return a;
    if (distance === b.distance) return b;
    const u = (distance - a.distance) / (b.distance - a.distance);
    return { position: lerp(a.position, b.position, u), rotation: slerp(a.rotation, b.rotation, u), distance };
}

/** Resolve one medium Modern assembly. Failures have no partial result. */
export function resolveBlitz(trajectory: Trajectory, cut?: readonly [number, number]): BlitzAssembly {
    const nearStop = new Set<TrackFrame>();
    const frames = bindFrames(trajectory, cut, nearStop);
    const start = frames[0], end = frames[frames.length - 1];
    // Unity math.round uses nearest-even. Keep an even interval count (step LCM 2).
    const nominal = end.distance / 0.5;
    const intervals = Math.max(2, 2 * Math.floor((nominal + 0.5) / 2));
    if (intervals / 2 > MAX_REPEAT_TIES) fail(`tie placement budget exceeded (${MAX_REPEAT_TIES} repeating ties)`);
    const parts: BlitzAssembly["parts"][number][] = [
        { owner: "tie", mesh: tieStart, frame: start },
        { owner: "rail", mesh: railStart, frame: start },
        { owner: "spine", mesh: spineStart, frame: start },
    ];
    for (let i = 1; i < intervals; i += 2) {
        parts.push({ owner: "tie", mesh: tie, frame: frameAtTrackDistance(frames, end.distance * (i / intervals)) });
    }
    parts.push(
        { owner: "tie", mesh: tieEnd, frame: end },
        { owner: "rail", mesh: railEnd, frame: end },
        { owner: "spine", mesh: spineEnd, frame: end },
    );
    return { frames, nearStop, walls, parts };
}
