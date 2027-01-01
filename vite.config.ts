import { svelte } from "@sveltejs/vite-plugin-svelte";
import { shallot } from "@dylanebert/shallot/vite";
import { defineConfig } from "vite";

export default defineConfig({
    plugins: [svelte(), shallot()],
    resolve: { alias: process.env.KEXEDIT_VIEW === "blood" ? [{
        find: /^\.\/rust\/target\/wasm32-unknown-unknown\/release\/kexedit_view\.wasm(?=\?)/,
        replacement: "./viewer/target/kexedit_view.wasm",
    }] : [] },
});
