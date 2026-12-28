import { accelerationLimitAt, type Lane, type PrescriptionLanes, type Region } from "../authoring/prescriptions";

export const laneRows = [
    ["pitch", "Pitch"], ["yaw", "Yaw"], ["roll", "Roll"], ["speed", "Velocity"],
] as const satisfies readonly (readonly [Lane, string])[];

type CurvePoint = { tick: number; y: number };
type Range = { min: number; max: number };
export type DisplayRanges = Partial<Record<Exclude<Region["quantity"], "free">, Range>>;
type Samples = { quantity: keyof DisplayRanges; values: readonly (number | null)[] };

export const quantityLabels = {
    normalG: "Normal", lateralG: "Lateral",
    pitchRadPerSecond: "Pitch rate", yawRadPerSecond: "Yaw rate", rollRadPerSecond: "Roll",
    pitchRadPerMeter: "Pitch rad/m", yawRadPerMeter: "Yaw rad/m", rollRadPerMeter: "Roll rad/m",
    speedMps: "Velocity", free: "Velocity",
} satisfies Record<Region["quantity"], string>;

export function authoredLabel(quantity: Region["quantity"]) {
    return quantity === "speedMps" ? "Velocity target" : quantityLabels[quantity];
}

/** One physical scale per quantity, independent of which view is visible. */
export function displayRanges(lanes: PrescriptionLanes, fixed: DisplayRanges, samples: Samples[] = []) {
    const bounds: DisplayRanges = { ...fixed };
    function extend(quantity: keyof DisplayRanges, values: Samples["values"]) {
        if (fixedRange(fixed, quantity)) return;
        const range = bounds[quantity] ??= { min: 0, max: quantity === "normalG" ? 2 : quantity === "lateralG" ? 1 : 0 };
        for (const value of values) {
            if (value === null) continue;
            range.min = Math.min(range.min, value);
            range.max = Math.max(range.max, value);
        }
        if (quantity !== "normalG" && quantity !== "speedMps") {
            range.max = Math.max(range.max, -range.min);
            range.min = -range.max;
        }
    }
    for (const [lane] of laneRows) for (const region of lanes[lane]) {
        if (region.quantity !== "free") extend(region.quantity, "value" in region ? [region.value] : region.values);
    }
    for (const { quantity, values } of samples) extend(quantity, values);
    return bounds;
}
export function ordinate({ min, max }: Range, value: number) {
    const scale = Number.isFinite(max - min) ? 1 : 0.5;
    return min === max ? 0.5 : (max * scale - value * scale) / (max * scale - min * scale);
}
export type LaneSpan = {
    start: number;
    end: number;
} & ({ kind: "free"; quantity: "free"; path?: string } | ({ quantity: Exclude<Region["quantity"], "free">; accelerationLimit?: number | readonly number[] } & (
    { kind: "hold"; y: number } | { kind: "transition" | "sampled"; curve: CurvePoint[] })));

function fixedRange(ranges: DisplayRanges, quantity: keyof DisplayRanges): Range | undefined {
    const fixed = ranges[quantity];
    if (fixed && (!Number.isFinite(fixed.min) || !Number.isFinite(fixed.max) || fixed.min >= fixed.max)) {
        throw new Error(`${quantity}: expected finite increasing display bounds`);
    }
    return fixed;
}

/** Draw integer-tick samples without bridging missing coverage. */
export function tracePath(values: readonly (number | null)[], bounds: Range, start = 0): string {
    const path: string[] = [];
    for (let i = 0; i < values.length; i++) {
        const value = values[i];
        if (value == null) continue;
        const point = `${start + i},${ordinate(bounds, value)}`;
        if (values[i - 1] != null) path.push(`L${point}`);
        else if (values[i + 1] != null) path.push(`M${point}`);
        else path.push(`M${point}L${point}`); // A round cap marks an isolated reading.
    }
    return path.join("");
}

export function projectLanes(lanes: PrescriptionLanes, fixed: DisplayRanges = {}) {
    return projectSpans(lanes, displayRanges(lanes, fixed));
}

export function projectSpans(lanes: PrescriptionLanes, bounds: DisplayRanges, speeds?: Samples["values"]): LaneSpan[][] {
    return laneRows.map(([lane]) => {
        return lanes[lane].map((region): LaneSpan => {
            const { start, end, quantity } = region;
            if (quantity === "free") {
                // Include the arriving tick, but never extend beyond the solved prefix.
                const path = speeds && tracePath(speeds.slice(start, end + 1), bounds.speedMps!, start);
                return { kind: "free", start, end, quantity, ...(path ? { path } : {}) };
            }
            const y = (value: number) => ordinate(bounds[quantity]!, value);
            const detail = quantity === "speedMps" ? { accelerationLimit: region.accelerationLimit } : {};
            if ("value" in region) return { kind: "hold", start, end, quantity, y: y(region.value), ...detail };
            return { kind: region.transition ? "transition" : "sampled", start, end, quantity, ...detail,
                curve: region.values.map((value, i) => ({ tick: start + i + 0.5, y: y(value) })) };
        });
    });
}

export function accelerationTitle(span: LaneSpan, tick = span.start): string | undefined {
    if (span.kind === "free" || span.accelerationLimit === undefined) return;
    const value = accelerationLimitAt({ start: span.start, accelerationLimit: span.accelerationLimit },
        Math.max(span.start, Math.min(span.end - 1, Math.floor(tick))));
    return `Acceleration limit: ${value} m/s²`;
}

/** Draw the tick-center polyline and fill below it, carrying the outer samples to the span edges. */
export function curvePreview({ start, end, curve }: { start: number; end: number; curve: CurvePoint[] }) {
    const points = `${start},${curve[0]!.y} ${curve.map(({ tick, y }) => `${tick},${y}`).join(" ")} ${end},${curve.at(-1)!.y}`;
    return { points, area: `M${start},1 L${points} ${end},1 Z` };
}
