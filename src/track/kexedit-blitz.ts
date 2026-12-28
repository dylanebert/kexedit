// Adapt headless solve rows to the shared float32 trajectory layout.
import { readFileSync } from "node:fs";
import type { Quat, Vec3 } from "../path/path";
import { TICK_FLOATS, TICK_LANES, TRAJECTORY_VERSION, type EndReason } from "../trajectory/trajectory";
import { resolveBlitz, type TrackPart } from "./blitz";

const { ticks, end, constants } = JSON.parse(readFileSync(0, "utf8")) as {
    ticks: [Vec3, Quat, number, number][];
    end: EndReason;
    constants?: { heartToRail?: number };
};
const stream = new Float32Array(ticks.length * TICK_FLOATS);
for (const [i, [position, rotation, distance, speed]] of ticks.entries()) {
    const o = i * TICK_FLOATS;
    stream.set(position, o + TICK_LANES.position);
    stream.set(rotation, o + TICK_LANES.rotation);
    stream[o + TICK_LANES.distance] = distance;
    stream[o + TICK_LANES.speed] = speed;
}
const assembly = resolveBlitz({
    header: {
        version: TRAJECTORY_VERSION,
        count: ticks.length,
        endTick: ticks.length - 1,
        rate: 100,
        endReason: end,
        constants: { g: 9.81, heartToCom: 0, mass: 1, friction: 0, drag: 0, ...constants },
    },
    ticks: stream,
});
const meshes: TrackPart[] = [];
const parts = assembly.parts.map(({ owner, mesh, frame }) => {
    if (!meshes.includes(mesh)) meshes.push(mesh);
    return { owner, mesh: meshes.indexOf(mesh), frame };
});
console.log(JSON.stringify({ frames: assembly.frames, walls: assembly.walls, meshes, parts }));
