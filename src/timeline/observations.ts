import type { Lane, PrescriptionLanes } from "../authoring/prescriptions";
import { type MotionObservation, type ReadObservation } from "../trajectory/motion-types";
import { displayRanges, laneRows, projectSpans, tracePath, type DisplayRanges } from "./lanes";

type Quantity = keyof DisplayRanges;
type Selector = Readonly<{ quantity: Quantity; value: (sample: MotionObservation) => number | null }>;
export type LaneSelectors = Readonly<Record<Lane, Selector>>;
export type ObservationSeries = Readonly<Record<Lane, Readonly<{
    quantity: Quantity;
    valueAt: (tick: number) => number | null;
}>>>;

export const defaultLaneSelectors: LaneSelectors = {
    pitch: { quantity: "normalG", value: sample => sample.normal },
    yaw: { quantity: "lateralG", value: sample => sample.lateral },
    roll: { quantity: "rollRadPerSecond", value: sample => sample.rollRadPerSecond },
    speed: { quantity: "speedMps", value: sample => sample.speedMps },
};

/** A read-only series per row, in quantity units at integer ticks; null breaks a trace. */
export function observationSeries(read: ReadObservation, selectors = defaultLaneSelectors): ObservationSeries {
    const series = ({ quantity, value }: Selector) => ({ quantity, valueAt(tick: number) {
        const sample = read(tick);
        return sample === null ? null : value(sample);
    } });
    return { pitch: series(selectors.pitch), yaw: series(selectors.yaw), roll: series(selectors.roll), speed: series(selectors.speed) };
}

export type ObservationTrace = { quantity: Quantity; path: string };

/** Project integer-tick samples on the lane scales. Never bridge missing coverage. */
export function projectTimeline(lanes: PrescriptionLanes, fixed: DisplayRanges, series: ObservationSeries, endTick: number) {
    const samples = laneRows.map(([lane]) => {
        const { quantity, valueAt } = series[lane];
        const values = Array.from({ length: endTick + 1 }, (_, tick) => {
            const value = valueAt(tick);
            return Number.isFinite(value) ? value : null;
        });
        return { quantity, values };
    });
    const ranges = displayRanges(lanes, fixed, samples);
    const traces = samples.map(({ quantity, values }) => ({ quantity, path: tracePath(values, ranges[quantity]!) }));
    const speed = samples.find(sample => sample.quantity === "speedMps");
    return { lanes: projectSpans(lanes, ranges, speed?.values), traces };
}
