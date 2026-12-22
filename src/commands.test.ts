import { expect, test } from "bun:test";
import { commandsById, createCommandResolver, resolveCommand, toolbarGroups } from "./commands";

const keypress = (key: string) => ({
    key, shiftKey: false, altKey: false, ctrlKey: false, metaKey: false,
    repeat: false, isComposing: false, defaultPrevented: false,
});
const state = {
    snapshot: { riderView: false, showingObservations: false, length: 400, playhead: 200, headerRate: 100 },
    canFrame: true,
    toggleObservations() {}, toggleRiderView() {}, frame() {}, scrub() {},
};

test("toolbar groups name registered commands without repeats", () => {
    const ids = toolbarGroups.flat();
    expect(ids.length).toBeGreaterThan(0);
    for (const id of ids) expect(commandsById.has(id)).toBe(true);
    expect(new Set(ids).size).toBe(ids.length);
});

test("refuses duplicate bindings even when key case differs", () => {
    const command = commandsById.get("observations")!;
    expect(() => createCommandResolver([command, { ...command, id: "other", binding: { key: "o" } }]))
        .toThrow("Duplicate command binding");
});

for (const flag of ["shiftKey", "altKey", "ctrlKey", "metaKey", "repeat", "isComposing", "defaultPrevented"] as const) {
    test(`ignores rider shortcut with ${flag}`, () => {
        expect(resolveCommand(keypress("r"), state)?.id).toBe("rider");
        expect(resolveCommand({ ...keypress("r"), [flag]: true }, state)).toBeUndefined();
    });
}

test("does not dispatch a disabled command", () => {
    let calls = 0;
    const disabledState = { ...state, toggleObservations: () => { calls++; } };
    const enabledState = { ...disabledState, snapshot: { ...state.snapshot, observations: {} } };
    const event = keypress("o");
    resolveCommand(event, enabledState)?.run(enabledState);
    expect(calls).toBe(1);
    resolveCommand(event, disabledState)?.run(disabledState);
    expect(calls).toBe(1);
});

test("arrows step one tick or one second with Shift", () => {
    const ticks: number[] = [];
    const stepping = { ...state, scrub: (tick: number) => ticks.push(tick) };
    for (const key of ["ArrowLeft", "ArrowRight"]) {
        for (const shiftKey of [false, true]) {
            resolveCommand({ ...keypress(key), shiftKey }, stepping)?.run(stepping);
        }
    }
    expect(ticks).toEqual([199, 100, 201, 300]);
});
