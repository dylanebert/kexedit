import straight from "../authoring/straight.ride.json";

export type StraightRide = typeof straight;

/** Build a legacy test fixture with a held force key on its first span. */
export function withHeldKey(source: StraightRide, property: "normal" | "lateral", tick: number, value: number): StraightRide {
    const [first, ...rest] = source.spans;
    const keys = [...first[property].filter(key => key.tick !== tick), { tick, value, ease: "hold" }];
    return { ...source, spans: [{ ...first, [property]: keys.sort((a, b) => a.tick - b.tick) }, ...rest] };
}
