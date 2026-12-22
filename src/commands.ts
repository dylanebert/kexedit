type Binding = { key: string; shift?: boolean };
type Keypress = {
    key: string;
    shiftKey: boolean;
    altKey: boolean;
    ctrlKey: boolean;
    metaKey: boolean;
    repeat: boolean;
    isComposing: boolean;
    defaultPrevented: boolean;
};

type CommandState = {
    snapshot: {
        observations?: unknown;
        showingObservations: boolean;
        riderView?: boolean;
        length: number;
        playhead: number;
        headerRate: number;
    } | null;
    canFrame: boolean;
    toggleObservations: () => void;
    toggleRiderView: () => void;
    frame: () => void;
    scrub: (tick: number) => void;
};

type Command = {
    id: string;
    label: string;
    icon: "observations" | "rider" | null;
    binding: Binding;
    enabled: (state: CommandState) => boolean;
    checked: (state: CommandState) => boolean;
    run: (state: CommandState) => void;
};

const hasRide = (state: CommandState) => state.snapshot !== null;
const unchecked = () => false;

const commands: Command[] = [
    {
        id: "observations", label: "Observed motion", icon: "observations", binding: { key: "O" },
        enabled: (state) => !!state.snapshot?.observations,
        checked: (state) => state.snapshot?.showingObservations ?? false,
        run: (state) => state.toggleObservations(),
    },
    {
        id: "rider", label: "Rider view", icon: "rider", binding: { key: "R" },
        enabled: (state) => state.snapshot?.riderView !== undefined,
        checked: (state) => state.snapshot?.riderView ?? false,
        run: (state) => state.toggleRiderView(),
    },
    {
        id: "frame", label: "Frame all", icon: null, binding: { key: "F" },
        enabled: (state) => hasRide(state) && state.canFrame, checked: unchecked,
        run: (state) => state.frame(),
    },
    {
        id: "start", label: "Go to start", icon: null, binding: { key: "Home" },
        enabled: hasRide, checked: unchecked, run: (state) => state.scrub(0),
    },
    {
        id: "end", label: "Go to end", icon: null, binding: { key: "End" },
        enabled: hasRide, checked: unchecked,
        run: (state) => { if (state.snapshot) state.scrub(state.snapshot.length); },
    },
    ...([["ArrowLeft", -1], ["ArrowRight", 1]] as const).flatMap(([key, direction]) =>
        [false, true].map((shift): Command => ({
            id: `${direction < 0 ? "back" : "forward"}-${shift ? "second" : "tick"}`,
            label: `Step ${direction < 0 ? "back" : "forward"} one ${shift ? "second" : "tick"}`,
            icon: null, binding: { key, shift }, enabled: hasRide, checked: unchecked,
            run: (state) => {
                const ride = state.snapshot;
                if (ride) state.scrub(ride.playhead + direction * (shift ? ride.headerRate : 1));
            },
        }))),
];

export const commandsById = new Map(commands.map(command => [command.id, command]));
export const toolbarGroups: readonly (readonly string[])[] = [["observations", "rider"]];

export function commandHint({ label, binding }: Command) {
    const shortcut = `${binding.shift ? "Shift+" : ""}${binding.key}`;
    return { title: `${label} (${shortcut})`, "aria-keyshortcuts": shortcut };
}

const bindingId = (key: string, shift = false) => `${shift}:${key.toLowerCase()}`;

export function createCommandResolver(records: readonly Command[]) {
    const bindings = new Map<string, Command>();
    for (const command of records) {
        const id = bindingId(command.binding.key, command.binding.shift);
        if (bindings.has(id)) throw new Error(`Duplicate command binding: ${commandHint(command)["aria-keyshortcuts"]}`);
        bindings.set(id, command);
    }
    return (event: Keypress, state: CommandState): Command | undefined => {
        if (event.defaultPrevented || event.repeat || event.isComposing || event.altKey || event.ctrlKey || event.metaKey) return;
        const command = bindings.get(bindingId(event.key, event.shiftKey));
        if (command?.enabled(state)) return command;
    };
}

export const resolveCommand = createCommandResolver(commands);
