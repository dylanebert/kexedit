import { expect, test } from "bun:test";
import { type Input, march } from "./integrator";
import { bendDocument } from "./observation.fixture";
import { observeTrajectory } from "./observe";
import { TICK_FLOATS, TICK_LANES } from "./trajectory";

test("a forward launch covers moving stations but not the zero-speed origin", () => {
    const input: Input = { omega: [0, 2, 0], a: 20 };
    const t = march({ ...bendDocument.initial, speed: 0, distance: 0 }, [input, input], 100, bendDocument.constants);
    const station = t.ticks[TICK_FLOATS + TICK_LANES.distance];
    expect(observeTrajectory(t, station)(0)).toMatchObject({ speedMps: 0, lateral: 0 });
    expect(observeTrajectory(t, -station)(1)).toBeNull();
    expect(observeTrajectory(t, station / 2)(1)?.lateral).toBeCloseTo(-(0.2 * 2) / Math.sqrt(1.5) / 10, 7);
    expect(observeTrajectory(t)(0)).toMatchObject({ speedMps: 0, lateral: 0 });
});

test("strictly forward travel is required only for a nonzero offset", () => {
    for (const speed of [-4, 0, 4]) {
        const t = march({ ...bendDocument.initial, speed, distance: 0 },
            [{ omega: [0, 0, 0], a: speed === 4 ? -800 : 0 }], 100, bendDocument.constants);
        expect(observeTrajectory(t)(0)).toMatchObject({ speedMps: speed, normal: 1 });
        expect(() => observeTrajectory(t, 1)).toThrow("forward traversal");
    }
});
