import type { BodyRateDocument } from "../authoring/saved-input";

type Key = { tick: number; value: number; ease: string };
export type StraightRide = Pick<BodyRateDocument, "initial" | "constants"> & {
    spans: ({ end: number } & Record<"normal" | "lateral" | "roll" | "accel", Key[]>)[];
};
export const straight: StraightRide = await Bun.file(new URL("../../oracle/rust-core/canonical/straight.kex", import.meta.url)).json();

/** Build a legacy test fixture with a held force key on its first span. */
export function withHeldKey(source: StraightRide, property: "normal" | "lateral", tick: number, value: number): StraightRide {
    const [first, ...rest] = source.spans;
    const keys = [...first[property].filter(key => key.tick !== tick), { tick, value, ease: "hold" }];
    return { ...source, spans: [{ ...first, [property]: keys.sort((a, b) => a.tick - b.tick) }, ...rest] };
}
