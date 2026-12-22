import { accelerationLimitAt, type Lane, type PrescriptionLanes, type Region } from "../authoring/prescriptions";

export const laneRows = [
    ["pitch", "Normal"], ["yaw", "Lateral"], ["roll", "Roll"], ["speed", "Velocity"],
] as const satisfies readonly (readonly [Lane, string])[];

type CurvePoint = { tick: number; y: number };
type Range = { min: number; max: number };
export type DisplayRanges = Partial<Record<Exclude<Region["quantity"], "free">, Range>>;
export const emptyRange = () => ({ min: Infinity, max: -Infinity });
export function include(range: Range, value: number) {
    range.min = Math.min(range.min, value);
    range.max = Math.max(range.max, value);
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

export function fixedRange(ranges: DisplayRanges, quantity: keyof DisplayRanges): Range | undefined {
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

/** Share one scale per quantity, including solved speed within free spans. */
export function projectLanes(lanes: PrescriptionLanes, ranges: DisplayRanges = {}, speedAt?: (tick: number) => number | null): LaneSpan[][] {
    return laneRows.map(([lane]) => {
        // Quantities in different units cannot share one vertical scale.
        const bounds = new Map<Region["quantity"], Range>();
        const freeSpeeds = new Map<number, (number | null)[]>();
        for (const region of lanes[lane]) {
            if (region.quantity === "free") {
                if (!speedAt) continue;
                const fixed = fixedRange(ranges, "speedMps");
                const range = fixed ?? bounds.get("speedMps") ?? emptyRange();
                // The arriving sample at end can close the trace at the span boundary.
                const values = Array.from({ length: region.end - region.start + 1 }, (_, i) => {
                    const value = speedAt(region.start + i);
                    if (value === null || !Number.isFinite(value)) return null;
                    if (!fixed) include(range, value);
                    return value;
                });
                freeSpeeds.set(region.start, values);
                bounds.set("speedMps", range);
                continue;
            }
            const fixed = fixedRange(ranges, region.quantity);
            if (fixed) {
                bounds.set(region.quantity, fixed);
                continue;
            }
            const range = bounds.get(region.quantity) ?? emptyRange();
            for (const value of "value" in region ? [region.value] : region.values) include(range, value);
            bounds.set(region.quantity, range);
        }
        return lanes[lane].map((region): LaneSpan => {
            const { start, end, quantity } = region;
            if (quantity === "free") {
                const values = freeSpeeds.get(start);
                const path = values && tracePath(values, bounds.get("speedMps")!, start);
                return { kind: "free", start, end, quantity, ...(path ? { path } : {}) };
            }
            const y = (value: number) => ordinate(bounds.get(quantity)!, value);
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
