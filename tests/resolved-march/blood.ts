import { dlopen, suffix } from "bun:ffi";
import { mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { join } from "node:path";

export const targets = ["native", "wasm"] as const;
const cwd = join(import.meta.dir, "../..");
let directory: string;
const built = new Set<string>();

export async function bloodTrace(target: "native" | "wasm", entry: "resolvedTrace" | "tickLayout" | "observationTrace" | "pathTrace" | "rideTrace" = "resolvedTrace") {
    const native = target === "native";
    if (!directory) {
        const root = join(cwd, ".artifacts");
        mkdirSync(root, { recursive: true });
        directory = mkdtempSync(join(root, "traces-"));
        process.on("exit", () => rmSync(directory, { recursive: true, force: true }));
    }
    const path = join(directory, `trace.${native ? suffix : "wasm"}`);
    if (!built.has(target)) {
        const flags = native ? [] : ["--target", "wasm32-unknown-unknown"];
        const build = Bun.spawnSync(["blood", "build", "traces", "--release", "--emit", "cdylib", ...flags, "-o", path],
            { cwd, stderr: "inherit" });
        if (!build.success) throw new Error(`Blood ${target} build failed`);
        built.add(target);
    }
    if (native) {
        const { symbols } = dlopen(path, {
            [entry]: { args: ["ptr", "usize", "ptr", "usize"], returns: "u32" } as const,
            blood_last_trap_code: { args: [], returns: "u32" },
        });
        return (src: Float64Array, rows: Float64Array) => {
            const count = symbols[entry](src, src.length, rows, rows.length);
            const trap = symbols.blood_last_trap_code();
            if (trap) throw new Error(`Blood native trap ${trap}`);
            return count;
        };
    }
    const module = new WebAssembly.Module(await Bun.file(path).arrayBuffer());
    const e = new WebAssembly.Instance(module).exports as unknown as {
        memory: WebAssembly.Memory;
        __wasm_call_ctors(): void;
        blood_alloc(bytes: number, alignment: number): number;
        blood_free(ptr: number, bytes: number): void;
    } & Record<typeof entry, (src: number, length: number, rows: number, capacity: number) => number>;
    e.__wasm_call_ctors();
    return (src: Float64Array, rows: Float64Array) => {
        const bytes = src.byteLength + rows.byteLength;
        const p = e.blood_alloc(bytes, 16) >>> 0;
        if (!p) throw new Error("Blood WASM allocation failed");
        const out = p + src.byteLength;
        new Float64Array(e.memory.buffer, p, src.length).set(src);
        new Float64Array(e.memory.buffer, out, rows.length).set(rows);
        const count = e[entry](p, src.length, out, rows.length);
        rows.set(new Float64Array(e.memory.buffer, out, rows.length));
        e.blood_free(p, bytes);
        return count;
    };
}
