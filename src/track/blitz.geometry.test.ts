import { expect, test } from "bun:test";
import { bindBlitzFrames, resolveBlitz, type TrackPart } from "./blitz";
import { level, motionFixture, straight } from "./fixture";

const close = (actual: readonly number[], expected: readonly number[]) =>
    expected.forEach((value, i) => expect(actual[i]).toBeCloseTo(value, 6));

test("offset: bank and inversion move the rails with local up, preserving signed and zero settings", () => {
    for (const [angle, x, y] of [[0, 0, 1], [Math.PI/2, 1, 0], [Math.PI, 0, -1]]) {
        for (const offset of [-1.2, 0, 0.7]) {
            const ride = motionFixture(2, t => [[0, 0, -t], [0, 0, -Math.sin(angle/2), Math.cos(angle/2)]], offset);
            const frames = bindBlitzFrames(ride);
            close(frames[0].position, [offset*x, offset*y, 0]);
            close(frames[2].position, [offset*x, offset*y, -2]);
            const [qx, qy, qz, qw] = frames[0].rotation;
            close([qx, qy, qz, qw], [0, 0, -Math.sin(angle/2), Math.cos(angle/2)]);
        }
    }
});

test("offset: signed rail clock differs from heart clock on a circular pitch arc", () => {
    const heartRadius = 3, angle = Math.PI/2, end = 100;
    for (const offset of [-1.2, 0, 1.2]) {
        const ride = motionFixture(end, t => {
            const a = angle*t/end;
            return [[0, heartRadius*(1-Math.cos(a)), -heartRadius*Math.sin(a)], [Math.sin(a/2), 0, 0, Math.cos(a/2)]];
        }, offset, "complete", t => heartRadius*angle*t/end);
        const { frames, parts } = resolveBlitz(ride, [10, 99]);
        const railRadius = heartRadius - offset;
        const a0 = 10*angle/end, a1 = 99*angle/end;
        const analyticLength = railRadius*(a1-a0);
        close(frames.at(-1)!.position, [0, heartRadius-railRadius*Math.cos(a1), -railRadius*Math.sin(a1)]);
        expect(Math.abs(frames.at(-1)!.distance - analyticLength)).toBeLessThan(0.0001);
        const placement = parts[3].frame;
        const a = a0 + placement.distance/railRadius;
        expect(Math.hypot(placement.position[1] - (heartRadius-railRadius*Math.cos(a)), placement.position[2] + railRadius*Math.sin(a)))
            .toBeLessThan(0.00015);
    }
});

test("rolling: even on a straight, bound the swept surface against analytic rotation and keep the short end", () => {
    // Deliberately coarse/fast tick to expose a sampler that only looks at the centerline.
    const roll = 2.4, advance = 0.06, offset = -1.2;
    const ride = motionFixture(2, t => [[0, 0, -advance*t],
        t === 0 ? level : [0, 0, Math.sin(-roll/2) * (t === 1 ? -1 : 1), Math.cos(roll/2) * (t === 1 ? -1 : 1)]], offset);
    const { frames, walls } = resolveBlitz(ride);
    expect(frames.length).toBeGreaterThan(3);
    const end = frames.at(-1)!;
    expect(end.position[2]).toBe(Math.fround(-2*advance));
    expect(end.distance).toBeCloseTo(Math.hypot(advance, roll*offset) + advance, 3);
    expect(end.distance - frames.at(-2)!.distance).toBeCloseTo(advance, 6);
    // Compare actual triangle diagonals (both choices) with the analytic sweep.
    // This includes the mixed edge/rotation error, which a vertex-only test misses.
    let worst = 0;
    const vertex = (i: number, [x, y]: readonly number[]) => {
        const { position: p, rotation: [, , z, w] } = frames[i];
        const c = w*w - z*z, s = 2*z*w;
        return [p[0]+c*x-s*y, p[1]+s*x+c*y];
    };
    for (const { profile } of walls) for (const { from, to } of profile.contours.flat()) {
        for (const [a, b] of [[profile.points[from], profile.points[to]], [profile.points[to], profile.points[from]]]) {
            for (let i = 1; i < frames.length; i++) {
                const p = vertex(i-1, a), q = vertex(i, b);
                for (const u of [0.25, 0.5, 0.75]) {
                    const x = (1-u)*a[0] + u*b[0], y = (1-u)*a[1] + u*b[1] + offset;
                    const z = (1-u)*frames[i-1].position[2] + u*frames[i].position[2];
                    const theta = -roll*Math.min(1, -z/Math.fround(advance));
                    const c = Math.cos(theta), s = Math.sin(theta);
                    worst = Math.max(worst, Math.hypot((1-u)*p[0] + u*q[0] - (c*x-s*y),
                        (1-u)*p[1] + u*q[1] - (s*x+c*y)));
                }
            }
        }
    }
    expect(worst).toBeLessThan(0.00025);
});

function bounds(mesh: TrackPart, axis: number) {
    const coordinates = mesh.positions.filter((_, i) => i % 3 === axis);
    return [Math.min(...coordinates), Math.max(...coordinates)];
}

test("geometry: retain qualified contour shading, authored closure dimensions and outward rigid facing", () => {
    const { walls, parts } = resolveBlitz(straight(200));
    expect(walls.map(wall => wall.owner)).toEqual(["rail", "spine"]);
    expect(walls.map(wall => wall.profile.contours.map(c => c.length))).toEqual([[16, 16], [24]]);
    const [rail, spine] = walls.map(wall => wall.profile);
    const xs = (index: number) => rail.contours[index].map(edge => rail.points[edge.from][0]);
    const railBounds = [0, 1].map(index => [Math.min(...xs(index)), Math.max(...xs(index))]).sort((a, b) => a[0] - b[0]);
    close(railBounds[0].map(x => Math.round(x*100)/100), [-0.67, -0.53]);
    close(railBounds[1].map(x => Math.round(x*100)/100), [0.53, 0.67]);
    expect(Math.max(...spine.points.map(p => p[0]))).toBeCloseTo(0.267, 3);
    for (const { profile } of walls) for (const contour of profile.contours) {
        expect(contour.some(edge => edge.normals[0][0] !== edge.normals[1][0])).toBe(true);
        contour.forEach((edge, i) => {
            const a = profile.points[edge.from], b = profile.points[edge.to];
            expect(edge.to).toBe(contour[(i+1) % contour.length].from);
            for (const [nx, ny] of edge.normals) {
                expect(Math.hypot(nx, ny)).toBeCloseTo(1, 5);
                expect((b[1]-a[1])*nx - (b[0]-a[0])*ny).toBeGreaterThan(0);
            }
        });
    }
    const [startTie, startRail, startSpine, medium] = parts;
    const [endTie, endRail, endSpine] = parts.slice(-3);
    close(bounds(medium.mesh, 0), [-0.6, 0.6]);
    close(bounds(medium.mesh, 1), [-0.550534, 0.05]);
    close(bounds(medium.mesh, 2), [-0.199237, 0.199237]);
    close(bounds(startTie.mesh, 2), [0.000002, 0.080002]);
    close(bounds(endTie.mesh, 2), [-0.080002, -0.000002]);
    close(bounds(startSpine.mesh, 2), [-0.000002, 0.032498]);
    close(bounds(endSpine.mesh, 2), [-0.032498, 0.000002]);
    expect(bounds(startSpine.mesh, 0)[1]).toBeCloseTo(0.307, 3);
    for (const [part, outward] of [[startRail, 1], [endRail, -1]] as const)
        expect(part.mesh.normals.filter((_, i) => i % 3 === 2).every(z => z === outward)).toBe(true);
    for (const mesh of new Set(parts.map(p => p.mesh))) {
        // A Z reflection is not a rotation: check the signed triangle normal, not only bounds.
        const { positions: p, normals: n, indices } = mesh;
        for (let j = 0; j < indices.length; j += 3) {
            const [a, b, c] = indices.slice(j, j+3).map(i => i*3);
            const u = [p[b]-p[a], p[b+1]-p[a+1], p[b+2]-p[a+2]];
            const v = [p[c]-p[a], p[c+1]-p[a+1], p[c+2]-p[a+2]];
            const facing = u.reduce((sum, _, i) => {
                const k = (i+1)%3, l = (i+2)%3;
                return sum + (u[k]*v[l]-u[l]*v[k])*(n[a+i]+n[b+i]+n[c+i]);
            }, 0);
            expect(facing).toBeGreaterThan(0);
        }
    }
});
