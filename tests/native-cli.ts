import { fileURLToPath } from "node:url";

export const cli = process.platform === "win32"
    ? process.env.KEXEDIT_NATIVE_BINARY ?? fileURLToPath(new URL(process.env.KEXEDIT_CORE === "blood"
        ? "../.artifacts/blood/kexedit.exe" : "../src/authoring/rust/target/release/kexedit.exe", import.meta.url))
    : fileURLToPath(new URL("../bin/kexedit", import.meta.url));
