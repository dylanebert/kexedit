import { bloodTrace } from "./blood";
import { beforeAll, test } from "bun:test";
import { check, compare } from "../../oracle/rust-core/compare";
import { checkOrder, error, flat, helix, initial, inputsAt, truth, varying, varyingBounds } from "../../oracle/rust-core/rk4";
import { targets } from "../../oracle/rust-core/policy-targets";
import type { Input, State } from "../../src/trajectory/motion-types";
import { compareTrace, type Trace } from "./trace";

type Target = typeof targets[number];
const transfers = {} as Record<Target, (src: Float64Array, rows: Float64Array) => number>;
beforeAll(async () => {
    for (const target of targets) {
        transfers[target] = await bloodTrace(target);
    }
}, 30_000);

const roundoff = 1e-9;
const uniform = (bound: number) => Array<number>(9).fill(bound);

function releaseTrace(target: Target, state: State, inputs: readonly Input[], rate: number): Trace {
    const source = Float64Array.from([1 / rate, ...flat(state), ...inputs.flatMap(({ omega, a }) => [...omega, a])]);
    // The packed trajectory would hide errors below binary32 precision.
    const rows = new Float64Array(9 * (inputs.length + 1)).fill(NaN);
    const count = transfers[target](source, rows);
    check(target, "trace count", count, inputs.length + 1);
    return Array.from({ length: count }, (_, i) => Array.from(rows.subarray(i * 9, (i + 1) * 9)));
}

function compareTargets(
    name: string, state: State, inputs: readonly Input[], rate: number,
    expected: Trace, boundsAt: (tick: number) => readonly number[],
) {
    const native = releaseTrace("native", state, inputs, rate);
    const wasm = releaseTrace("wasm", state, inputs, rate);
    compareTrace(`native ${name}`, native, expected, boundsAt, true);
    compareTrace(`wasm ${name}`, wasm, expected, boundsAt, true);
    // The two builds evaluate the same f64 transition with the same libm
    // and operation order. Require identical values on these fixtures (not
    // a cross-platform ABI promise). This also compares the quaternion sign.
    compareTrace(`wasm vs native ${name}`, wasm, native, () => uniform(0));
    return { native, wasm };
}

const rate = 128, dt = 1 / rate;
const start: State = { position: [0, 0, 0], rotation: [0, 0, 0, 1], speed: 3, distance: 0 };
// One-second holds. Straddle both sinc handoffs (chord/end and midpoint).
// Conditional binary64 budget, in u = 2^-53. Assume nearest rounding, no
// reassociation, sin/cos within 4u relative (exact at zero), hypot within 2u.
// Pure yaw stays in the (j,r) plane. Max-scaled length of (0,w,0) is w
// exactly, so the axial term vanishes. All nonzero scales here are normal.
//
// Frame: sinc error <= 6u (x^4/120 plus three roundings below cutoff,
// sin and division otherwise). Thus either turn differs by < 5u in norm:
// sine component error < 8u * 0.00021, cosine error <= 4u. Complex product
// rounding costs < 4u (two products and a sum per component, Cauchy).
// Length divides by max, squares, adds, takes sqrt and rescales: < 6u
// relative by multiplying rounding factors (only two nonzero squares).
// Final divisions therefore restore norm to within 8u. Common scale does
// not affect direction: normalizing the product costs at most twice its
// perturbation divided by incoming norm >= 1-8u. Including final division
// rounding gives < 24u unit chord, hence < 64u radians per step. Composition
// preserves chord and angle. Allow 32u chord/step and 16u for comparison.
//
// Position: rotate in this plane forms T=2j*(z,-x), then v+rT+j*(Tz,-Tx).
// For |v|<=1.01, |j|<=.01 (total half-angle <=.00321 plus frame error),
// |T|<.021. Products and two vector adds cost < 6u in norm. Perturbing
// (j,r) by e changes the two quadratic terms by <= 5e (expand products).
// Midpoint thus costs < 32u, sinc scaling another 8u. The outer unit
// rotation preserves this error; incoming norm and arithmetic add < 48u.
// |p|<=17 by induction (at most 16 increments of norm <1.01), so adding
// costs < 18u. Travel, speed and distance are exact integers. Allow 256u
// per step including reference, plus the sum of prior frame angles at
// speed <=1. Reversal omits the centered moment: subtract midpoint forward
// inside the integral and use |f(s)-f(.5)|<=w|s-.5|, giving |a|w/12.
//
// Reference: |t|<=.006401. Alternating tails <=16*t^7/40320 for position
// at constant speed, t^5/120 for reversal (t<=.000401), (t/2)^7/5040
// for frame, each < u. Rounding the series costs < 8u per unit time:
// leading constants are exact, corrections < .004 with < 20 operations
// per term, and rounding t costs <=u*t. Frame normalization and chord
// subtraction fit the extra 16u (two hypot errors, divisions and series).
const cutoff = 0.0001, ulp = 2 ** -66;
const edges = [cutoff - ulp, cutoff, cutoff + ulp];
for (const target of targets) {
    test(`${target}: prescribed yaw through the small-angle handoffs and reversal`, () => {
        const u = 2 ** -53;
        for (const w of [0, 1/8192, ...edges.map(x => 2*x), ...edges.map(x => 4*x)]) {
            for (const a of [0, -2]) {
                const inputs = Array<Input>(a ? 1 : 16).fill({ omega: [0, w, 0], a });
                const rows = releaseTrace(target, { ...start, speed: 1 }, inputs, 1);
                rows.forEach(([x, y, z, i, j, k, r, v, d], n) => {
                    const id = `${target} yaw=${w} a=${a} step=${n}`;
                    const t = n*w, b = t*t, h = t/2;
                    // Integrate -(1+a*s) times sin(w*s), cos(w*s) term by term.
                    const X = a ? t/6 - t*b/40 : -n*t*(1/2 - b/24 + b*b/720);
                    const Z = a ? -b/12 + b*b/180 : -n*(1 - b/6 + b*b/120 - b*b*b/5040);
                    const sin = h*(1 - b/24 + b*b/1920);
                    const cos = 1 - b/8 + b*b/384 - b*b*b/46080;
                    check(id, "speed", v, 1 + a*n);
                    check(id, "distance", d, n*(1 + a*n/2));
                    compare(id, "norm", Math.hypot(i,j,k,r), { kind: "scalar", value: 1, bound: 16*u });
                    compare(id, "frame chord", [i,j,k,r], { kind: "quaternion", normalize: true,
                        value: [0,sin,0,cos], bound: (32*n + 16)*u });
                    const position = (256*n + 32*n*(n-1))*u + Math.abs(a)*t/12;
                    compare(id, "position (m)", Math.hypot(x-X, y, z-Z), { kind: "scalar", value: 0, bound: position });
                });
            }
        }
    });
}

// Noncommuting entry: half-turn about X, then body axis (2,2,-1)/3.
// The scaled rate norm is exact: sqrt(1+1+.25) = 1.5. Same arithmetic
// assumptions as yaw. A Hamilton component is a four-term dot product:
// absolute products sum to <= product of norms, so rounding costs < 5u
// per component, 10u total. Turn error < 6u as above. Max-scaled length
// now has three adds (< 8u relative including rescale); divisions restore
// norm within 10u. Normalization doubles the 16u perturbation at most
// up to the incoming norm factor; allow 48u unit chord or 128u radians
// per step. Right multiplication is isometric, so these add from zero.
//
// For vectors of norm <=1.01, a rounded cross costs < 4u (two products
// and subtraction, absolute cross terms have norm <= sqrt(2)*1.01²).
// Thus T=2qv×v costs < 8u, q.w*T and qv×T each < 18u including T error,
// and both adds < 10u together. Changing q by e costs <= 10e by expanding
// the two quadratic terms. Midpoint error < 110u. Axis division costs 1u,
// axial projection < 4u (dot just negates z); subtract, sinc scale and
// add back give < 140u total. Outer normalized rotation preserves that
// error; norm drift and rotation arithmetic add < 150u. Allow 512u per
// meter including scale, position addition (|p|<=1.01*travel to date,
// <=16 times this increment) and reference. Speed and travel are exact.
for (const target of targets) {
    test(`${target}: mixed-axis holds preserve axial travel and compose in body order`, () => {
        const u = 2 ** -53, w = 3/8192;
        for (const a of [0, 2]) {
            const inputs = Array<Input>(16).fill({ omega: [2/8192, 2/8192, 1/8192], a });
            const rows = releaseTrace(target, { ...start, speed: 1, rotation: [1,0,0,0] }, inputs, 1);
            let bound = 0;
            rows.forEach(([x, y, z, i, j, k, r, v, d], n) => {
                const id = `${target} mixed a=${a} step=${n}`;
                const t = n*w, b = t*t, travel = n*(1 + a*n/2);
                // Integrate Rodrigues' series against speed. Moment m weights
                // (s/n)^m. Through degree six, tail <= travel*t^7/7! < u*travel.
                // Each term has < 24 roundings, absolute sum < 1.01*travel;
                // allow 64u*travel including vector assembly and comparison.
                const moment = (m: number) => n*(1/(m+1) + a*n/(m+2));
                const B = t*(moment(1) - b*moment(3)/6 + b*b*moment(5)/120);
                const C = b*(moment(2)/2 - b*moment(4)/24 + b*b*moment(6)/720);
                const X = -2*B/3 + 2*C/9, Y = -2*B/3 - 2*C/9, Z = travel - 8*C/9;
                const s = t/6*(1 - b/24 + b*b/1920);
                const c = 1 - b/8 + b*b/384 - b*b*b/46080;
                check(id, "speed", v, 1 + a*n);
                check(id, "distance", d, travel);
                compare(id, "norm", Math.hypot(i,j,k,r), { kind: "scalar", value: 1, bound: 16*u });
                compare(id, "frame chord", [i,j,k,r], { kind: "quaternion", normalize: true,
                    value: [c,s,2*s,-2*s], bound: (48*n + 16)*u });
                if (n) bound += (1 + a*(n-0.5))*(512 + 128*(n-1))*u + a*w/12;
                compare(id, "position (m)", Math.hypot(x-X, y-Y, z-Z), { kind: "scalar", value: 0, bound });
            });
        }
    });
}

const straightStart: State = { position: [1, 2, 3], rotation: [0, 1, 0, 0], speed: 3, distance: 8 };
const analytic = (fn: (t: number) => number[]) => Array.from({ length: rate + 1 }, (_, tick) => fn(tick * dt));
const held = (omega: Input["omega"], a: number) => Array<Input>(rate).fill({ omega, a });

// Same closed forms as the native analytic fixtures; feed each sequence to
// both release targets rather than comparing independent runs of the fixtures.
test("release targets: straight with an acceleration handoff", () => {
    const inputs = Array.from({ length: rate }, (_, tick): Input => ({ omega: [0, 0, 0], a: tick < rate / 2 ? 2 : -1 }));
    compareTargets("straight", straightStart, inputs, rate, analytic(t => {
        const u = t - 0.5;
        const travel = u <= 0 ? 3 * t + t*t : 1.75 + 4*u - 0.5*u*u;
        return flat({ ...straightStart, position: [1, 2, 3 + travel], speed: u <= 0 ? 3 + 2*t : 4 - u, distance: 8 + travel });
    }), () => uniform(0));
});

for (const a of [0, 2]) {
    const name = a === 0 ? "circle" : "accelerating turn";
    test(`release targets: ${name}`, () => {
        compareTargets(name, start, held([0, 1, 0], a), rate, analytic(t => {
            const v = 3 + a*t;
            return [v*Math.cos(t) - 3 - a*Math.sin(t), 0, -v*Math.sin(t) + a*(1 - Math.cos(t)),
                0, Math.sin(t/2), 0, Math.cos(t/2), v, 3*t + 0.5*a*t*t];
        }), tick => {
            const position = roundoff + tick * a * dt ** 3 / 12;
            return uniform(roundoff).fill(position, 0, 3);
        });
    });
}

test("release targets: analytic helix", () => {
    compareTargets("helix", start, held([0, 0.6, 0.8], 0), rate, analytic(t => {
        const s = Math.sin(t/2);
        return [1.8*(Math.cos(t) - 1), 1.44*(t - Math.sin(t)), -1.92*t - 1.08*Math.sin(t),
            0, 0.6*s, -0.8*s, Math.cos(t/2), 3, 3*t];
    }), () => uniform(roundoff));
});

test("release targets: constant helix against independent RK4 at each tick", () => {
    compareTargets("RK4 helix", initial, inputsAt(helix, 100), 100, truth(helix, 100), () => uniform(roundoff));
});

test("release targets: varying intent against independent RK4 at each tick and second-order convergence", () => {
    const oracle = truth(varying, 400);
    const errors = { native: [] as number[], wasm: [] as number[] };
    for (const hz of [100, 200, 400]) {
        const expected = oracle.filter((_, tick) => tick % (400 / hz) === 0);
        const traces = compareTargets(`RK4 varying ${hz} Hz`, initial, inputsAt(varying, hz), hz,
            expected, tick => varyingBounds(hz, tick / hz));
        for (const target of ["native", "wasm"] as const) {
            errors[target].push(error(traces[target].at(-1)!, expected.at(-1)!));
        }
    }
    checkOrder("native RK4", errors.native);
    checkOrder("wasm RK4", errors.wasm);
});
