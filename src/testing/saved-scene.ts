import type { World } from "@dylanebert/shallot";
import { loadHeadlessRideReader } from "../authoring/view-module-headless";
import { createRideEntity as attach, publicationFrame } from "../ride";
import { editorWorld as scene, openSceneRide } from "../world";
import type { SavedRideDocument } from "../authoring/document";

const read = await loadHeadlessRideReader();

export function createRideEntity(world: World, document: SavedRideDocument) {
    return attach(world, publicationFrame(read(JSON.stringify(document))));
}

export function projectRideDocument(world: World, document: SavedRideDocument) {
    openSceneRide(world, read, JSON.stringify(document));
}

export function editorWorld(initial?: () => SavedRideDocument, ...options: [
    ranges?: Parameters<typeof scene>[1], train?: Parameters<typeof scene>[2],
]) {
    return scene(initial && (() => publicationFrame(read(JSON.stringify(initial())))), ...options);
}
