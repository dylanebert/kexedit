import { test } from "bun:test";
import assert from "node:assert/strict";
import { bloodTrace } from "./blood";

const identity = [0, 0, 0, 1];
const bank = [0, 0, -1, 0];
function row(d: number, q = identity, x = 0, z = -d) {
    return [x, 0, z, 0, ...q, 0, d, 0, 0, 0, 0, 0, 0];
}
function near(actual: number[], expected: number[], bound = 0) {
    assert.equal(actual.length, expected.length);
    actual.forEach((v, i) => assert(Math.abs(v - expected[i]) <= bound, `lane ${i}: ${v} vs ${expected[i]} ± ${bound}`));
}

for (const target of ["native", "wasm"] as const) {
    const trace = await bloodTrace(target, "pathTrace");
    function solve(rows: number[][], queries: number[][] = [], spacing = 0.5, authored = rows.length - 1) {
        const out = new Float64Array(512);
        const error = trace(new Float64Array([rows.length, authored, spacing, ...rows.flat(), ...queries.flat()]), out);
        if (error) throw Error(String.fromCharCode(...out.slice(1, 1 + error)));
        const [count, length] = out;
        const take = (i: number, n: number) => Array.from(out.slice(i, i + n));
        return { count, length, pose: (i: number) => take(2 + 8*i, 8), car: (i: number) => take(2 + 8*count + 7*i, 7) };
    }

    test(`${target}: no path before acceptance; stationary path uses first frame; sizing precedes sampling`, () => {
        assert.equal(solve([row(0)], [], 0, 1).count, 0);
        const fixed = solve([row(0, bank), row(0)], [[1, 1, 4, 1, 2, 3]]);
        assert.equal(fixed.count, 1);
        near(fixed.car(0), [-1, -2, 2, ...bank]);
        assert.throws(() => solve([row(0), row(1)], [], 0.5, 3000000), /ride capacity: .* bytes exceeds the kernel's 268435456/);
        assert.throws(() => solve([row(0), row(1)], [], 0), /expected positive chunk counts, got 1, Infinity/);
        assert.throws(() => solve([row(0, [0, 0, 0, 0]), row(0)]), /path rotation: pose 0 quaternion norm 0 is not unit/);
        near(solve([row(0), row(1)], [], Infinity).pose(0), [0, 0, -1, 0, ...identity]);
    });

    test(`${target}: stationary pose validation straddles both packed unit-frame limits`, () => {
        // Axis-aligned norm is exact. Walk adjacent binary32 values on
        // either side of 1, where the ulp doubles.
        for (const sign of [-1, 1]) {
            const ulp = sign < 0 ? 2 ** -24 : 2 ** -23;
            const inside = 1 + sign * Math.floor(0.0001 / ulp) * ulp;
            const outside = inside + sign * ulp;
            const stationary = (w: number) => solve([row(0, [0, 0, 0, w]), row(0)]);
            assert.equal(stationary(inside).pose(0)[7], inside);
            assert.throws(() => stationary(outside), /path rotation: pose 0 quaternion norm .* is not unit/);
        }
    });

    test(`${target}: holds select moving endpoints and the interior departure; order survives rollback`, () => {
        const path = solve([row(0, bank), row(0), row(-1), row(-1, bank), row(0.25, bank), row(0.25)],
            [[0, -1, 0, 0, 0, 0], [2, 0, 0, 1, 2, 3], [4, 1, 0, 0, 0, 0], [3, 1.125, 0, 0, 0, 0]]);
        near([path.count, path.length], [6, 2.25]);
        [0, 0.5, 1, 0.5, 0, -0.25].forEach((z, i) => near(path.pose(i), [0, 0, z, 0, ...(i < 2 ? identity : bank)]));
        near(path.car(0), [0, 0, -1, ...identity]);
        near(path.car(1), [-1, -2, 4, ...bank]);
        near(path.car(2), [0, 0, -1.25, ...bank]);
        near(path.car(3), [0, 0, -0.125, ...bank]);
        const reverse = solve([row(0), row(-2)], [[1, 3.675, 1.8, 0, -0.5, 0], [0, -4, 0, 0, 0, 0]]);
        near(reverse.pose(1), [0, 0, 0.5, 0, ...identity]);
        near(reverse.car(0), [0, -0.5, -1.675, ...identity], 4*Number.EPSILON);
        near(reverse.car(1), [0, 0, 4, ...identity]);
    });

    // Unit-speed yaw about +Y: integrate (-sin s, 0, -cos s) from the origin.
    // Cubic endpoint-value/derivative error <= h^4 max|p''''|/384 per axis.
    // At |component| <= 1, packing costs <= 2^-24; endpoint tangent error
    // <= 8 such units weighted by <= h/4, plus input/output position rounding.
    test(`${target}: signed circular spans converge at fourth order, even with antipodal encoding`, () => {
        for (const sign of [-1, 1]) {
            let previous = 0;
            for (const h of [1, 0.5, 0.25]) {
                const s = sign*h;
                const q = [0, -Math.sin(s/2), 0, -Math.cos(s/2)];
                const path = solve([row(0), row(s, q, Math.cos(s)-1, -Math.sin(s))], [], h/4);
                for (let i = 1; i < 4; i++) {
                    const a = i*s/4;
                    const pose = path.pose(i);
                    near(pose.slice(0, 3), [Math.cos(a)-1, 0, -Math.sin(a)], h**4/384 + 4*2**-24);
                    // Half-angle <= 0.5: sinc >= 0.95, normalization and sine weights
                    // amplify knot rounding by less than 8 units including repacking.
                    near(pose.slice(4), [0, Math.sin(a/2), 0, Math.cos(a/2)], 8*2**-24);
                }
                const error = Math.abs(path.pose(2)[0] - (Math.cos(s/2)-1));
                // Midpoint x fourth derivative lies in [cos(h),1].
                assert(error >= Math.cos(h)*h**4/384 - 4*2**-24);
                if (previous) assert(error < previous/8);
                previous = error;
            }
        }
    });

    test(`${target}: axle chord midpoint and local offset in the blended frame`, () => {
        // Roll at 1 rad/m along -Z, then a second fixture with yaw and axles on knots.
        const roll = solve([row(0), row(1, [0, 0, -Math.sin(0.5), Math.cos(0.5)])], [[0, 0.375, 0.5, 1, 0, 0]]);
        // Two frame blends and one vector rotation: allow 32 packing units.
        near(roll.car(0), [Math.cos(0.375), -Math.sin(0.375), -0.375, 0, 0, -Math.sin(0.1875), Math.cos(0.1875)], 32*2**-24);
        const arc = solve([row(0), row(1, [0, Math.sin(0.5), 0, Math.cos(0.5)], Math.cos(1)-1, -Math.sin(1))], [[0, 0.5, 1, 0, 0, 0]]);
        near(arc.car(0), [(Math.cos(1)-1)/2, 0, -Math.sin(1)/2, 0, Math.sin(0.25), 0, Math.cos(0.25)], 8*2**-24);
    });
}
