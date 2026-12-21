import { test } from "bun:test";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { cli } from "./native-cli";
import { check } from "../oracle/rust-core/compare";

const root = join(import.meta.dir, "..");
const authoring = join(root, "src/authoring");
const legacy = (name: string) => join(authoring, `${name}.ride.json`);
const canonical = (name: string) => join(root, "oracle/rust-core/canonical", `${name}.kex`);
const text = (file: string) => readFileSync(file, "utf8");
function run(...args: string[]) {
    const result = Bun.spawnSync([process.env.KEXEDIT_NATIVE_BINARY ?? cli, ...args]);
    return { code: result.exitCode, stdout: result.stdout.toString(), stderr: result.stderr.toString() };
}
const reply = (stdout: string) => ({ code: 0, stdout, stderr: "" });
const refusal = (stderr: string, code = 1) => ({ code, stdout: "", stderr: `${stderr}\n` });
function temporary(block: (file: string) => void) {
    const dir = mkdtempSync(join(tmpdir(), "kex-oracle-"));
    try { block(join(dir, "ride.kex")); } finally { rmSync(dir, { recursive: true, force: true }); }
}

for (const name of ["straight", "retime", "body-rates", "geometric-handoff", "first-drop", "manual"]) {
    test(`canonical bytes: ${name} legacy and native reopen`, () => {
        const expected = text(canonical(name));
        for (const file of [legacy(name), canonical(name)]) {
            check(name, file, run("get", file), reply(expected));
        }
        if (name !== "first-drop") temporary(file => {
            const original = text(legacy(name));
            writeFileSync(file, original);
            const ops = '[{"p":["initial","speed"],"od":6,"oi":7}]';
            check(name, "edit version guard", run("apply", file, ops), refusal("apply requires a version 5 ride"));
            check(name, "read-only bytes", text(file), original);
        });
    }, 2_000);
}

test("safe tick limit and malformed documents are distinguished from evaluation failure", () => temporary(file => {
    const base = text(canonical("first-drop"));
    const limit = 9007199254740991;
    const input = (length: number) => base.replace('"length": 650', `"length": ${length}`);
    writeFileSync(file, input(limit));
    check("safe-tick", "get", run("get", file), reply(input(limit)));
    for (const [id, raw, expected] of [
        ["unsafe-tick", input(limit + 1), "ride document length: expected a nonnegative safe integer tick"],
        ["duplicate-member", base.replace('"kex": 1', '"kex": 1, "k\\u0065x": 1'), "ride document root.kex: duplicate JSON member"],
        ["packed-initial", base.replace('"speed": 6.7', '"speed": 1e40'), "ride document initial.speed: expected a finite Float32 value"],
        ["overflow-number", base.replace('"speed": 6.7', '"speed": 1e999'), "ride document initial.speed: expected a finite number"],
    ]) {
        writeFileSync(file, raw);
        check(id, "get", run("get", file), refusal(expected));
    }
}));

test("atomic legacy upgrade, signed-zero inverse and canonical undo", () => temporary(path => {
    const id = "atomic-edit";
    const file = join(dirname(path), "ride.ride.json");
    const original = text(legacy("first-drop"));
    const base = text(canonical("first-drop"));
    writeFileSync(file, original);
    check(id, "read-only canonical get", run("get", file), reply(base));
    const speed = '{"p":["initial","speed"],"od":6.7,"oi":-0}';
    const stale = run("apply", file, `[${speed},{"p":["length"],"od":651,"oi":652}]`);
    const unchanged = "No changes written. Read the ride again and review the edit before retrying.";
    check(id, "failed result", stale, refusal(`Edit refused at length (op 1): expected 651, found 650.\n${unchanged}`));
    check(id, "failed file retains legacy bytes", text(file), original);
    const edit = run("apply", file, `[${speed}]`);
    check(id, "apply status", [edit.code, edit.stderr], [0, ""]);
    // Compare the inverse as bytes, including the sign on the old value.
    check(id, "inverse", edit.stdout,
        '[{"p":["initial","speed"],"od":-0,"oi":6.7}]\n');
    check(id, "edited file", text(file), base.replace('"speed": 6.7', '"speed": -0'));
    const wrongUndo = run("undo", file, edit.stdout.replace("-0", "0"));
    check(id, "unsigned inverse refusal", wrongUndo, refusal(`Edit refused at initial.speed (op 0): expected 0, found -0.\n${unchanged}`));
    check(id, "refused undo file", text(file), base.replace('"speed": 6.7', '"speed": -0'));
    const inverse = join(dirname(path), "inverse.json");
    writeFileSync(inverse, edit.stdout);
    const undone = run("undo", file, "--ops-file", inverse);
    check(id, "undo status", [undone.code, undone.stderr], [0, ""]);
    check(id, "undo.stdout", undone.stdout, base);
    check(id, "restored file", text(file), base);
}), 2_000);

const driven = (value: number, limit: number) => `speedMps ${value} m/s; accel limit ${limit} m/s²`;
const angular = (quantity: string, value: number) =>
    `${quantity} ${Object.is(value, -0) ? "-0" : value} ${quantity.endsWith("G") ? "g" : quantity.endsWith("Meter") ? "rad/m" : "rad/s"}`;
const sample = (pitch: string, p: number, yaw: string, y: number, r: number, speed: string, roll = "rollRadPerSecond") =>
    `Pitch: ${angular(pitch, p)}\nYaw: ${angular(yaw, y)}\nRoll: ${angular(roll, r)}\nSpeed: ${speed}\n`;
const at = (tick: number, lanes: string) => reply(`Input step: ${tick} (starts at tick ${tick})\n${lanes}`);
const legacyForce = (p: number, r: number, speed: string) => sample("normalG", p, "lateralG", 0, r, speed);

test("sample matrix probes before, at and after the seam and both out-of-range ends", () => temporary(file => {
    const v1 = JSON.parse(text(legacy("straight")));
    v1.spans[0].normal.push({ tick: 50, value: 1.5, ease: "hold" });
    const v5 = JSON.parse(text(canonical("first-drop")));
    v5.initialLanes.pitch.value = 1;
    v5.length = 4;
    v5.transitions = [[0, 2, 2], [2, 4, 4]].map(([start, end, to]) =>
        ({ lane: "pitch", quantity: "normalG", start, end, to, shape: { id: "linear", params: null } }));
    writeFileSync(file, JSON.stringify(v1));
    const manual = JSON.parse(text(legacy("manual")));
    const probe = (id: string, path: string, length: number, start: number, expected: string[]) => {
        for (const tick of [-1, length]) check(id, `sample.${tick}.error`, run("sample", path, String(tick)),
            refusal(tick < 0 ? "sample step: expected a nonnegative integer" : `sample step: expected an integer in [0, ${length})`));
        for (const [i, value] of expected.entries()) {
            const tick = start + i;
            check(id, `sample.${tick}`, run("sample", path, String(tick)), at(tick, value));
        }
    };
    const speed6 = driven(6, 1), free = "free";
    probe("v1-hold", file, 100, 49, [1, 1.5, 1.5].map(p => legacyForce(p, 0, speed6)));
    probe("v2-span", legacy("retime"), 140, 99, [legacyForce(0.8, 0, driven(8.5, 1.5)),
        legacyForce(1, 0, driven(8, 1)), legacyForce(1, 0, driven(8, 1))]);
    // V3 has one constant span, so its only seams are the range edges.
    probe("v3-constant", legacy("body-rates"), 100, 0,
        [sample("pitchRadPerSecond", 0, "yawRadPerSecond", 0, 1, driven(7.125, 2))]);
    const force = sample("normalG", 0.21904, "lateralG", -1.08928, 0.6, driven(10, 1));
    const geometry = sample("pitchRadPerMeter", -0.048, "yawRadPerMeter", 0.064, 0.06, driven(10, 1), "rollRadPerMeter");
    probe("v4-handoff", legacy("geometric-handoff"), 75, 19, [force, geometry, geometry]);
    writeFileSync(file, JSON.stringify(v5));
    probe("v5-centers", file, 4, 1, [1.75, 2.5, 3.5].map(p => legacyForce(p, 0, free)));
    // Extend the last free region so there is a tick after the transition.
    manual.length = 4;
    for (const lane of ["pitch", "yaw", "roll"]) {
        manual.lanes[lane][0].values.push(0);
        manual.lanes[lane][0].end = 4;
    }
    manual.lanes.speed[1].end = 4;
    writeFileSync(file, JSON.stringify(manual).replace('"values":[0.1,0.2,0.15,0]', '"values":[0.1,0.2,0.15,-0]'));
    probe("v6-free", file, 4, 1, [
        sample("pitchRadPerSecond", 0.2, "yawRadPerSecond", 0.4, 0.1, driven(7, 20)),
        sample("pitchRadPerSecond", 0.15, "yawRadPerSecond", 0.5, 0.2, free),
        sample("pitchRadPerSecond", -0, "yawRadPerSecond", 0, 0, free),
    ]);
}), 8_000);

test("solve reports the first tied noninitial extremum and exact evaluation diagnostic", () => temporary(file => {
    const id = "solve-extrema";
    const doc = JSON.parse(text(legacy("manual")));
    doc.initial = { position: [0, 0, 0], rotation: [0, 0, 0, 1], speed: 1 };
    for (const lane of ["pitch", "yaw", "roll"]) doc.lanes[lane][0].values = [0, 0, 0];
    doc.lanes.speed = [{ start: 0, end: 3, quantity: "speedMps", values: [1, 2, 2], accelerationLimit: 100 }];
    writeFileSync(file, JSON.stringify(doc));
    const distance = Math.fround(0.045); // Trapezoids at 100 Hz: .01 + .015 + .02.
    check(id, "solve", run("solve", file), reply(`Verdict: complete
Ticks: 3 of 3
Signed distance [m]: ${distance}
Height [m]: min 0 @0 max 0 @0
Speed [m/s]: min 1 @0 max 2 @2
Normal [g]: min 1 @0 max 1 @0
Lateral [g]: min 0 @0 max 0 @0
Position [m]: 0 0 ${-distance}
Rotation [xyzw]: 0 0 0 1
Omega [rad/s]: 0 0 0
End speed [m/s]: 2
End acceleration [m/s²]: 0
`));
    check(id, "scalar-limit.sample", run("sample", file, "2"),
        at(2, sample("pitchRadPerSecond", 0, "yawRadPerSecond", 0, 0, driven(2, 100))));
    const bad = JSON.parse(text(legacy("straight")));
    bad.spans[0].normal.push({ tick: 25, value: -1e308, ease: "hold" });
    writeFileSync(file, JSON.stringify(bad));
    check("nonfinite-refusal", "solve", run("solve", file), { code: 2, stdout: "",
        stderr: "evaluation error: normal discriminant: nonfinite refusal values (need 0, have -Infinity)\n" });
}), 2_000);

test("saved force rides serialize finite refusal but reject a nonfinite lateral payload", () => temporary(file => {
    const doc = JSON.parse(text(legacy("straight")));
    doc.constants = { g: 8, heartToCom: 1, mass: 1, friction: 0, drag: 0 };
    doc.initial.speed = 8;
    doc.spans[0].target[0].value = 8;
    // D = 64 - 32(n-1). At n=4, refusal is finite and no row is accepted.
    doc.spans[0].normal[0].value = 4;
    writeFileSync(file, JSON.stringify(doc));
    check("finite-refusal", "solve", run("solve", file), reply(`Verdict: unsatisfiable
Ticks: 0 of 100
Refusal tick: 0
Refusal lane: forces
Refusal quantity: normal discriminant
Need [m²/s²]: >= 0
Have [m²/s²]: -32
Signed distance [m]: 0
Height [m]: min 0 @0 max 0 @0
Speed [m/s]: min 8 @0 max 8 @0
Normal [g]: min 1 @0 max 1 @0
Lateral [g]: min 0 @0 max 0 @0
Position [m]: 0 0 0
Rotation [xyzw]: 0 0 0 1
Omega [rad/s]: 0 0 0
End speed [m/s]: 8
End acceleration [m/s²]: 0
`));
    // Infinite discriminant and numerator yield NaN pitch, not a normal verdict.
    doc.constants.heartToCom = 1e308;
    doc.spans[0].normal[0].value = -2e307;
    writeFileSync(file, JSON.stringify(doc));
    check("lateral-overflow", "solve", run("solve", file), { code: 2, stdout: "",
        stderr: "evaluation error: lateral denominator × speed: nonfinite refusal values (need 0, have NaN)\n" });
}), 2_000);

test("observe distinguishes a query refusal, an evaluation failure and uncovered data", () => temporary(file => {
    const id = "observe-streams";
    const straight = JSON.parse(text(legacy("straight")));
    writeFileSync(file, JSON.stringify(straight));
    check(id, "uncovered", run("observe", file, "0", "--offset", "100"), reply(`Verdict: complete
Ticks: 100 of 100
Observation: unavailable
Observation tick: 0
Offset [m]: 100
`));
    straight.initial.speed = -6;
    straight.spans[0].target[0].value = -6;
    writeFileSync(file, JSON.stringify(straight));
    check(id, "query refusal", run("observe", file, "0", "--offset", "1"), refusal(
        "nonzero offset requires a forward traversal (nonnegative speed and strictly increasing distance)"));
    straight.spans[0].normal[0].value = -1e308;
    writeFileSync(file, JSON.stringify(straight));
    check(id, "evaluation failure", run("observe", file, "0"), { code: 2, stdout: "",
        stderr: "evaluation error: normal discriminant: nonfinite refusal values (need 0, have -Infinity)\n" });
}), 2_000);
