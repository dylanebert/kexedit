import type { Quat, Vec3 } from "../path/path";
import { readTrajectory, TICK_FLOATS, TICK_LANES, TRAJECTORY_VERSION, type EndReason } from "../trajectory/trajectory";

export const level: Quat = [0, 0, 0, 1];

/** Analytic frame rows packaged as the solver's public Float32 stream. */
export function motionFixture(endTick: number, pose: (tick: number) => [Vec3, Quat],
    heartToRail?: number, endReason: EndReason = "complete", heartDistance = (tick: number) => tick * 0.06,
    speed = (_tick: number) => 6) {
    const count = endTick + 1, ticks = new Float32Array(count * TICK_FLOATS);
    for (let tick = 0; tick < count; tick++) {
        const row = tick * TICK_FLOATS, [p, q] = pose(tick);
        ticks.set(p, row + TICK_LANES.position);
        ticks.set(q, row + TICK_LANES.rotation);
        ticks[row + TICK_LANES.distance] = heartDistance(tick);
        ticks[row + TICK_LANES.speed] = speed(tick);
    }
    return readTrajectory({ header: { version: TRAJECTORY_VERSION, rate: 100, count, endTick, endReason,
        constants: { g: 9.81, heartToCom: -0.9, heartToRail, mass: 500, friction: 0.03, drag: 0 } }, ticks });
}

export function straight(ticks: number, reason?: EndReason) {
    return motionFixture(ticks, t => [[0, 1.5, -t * 0.06], level], undefined, reason);
}
