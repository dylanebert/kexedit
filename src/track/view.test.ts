import { expect, test } from "bun:test";
import type { RideFrame } from "../ride";
import { resolveBlitz } from "./blitz";
import { motionFixture } from "./fixture";
import { checkBlitzCapacity, packBlitzWall } from "./mesh";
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
    expect(() => packBlitzWall(assembly.frames, assembly.walls[0].profile)).toThrow("wall folds or collapses");
});

test("7.5 km ride fits bounded streams with submillimeter packed geometry on all axes", () => {
    const pitch = 0.32, c = Math.cos(pitch), s = Math.sin(pitch);
    const ride = motionFixture(30_000, t => [[0, 1, -t/4], [Math.sin(pitch/2), 0, 0, Math.cos(pitch/2)]], 0,
        "complete", t => t/4);
    const assembly = resolveBlitz(ride);
    const bytes = checkBlitzCapacity(assembly, { maxBufferSize: 256 << 20, maxStorageBufferBindingSize: 128 << 20 });
    expect(bytes).toBeLessThan(128 << 20);
    expect(() => checkBlitzCapacity(assembly, { maxBufferSize: 256 << 20, maxStorageBufferBindingSize: 16 << 20 }))
        .toThrow("device storage capacity");
    let worst = 0;
    for (const { profile } of assembly.walls) {
        const packed = packBlitzWall(assembly.frames, profile);
        const corners = profile.contours.flatMap(contour => contour.flatMap(({ from, to }) => [profile.points[from], profile.points[to]]));
        let j = 0;
        for (let ring = 0; ring <= 30_000; ring++) for (const [x, y] of corners) {
            const xy = packed.position[j++], z = packed.position[j++];
            const q = (z >>> 16) * 12;
            const decode = (word: number, axis: number) => Math.fround(packed.quant[q + axis] + word / 65535 * packed.quant[q + 4 + axis]);
            worst = Math.max(worst, Math.hypot(decode(xy & 65535, 0) - x,
                decode(xy >>> 16, 1) - (1 + c*y), decode(z & 65535, 2) - (s*y - ring/4)));
        }
    }
    console.info(`Blitz 7.5 km: ${bytes} stream bytes, worst decoded error ${worst * 1000} mm`);
    expect(worst).toBeLessThan(0.00025);
    const remote = resolveBlitz(motionFixture(2, t => [[100_000, 1, -t], [0, 0, 0, 1]], 0));
    expect(() => packBlitzWall(remote.frames, remote.walls[0].profile)).toThrow("precision budget");
}, 10_000);
