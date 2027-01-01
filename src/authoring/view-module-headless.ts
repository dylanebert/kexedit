import { readFile } from "node:fs/promises";
import { createSavedRideReader } from "./view-wasm";

export const viewerArtifact = new URL("../../pkg/viewer/target/kexedit_view.wasm", import.meta.url);

export async function loadHeadlessRideReader() {
    const bytes = await readFile(viewerArtifact).catch(error => {
        if (error.code === "ENOENT") throw new Error("Saved-ride WASM is missing; run bun run build:view");
        throw error;
    });
    return createSavedRideReader(await WebAssembly.compile(bytes));
}
