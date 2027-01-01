import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { viewerArtifact } from "../src/authoring/view-module-headless";
import { createSavedRideReader } from "../src/authoring/view-wasm";

const binary = readFileSync(viewerArtifact);
const straight = JSON.parse(readFileSync("src/authoring/first-drop.kex", "utf8"));
straight.length = 4;
straight.initial.speed = 25;
straight.initialLanes.pitch.value = 1;
straight.transitions = [];
const text = JSON.stringify(straight);

test("car coordinates survive a later placement, memory growth and disposal", () => {
    const read = createSavedRideReader(new WebAssembly.Module(binary));
    const position = [2e6 + 0.01, -2e6, 1e16];
    const ride = read(JSON.stringify({ ...straight, initial: { ...straight.initial, position } }));
    expect(ride.origin).toEqual(position);
    // Level, lossless, 25 m/s at 100 Hz: exactly one meter along -Z.
    // The axles straddle the station symmetrically even beyond either end.
    const nose = ride.placeCar(4, 2, 1, [1, 2, 3]);
    read(" ".repeat(4 << 20) + text).dispose();
    expect(ride.placeCar(0, -2, 1, [0, 0, 0])?.position).toEqual([0, 0, 2]);
    expect(ride.placeCar(5, 0, 1, [0, 0, 0])).toBeUndefined();
    ride.dispose();
    expect(() => ride.placeCar(0, 0, 1, [0, 0, 0])).toThrow("disposed");
    expect(nose).toEqual({ position: [1, 2, 0], rotation: [0, 0, 0, 1] });
});

// Give the real allocator eight extra pages. Only change the wasm memory
// section (one unshared memory, one-byte minimum, no declared maximum).
function limited() {
    let i = 8;
    while (i < binary.length) {
        const id = binary[i++];
        let size = 0, shift = 0;
        do { size |= (binary[i] & 127) << shift; shift += 7; } while (binary[i++] & 128);
        if (id === 5) {
            const min = binary[i + 2];
            expect([...binary.subarray(i - 1, i + size)]).toEqual([3, 1, 0, min]);
            return new WebAssembly.Module(Buffer.concat([binary.subarray(0, i - 1),
                Buffer.from([4, 1, 1, min, min + 8]), binary.subarray(i + size)]));
        }
        i += size;
    }
    throw new Error("missing viewer memory");
}

test("null scratch allocation is recoverable; internal OOM retires all live handles", () => {
    const read = createSavedRideReader(limited());
    const ride = read(text);
    const prepared = ride.observe();
    // The packed ticks alone exceed the available pages across these solves.
    const longer = JSON.stringify({ ...straight, length: 256 });
    for (let i = 0; i < 64; i++) read(longer).dispose();
    expect(() => read(new Uint8Array(4 << 20))).toThrow("allocation failed");
    expect(ride.observe()(4)?.speedMps).toBe(25);
    expect(() => read(JSON.stringify({ ...straight, length: 100_000 }))).toThrow(WebAssembly.RuntimeError);
    const next = read(text);
    expect(() => ride.observe()).toThrow("instance trapped");
    expect(() => ride.placeCar(0, 0, 1, [0, 0, 0])).toThrow("instance trapped");
    ride.dispose();
    expect(prepared(4)?.speedMps).toBe(25);
    expect(next.observe()(4)?.speedMps).toBe(25);
    next.dispose();
});
