import { svelte } from "@sveltejs/vite-plugin-svelte";
import { shallot } from "@dylanebert/shallot/vite";
import { defineConfig } from "vite";
import { bloodView, editorDirectory } from "./src/authoring/product.js";

export default defineConfig({
    plugins: [svelte(), shallot()],
    build: { outDir: editorDirectory },
    resolve: { alias: bloodView ? [{
        find: /^\.\/rust\/target\/wasm32-unknown-unknown\/release\/kexedit_view\.wasm(?=\?)/,
        replacement: "./viewer/target/kexedit_view.wasm",
    }] : [] },
});
