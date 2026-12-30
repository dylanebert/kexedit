import type { BodyRateDocument } from "../authoring/saved-input";

type Key = { tick: number; value: number; ease: string };
export type StraightRide = Pick<BodyRateDocument, "initial" | "constants"> & {
    spans: ({ end: number } & Record<"normal" | "lateral" | "roll" | "accel" | "target", Key[]>)[];
};
export const straight: StraightRide = await Bun.file(new URL("../../oracle/rust-core/canonical/straight.kex", import.meta.url)).json();

/** Brake from 6 to 4 m/s in the last accepted step, below the force floor. */
export function refuseAt(tick: number): StraightRide {
    const ride = structuredClone(straight);
    if (!tick) ride.initial.speed = 4;
    else {
        const span = ride.spans[0];
        span.accel[0].value = 200;
        span.target.push({ tick: tick - 1, value: 4, ease: "hold" });
    }
    return ride;
}
