import { expect, test } from "bun:test";
import { projectTimeline } from "./observations";

const empty = { pitch: [], yaw: [], roll: [], speed: [] };

test("both modes share signed zero, normal rest and velocity origin without clipping one-sided excursions", () => {
    const { lanes, traces } = projectTimeline({ ...empty,
        pitch: [{ start: 0, end: 2, quantity: "normalG", value: 1 }],
        yaw: [{ start: 0, end: 2, quantity: "lateralG", values: [0, -1] }],
        roll: [{ start: 0, end: 2, quantity: "rollRadPerSecond", value: 1 }],
        speed: [{ start: 0, end: 2, quantity: "speedMps", value: 20, accelerationLimit: 2 }],
    }, {}, {
        pitch: { quantity: "normalG", valueAt: () => 1.25 },
        yaw: { quantity: "lateralG", valueAt: i => i ? 0 : -2 },
        roll: { quantity: "rollRadPerSecond", valueAt: () => 0 },
        speed: { quantity: "speedMps", valueAt: () => 10 },
    }, 1);
    expect(lanes[0][0]).toMatchObject({ y: 0.5 });
    expect(lanes[1][0]).toMatchObject({ curve: [{ tick: 0.5, y: 0.5 }, { tick: 1.5, y: 0.75 }] });
    expect(traces.map(trace => trace.path)).toEqual([
        "M0,0.375L1,0.375", "M0,1L1,0.5", "M0,0.5L1,0.5", "M0,0.5L1,0.5",
    ]);
});

test("an injected quantity keeps its fixed scale and missing ticks split the trace", () => {
    const values = [2, 4, null, 6, 8, null, 10, 12];
    const lane = { quantity: "pitchRadPerMeter", valueAt: (tick: number) => values[tick] ?? null } as const;
    const { traces: [trace] } = projectTimeline(empty, { pitchRadPerMeter: { min: 0, max: 8 } },
        { pitch: lane, yaw: lane, roll: lane, speed: lane }, 6);
    expect(trace).toEqual({ quantity: "pitchRadPerMeter", path: "M0,0.75L1,0.5M3,0.25L4,0M6,-0.25L6,-0.25" });
});
