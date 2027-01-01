import { dlopen, suffix } from "bun:ffi";
import { join } from "node:path";

const cwd = join(import.meta.dir, "../../src/trajectory/kinematics");

export async function bloodTrace(target: "native" | "wasm", entry: "resolvedTrace" | "policyTrace" | "publicationTrace" | "validateTrace" | "observationTrace" | "pathTrace" = "resolvedTrace") {
    const native = target === "native";
    const path = join(cwd, `trace.${native ? suffix : "wasm"}`);
    const flags = native ? [] : ["--target", "wasm32-unknown-unknown"];
    const build = Bun.spawnSync(["blood", "build", "--release", "--emit", "cdylib", ...flags, "-o", path],
        { cwd, stderr: "inherit" });
    if (!build.success) throw new Error(`Blood ${target} build failed`);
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
