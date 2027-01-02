import { type Path, type PathHeader, readPath, type Vec3, type Quat } from "../path/path";
import { type ReadObservation, type Refusal, refusalExplanation } from "../trajectory/motion-types";
import { type Trajectory, type TrajectoryHeader, readTrajectory } from "../trajectory/trajectory";
import type { PrescriptionLanes } from "./prescriptions";

export interface SolvedRide {
    converted?: boolean;
    warning?: string;
    version: number;
    /** World translation of the entire scene. Camera, ticks, path and cars share local axes. */
    origin: Vec3;
    /** Authored length, including any unsolved tail. */
    length: number;
    trajectory: Trajectory;
    refusal?: Refusal;
    /** An initial-only refusal has no executable path. */
    path?: { generation: number; path: Path };
    /** Authored regions over the full length, independently of the solved prefix. */
    lanes: PrescriptionLanes;
    /** Copy the retained prefix's observations at a signed offset in meters (positive ahead).
     * Throws for an invalid offset or after disposal. A prepared reader owns
     * its samples and can still be used after disposal. */
    observe(offsetMeters?: number): ReadObservation;
    /** Place at a solved tick; noseward, wheelbase and local xyz offset are in metres.
     * No pose for a missing path or unsolved tick. Throws after disposal. */
    placeCar(tick: number, noseward: number, wheelbase: number, offset: Vec3): { position: Vec3; rotation: Quat } | undefined;
    /** Release the WASM publication. Copied streams and prepared readers remain usable. */
    dispose(): void;
}

type WireRefusal = Omit<Extract<Refusal, { lane: "forces" }>, "need" | "have">
    | Omit<Extract<Refusal, { lane: "energy" }>, "need" | "have">;
interface Header {
    converted: boolean;
    warning: string | null;
    version: number;
    length: number;
    origin: Vec3;
    trajectory: TrajectoryHeader;
    path: { generation: number; header: PathHeader } | null;
    refusal: (WireRefusal & { need: string; have: string }) | null;
}

// Blood owns publications behind opaque std.hot i64 handles.
type Handle = bigint;
interface ViewExports extends WebAssembly.Exports {
    memory: WebAssembly.Memory;
    view_input_alloc(length: number): number;
    view_input_free(pointer: number, length: number): void;
    view_solve(pointer: number, length: number): Handle;
    view_result_span(handle: Handle, stream: number): bigint;
    view_result_free(handle: Handle): void;
    view_car_pose(handle: Handle, tick: number, noseward: number, wheelbase: number, x: number, y: number, z: number): number;
    view_observations(handle: Handle, offset: number, output: number): bigint;
}

// An escaping trap poisons the whole instance, including other live handles.
// Detach before finally/finalization; neither may reenter a trapped allocator.
function session(module: WebAssembly.Module) {
    let live: ViewExports | undefined = new WebAssembly.Instance(module).exports as ViewExports;
    if (typeof live.__wasm_call_ctors === "function") live.__wasm_call_ctors();
    function call<T>(run: (wasm: ViewExports) => T): T {
        if (!live) throw new Error("saved-ride instance trapped");
        try { return run(live); } catch (error) { live = undefined; throw error; }
    }
    return {
        get trapped() { return !live; },
        get buffer() { return live!.memory.buffer; },
        call,
        allocate(length: number) {
            if (length > 0xffffffff) throw new RangeError("saved-ride buffer exceeds wasm32");
            const ptr = call(w => w.view_input_alloc(length)) >>> 0;
            if (!ptr) throw new Error("saved-ride allocation failed");
            return ptr;
        },
        release(ptr: number, length: number) { if (live) call(w => w.view_input_free(ptr, length)); },
        free(handle: Handle) { if (live) call(w => w.view_result_free(handle)); },
    };
}
const abandoned = new FinalizationRegistry<{ wasm: ReturnType<typeof session>; handle: Handle }>(
    ({ wasm, handle }) => wasm.free(handle),
);
const OBSERVATION_FLOATS = 5;
const encoder = new TextEncoder();
const decoder = new TextDecoder("utf-8", { fatal: true });
const refusalNumber = (value: string) => value === "inf" ? Infinity : value === "-inf" ? -Infinity : Number(value);

function readObservations(samples: Float64Array): ReadObservation {
    return tick => {
        if (!Number.isInteger(tick) || tick < 0 || tick >= samples.length / OBSERVATION_FLOATS) return null;
        const i = tick * OBSERVATION_FLOATS;
        const speedMps = samples[i + 4]!;
        if (Number.isNaN(speedMps)) return null;
        return { lateral: samples[i]!, normal: samples[i + 1]!, longitudinal: samples[i + 2]!,
            rollRadPerSecond: samples[i + 3]!, speedMps };
    };
}

/** Create a synchronous saved-text reader from the trusted production module.
 * Each reader has its own unshared memory. Returned headers and streams belong
 * to the caller, never to the instance, even after a later solve or failure.
 * A trap invalidates all live queries on this instance, not prepared readers.
 * The next solve starts fresh; never replay an opaque handle on that instance.
 */
export function createSavedRideReader(module: WebAssembly.Module): (text: string | Uint8Array) => SolvedRide {
    let current = session(module);
    let read = reader(current);
    return text => {
        if (current.trapped) {
            current = session(module);
            read = reader(current);
        }
        return read(text);
    };
}

function reader(wasm: ReturnType<typeof session>) {
    function spanBytes(span: bigint, alignment = 1): Uint8Array<ArrayBuffer> {
        const start = Number(span & 0xffffffffn), length = Number(BigInt.asUintN(64, span) >> 32n);
        if (start % alignment || length % alignment) throw new Error("misaligned saved-ride stream");
        return new Uint8Array(wasm.buffer, start, length);
    }
    function bytes(handle: Handle, stream: number, alignment = 1): Uint8Array<ArrayBuffer> {
        return spanBytes(wasm.call(w => w.view_result_span(handle, stream)), alignment);
    }
    function floats(handle: Handle, stream: number): Float32Array<ArrayBuffer> {
        // Copy bytes, not float values. No numerical conversion or WASM view escapes.
        return new Float32Array(bytes(handle, stream, Float32Array.BYTES_PER_ELEMENT).slice().buffer);
    }
    return (text: string | Uint8Array): SolvedRide => {
        // Do not let TextEncoder silently replace lone UTF-16 surrogates with U+FFFD.
        // JSON escape sequences are ASCII and go through unchanged.
        if (typeof text === "string" && /[\uD800-\uDFFF]/u.test(text)) throw new Error("ride text: expected Unicode scalar values");
        const input = typeof text === "string" ? encoder.encode(text) : text;
        const ptr = wasm.allocate(input.length);
        let result: Handle;
        try {
            new Uint8Array(wasm.buffer, ptr, input.length).set(input);
            result = wasm.call(w => w.view_solve(ptr, input.length));
        } finally {
            wasm.release(ptr, input.length);
        }
        let retained = false;
        try {
            const error = bytes(result, 3, 2);
            if (error.length) {
                // TextDecoder would replace unpaired surrogates in raw parser diagnostics.
                const units = new DataView(error.buffer, error.byteOffset, error.byteLength);
                let message = "";
                for (let i = 0; i < units.byteLength; i += 2) message += String.fromCharCode(units.getUint16(i, true));
                throw new Error(message);
            }
            const h: Header = JSON.parse(decoder.decode(bytes(result, 0)));
            const observationBytes = h.trajectory.count * OBSERVATION_FLOATS * Float64Array.BYTES_PER_ELEMENT;
            const owner = { handle: result };
            const refusal = h.refusal && { ...h.refusal, need: refusalNumber(h.refusal.need), have: refusalNumber(h.refusal.have) };
            const explanation = refusal && refusalExplanation(refusal.lane, refusal.need, refusal.have);
            const published: SolvedRide = {
                version: h.version, length: h.length, origin: h.origin,
                ...(h.converted && { converted: true }), ...(h.warning && { warning: h.warning }),
                lanes: JSON.parse(decoder.decode(bytes(result, 4))),
                trajectory: readTrajectory({ header: h.trajectory, ticks: floats(result, 1) }),
                path: h.path ? { generation: h.path.generation, path: readPath({
                    header: h.path.header, poses: floats(result, 2),
                    meters: new Float64Array(bytes(result, 5, 8).slice().buffer),
                }) } : undefined,
                refusal: refusal ? { ...refusal, ...(explanation && { explanation }) } : undefined,
                observe(offsetMeters = 0) {
                    if (!owner.handle) throw new Error("saved-ride publication is disposed");
                    if (!Number.isFinite(offsetMeters)) throw new Error("offset: expected finite meters");
                    const ptr = wasm.allocate(observationBytes);
                    try {
                        const error = wasm.call(w => w.view_observations(owner.handle, offsetMeters, ptr));
                        if (error) throw new Error(decoder.decode(spanBytes(error)));
                        const copy = new Uint8Array(wasm.buffer, ptr, observationBytes).slice();
                        return readObservations(new Float64Array(copy.buffer));
                    } finally {
                        wasm.release(ptr, observationBytes);
                    }
                },
                placeCar(tick, noseward, wheelbase, offset) {
                    if (!owner.handle) throw new Error("saved-ride publication is disposed");
                    if (!Number.isInteger(tick) || tick < 0 || tick > h.trajectory.endTick) return;
                    const ptr = wasm.call(w => w.view_car_pose(owner.handle, tick, noseward, wheelbase, ...offset)) >>> 0;
                    if (!ptr) return;
                    const pose = new Float64Array(wasm.buffer, ptr, 7);
                    return { position: [pose[0], pose[1], pose[2]], rotation: [pose[3], pose[4], pose[5], pose[6]] };
                },
                dispose() {
                    if (!owner.handle) return;
                    abandoned.unregister(owner);
                    wasm.free(owner.handle);
                    owner.handle = 0n;
                },
            };
            abandoned.register(owner, { wasm, handle: result }, owner);
            retained = true;
            return published;
        } finally {
            if (!retained) wasm.free(result);
        }
    };
}
