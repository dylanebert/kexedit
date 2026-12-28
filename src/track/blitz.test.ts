import { expect, test } from "bun:test";
import { bindBlitzFrames, frameAtTrackDistance, resolveBlitz } from "./blitz";
import { level, motionFixture, straight } from "./fixture";

test("straight: exact 25–75 cut and 1 m zero-phase stations at 100 Hz and 6 m/s", () => {
    const trajectory = straight(100);
    const { frames, parts } = resolveBlitz(trajectory, [25, 75]);
    expect(frames[0].position[2]).toBe(-1.5);
    expect(frames.at(-1)!.position[2]).toBe(-4.5);
    expect(frames.at(-1)!.distance).toBe(3);
    expect([0, 1, 2].map(s => -frameAtTrackDistance(frames, s).position[2])).toEqual([1.5, 2.5, 3.5]);
    expect(frames[0].position[1]).toBeCloseTo(0.4, 12);
    expect(trajectory.header.constants.heartToRail).toBeUndefined();
    expect(trajectory.header.constants.heartToCom).toBe(-0.9);
    expect(parts.slice(0, 3).every(p => p.frame === frames[0])).toBe(true);
    expect(parts.slice(-3).every(p => p.frame === frames.at(-1))).toBe(true);
});

test("straight: default legacy medium phase, shared tie geometry and individual part owners", () => {
    const { parts } = resolveBlitz(straight(200));
    const ties = parts.slice(3, -3);
    expect(ties.map(p => -p.frame.position[2])).toEqual(Array.from({ length: 12 }, (_, i) => i + 0.5));
    expect(ties.every(p => p.mesh === ties[0].mesh && p.owner === "tie")).toBe(true);
    expect(parts.slice(0, 3).map(p => p.owner)).toEqual(["tie", "rail", "spine"]);
    expect(parts.slice(-3).map(p => p.owner)).toEqual(["tie", "rail", "spine"]);
    // Round 3.5 to 4, but also round 2.5 to 2 and 4.5 to 4.
    const half = (length: number) => resolveBlitz(motionFixture(1, t => [[0, 0, -t*length], level]));
    expect([1.25, 1.75, 2.25].map(length => half(length).parts.length - 6)).toEqual([1, 2, 2]);
});

test("stationary dwells share one rail frame without changing tick cuts", () => {
    const z = [0, 0, -1, -1, -2, -2];
    const ride = motionFixture(5, t => [[0, 0, z[t]],
        t === 3 ? [0, 0, 1.3e-7, -1] : level], undefined, "complete", t => -z[t], t => [0, 0.001, 0, 0, 0.001, 0][t]);
    const { frames } = resolveBlitz(ride);
    expect(frames.map(f => [f.position[2], f.distance])).toEqual([[0, 0], [-1, 1], [-2, 2]]);
    expect(bindBlitzFrames(ride, [1, 3]).map(f => f.distance)).toEqual([0, 1]);
    expect(() => bindBlitzFrames(ride, [2, 3])).toThrow("does not advance");
});

test("refusal: a dwell cannot hide a rotation in place or a reverse step", () => {
    const roll = motionFixture(2, t => [[0, 0, 0], t === 2 ? [0, 0, 1, 0] : level],
        0, "complete", () => 0, () => 0);
    expect(() => bindBlitzFrames(roll)).toThrow("does not advance");
    const drift = motionFixture(6, t => [[0, 0, t ? -1 : 0], [0, 0, t * 1e-7, 1]],
        0, "complete", t => Math.min(t, 1), () => 0);
    expect(() => bindBlitzFrames(drift)).toThrow("does not advance");
    const reverse = motionFixture(3, t => [[0, 0, [0, -1, -1, -0.99999][t]], level],
        undefined, "complete", t => Math.min(t, 1), () => 0);
    expect(() => bindBlitzFrames(reverse)).toThrow("does not advance");
    const duplicate = motionFixture(2, t => [[0, 0, Math.min(0, 1 - t)], level],
        undefined, "complete", t => Math.max(0, t - 1));
    expect(() => bindBlitzFrames(duplicate)).toThrow("does not advance");
});

test("refusal: draw only the last good prefix and reject invalid cuts and reverse frames", () => {
    const prefix = straight(37, "stalled");
    const { frames, parts } = resolveBlitz(prefix);
    expect(frames.at(-1)!.position[2]).toBe(Math.fround(-37 * 0.06));
    expect(parts.at(-1)!.frame).toBe(frames.at(-1)!);
    expect(frames.at(-1)!.position[2] - frames.at(-2)!.position[2]).toBeCloseTo(-0.06, 6);
    for (const cut of [[30, 38], [0, 100], [3, 3], [5, 4], [2.5, 4], [-1, 4]] as const)
        expect(() => bindBlitzFrames(prefix, cut)).toThrow("within solved ticks 0–37");
    expect(() => resolveBlitz(straight(0, "unsatisfiable"))).toThrow("nonempty tick cut");
    expect(() => frameAtTrackDistance(frames, -0.01)).toThrow("station outside");
    expect(() => frameAtTrackDistance(frames, frames.at(-1)!.distance + 0.01)).toThrow("station outside");
    expect(() => resolveBlitz(motionFixture(1, t => [[0, 0, t], level]))).toThrow("does not advance");
});

test("refusal: cumulative roll subdivisions exceed the assembly budget before emitting frames", () => {
    // 96 short ticks, each rolling by π. No single tick comes near the per-tick guard.
    const rolling = (ticks: number) => motionFixture(ticks, t => [[0, 0, -t*0.06], t % 2 ? [0, 0, 1, 0] : level]);
    const one = bindBlitzFrames(rolling(1));
    expect(one.length).toBeGreaterThan(350);
    expect(one.length).toBeLessThan(4096);
    expect(() => { resolveBlitz(rolling(96)); }).toThrow("wall frame budget exceeded");
    // Even a reverse chord at the beginning must not reach frame emission for an oversize request.
    const reverse = motionFixture(96, t => [[0, 0, t*0.06], t % 2 ? [0, 0, 1, 0] : level]);
    expect(() => bindBlitzFrames(reverse)).toThrow("wall frame budget exceeded");
});

test("refusal: a long straight can exceed the tie budget without exceeding the frame budget", () => {
    const ride = motionFixture(1, t => [[0, 0, -t*9000], level]);
    expect(bindBlitzFrames(ride)).toHaveLength(2);
    expect(() => { resolveBlitz(ride); }).toThrow("tie placement budget exceeded");
});
