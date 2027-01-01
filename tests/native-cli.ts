import { fileURLToPath } from "node:url";

export const nativeBinary = fileURLToPath(new URL(
    process.platform === "win32" ? "../.artifacts/blood/kexedit.exe" : "../.artifacts/blood/kexedit", import.meta.url));
export const cli = process.platform === "win32" ? nativeBinary : fileURLToPath(new URL("../bin/kexedit", import.meta.url));
