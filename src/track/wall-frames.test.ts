import { expect, test } from "bun:test";
import { resolveBlitz } from "./blitz";
import { level, motionFixture } from "./fixture";
import { prepareBlitzFrames } from "./wall-frames";
import { prepareBlitzWall } from "./wall-gpu";

const straight = (step: number, x: number, z: number, pitch = 0) => {
    const rotation = [Math.sin(pitch/2), 0, 0, Math.cos(pitch/2)] as const;
    const assembly = resolveBlitz(motionFixture(16, t => [[0, 1, -t], rotation], 0));
    // Supply double-precision derived frames directly for sub-f32 chords.
    return { ...assembly, frames: assembly.frames.map((frame, t) => ({ ...frame,
        position: [x, 1, -z-t*step] as const, distance: t*step,
    })) };
};
const turn = (radius: number) => resolveBlitz(motionFixture(4, t => {
    const a = t/50;
    return [[radius*(Math.cos(a)-1), 0, -radius*Math.sin(a)], [0, Math.sin(a/2), 0, Math.cos(a/2)]];
}, 0));

function verdict(check: () => unknown) {
    try { check(); return "accepted"; }
    catch (error) { return String(error); }
}

test("frame certificate agrees with the original interval oracle, including inconclusive valid cases", () => {
    const collapsed = straight(1, 0, 4000);
    const cases = [
        straight(.25, 0, 0, .32), straight(.25, 0, 7495, .32), straight(.25, 100_000, 0),
        { ...collapsed, frames: [4000, 4000.00001].map((z, i) => ({
            position: [0, 0, -z] as const, rotation: level, distance: i*.00001,
        })) },
        turn(.25), turn(.671), turn(.8), turn(5),
        ...[.000035, .0001, .001, .005, .25].flatMap(step => [0, 1023.9999, 4095.9999, 8191.9999].map(z =>
            straight(step, 1, z, .32))),
    ];
    const outcomes = cases.map(assembly => {
        const original = verdict(() => assembly.walls.map(({ profile }) => prepareBlitzWall(assembly.frames, profile)));
        let exact: boolean[] = [];
        const actual = verdict(() => { exact = prepareBlitzFrames(assembly).walls.map(wall => wall.exact); });
        expect(actual).toBe(original);
        return { actual, exact };
    });
    expect(outcomes[0].exact).toEqual([false, false]);
    expect(outcomes[1].exact).toEqual([false, false]);
    expect(outcomes[2].actual).toContain("precision budget");
    expect(outcomes[3].actual).toContain("folds or collapses");
    expect(outcomes[4].actual).toContain("folds or collapses");
    expect(outcomes.some(({ actual, exact }) => actual === "accepted" && exact.some(Boolean))).toBe(true);
});
