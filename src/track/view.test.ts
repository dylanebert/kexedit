import { expect, test } from "bun:test";
import type { RideFrame } from "../ride";
import { resolveBlitz } from "./blitz";
import { level, motionFixture } from "./fixture";
import { prepareBlitzFrames } from "./wall-frames";
import { checkBlitzCapacity } from "./mesh";
import { inputStride, prepareBlitzWall } from "./wall-gpu";
import { syncBlitz } from "./view";

test("Blitz invalidates by source and generation; stale or refused work cannot remain current", () => {
    const a = {} as RideFrame, b = {} as RideFrame;
    let next = { frame: a as RideFrame | undefined, generation: 1 };
    let prepares = 0, submits = 0, releases = 0;
    let mode: "ok" | "before" | "during" | "refuse" | "fail" = "ok";
    const state: Parameters<typeof syncBlitz>[0] = {};
    const step = () => syncBlitz(state, () => next, () => {
        prepares++;
        if (mode === "refuse") throw Error("budget");
        if (mode === "before") next = { frame: a, generation: 4 };
        return () => {
            submits++;
            if (mode === "during") next = { frame: a, generation: 6 };
            if (mode === "fail") throw Error("allocation");
            return () => { releases++; };
        };
    });
    step(); step();
    expect([prepares, submits, releases]).toEqual([1, 1, 0]);
    next = { frame: b, generation: 1 }; mode = "refuse";
    step(); step();
    expect(state.diagnostic).toContain("budget");
    expect([prepares, submits, releases]).toEqual([2, 1, 1]);
    next = { frame: b, generation: 3 }; mode = "before";
    step();
    expect(state.diagnostic).toContain("changed");
    expect(submits).toBe(1);
    mode = "ok"; step();
    next = { frame: a, generation: 5 }; mode = "during";
    step();
    expect(state.release).toBeUndefined();
    expect(releases).toBe(3);
    mode = "fail"; step();
    expect(state.retry).toBe(true);
    mode = "ok"; step();
    expect(state.diagnostic).toBeUndefined();
    expect(state.release).toBeDefined();
    next = { frame: undefined, generation: 0 }; step();
    expect(state.release).toBeUndefined();
    expect(releases).toBe(4);
    next = { frame: a, generation: 7 }; mode = "fail";
    step(); step();
    expect(state.retry).toBe(false);
    const retries = submits;
    step();
    expect(submits).toBe(retries);
});

test("a forward reference with an inside rail travelling backward refuses the wall", () => {
    const radius = 0.25;
    const ride = motionFixture(10, t => {
        const a = t / 20;
        return [[radius*(Math.cos(a)-1), 0, -radius*Math.sin(a)], [0, Math.sin(a/2), 0, Math.cos(a/2)]];
    }, 0);
    const assembly = resolveBlitz(ride);
    expect(() => prepareBlitzWall(assembly.frames, assembly.walls[0].profile)).toThrow("wall folds or collapses");
});

test("wall sampling retains the rail stations and endpoints across a sub-packing step", () => {
    const z = [147, 147.01, 147.010015, 147.02];
    const ride = (speed: number) => motionFixture(3, t => [[0, 0, -z[t]], level],
        undefined, "complete", t => z[t] - z[0], t => t === 2 ? speed : 1);
    const assembly = resolveBlitz(ride(0.001));
    expect(() => prepareBlitzFrames(resolveBlitz(ride(1)))).toThrow("wall folds or collapses");
    const input = prepareBlitzFrames(assembly);
    expect(assembly.frames).toHaveLength(4);
    expect(input.rings).toBe(3);
    expect(input.rows[2]).toBe(assembly.frames[0].position[2]);
    expect(input.rows[2 * inputStride + 2]).toBe(assembly.frames[3].position[2]);
});

test("wall thinning cannot hide a short strip that folds before packing", () => {
    const z = [0, 0.00001, 0.01];
    const assembly = resolveBlitz(motionFixture(2, t => [[0, 0, -z[t]],
        t === 0 ? level : [0, Math.sin(0.00005), 0, Math.cos(0.00005)]],
        0, "complete", t => z[t], t => t === 1 ? 0.001 : 1));
    expect(() => prepareBlitzFrames(assembly)).toThrow("wall folds or collapses");
});

test("a positive chord that collapses on the packed lattice refuses publication", () => {
    const { walls } = resolveBlitz(motionFixture(2, t => [[0, 1, -t], [0, 0, 0, 1]], 0));
    const frames = [4000, 4000.00001].map((z, i) => ({ position: [0, 0, -z] as const,
        rotation: [0, 0, 0, 1] as const, distance: i * 0.00001 }));
    expect(() => prepareBlitzWall(frames, walls[0].profile)).toThrow("wall folds or collapses");
});

test("7.5 km ride preflights stream limits; remote walls refuse inadequate float precision", () => {
    const pitch = 0.32;
    const ride = motionFixture(30_000, t => [[0, 1, -t/4], [Math.sin(pitch/2), 0, 0, Math.cos(pitch/2)]], 0,
        "complete", t => t/4);
    const assembly = resolveBlitz(ride);
    const bytes = checkBlitzCapacity(assembly, { maxBufferSize: 256 << 20, maxStorageBufferBindingSize: 128 << 20 });
    expect(bytes).toBeLessThan(128 << 20);
    expect(() => checkBlitzCapacity(assembly, { maxBufferSize: 256 << 20, maxStorageBufferBindingSize: 16 << 20 }))
        .toThrow("device storage capacity");
    const peak = resolveBlitz(motionFixture(32_000, t => [[0, 1, -t/4], [0, 0, 0, 1]], 0,
        "complete", t => t/4));
    expect(() => checkBlitzCapacity(peak, { maxBufferSize: 256 << 20, maxStorageBufferBindingSize: 128 << 20 }))
        .toThrow("publication peak");
    const remote = resolveBlitz(motionFixture(2, t => [[100_000, 1, -t], [0, 0, 0, 1]], 0));
    expect(() => prepareBlitzWall(remote.frames, remote.walls[0].profile)).toThrow("precision budget");
}, 10_000);
