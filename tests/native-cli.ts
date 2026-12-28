import { fileURLToPath } from "node:url";

export const cli = fileURLToPath(new URL("../bin/kexedit", import.meta.url));
