<script module lang="ts">
    import type { TransportSnapshot } from "./transport";

    declare global {
        interface Window {
            kexedit?: {
                openRide(source: string | File): Promise<
                    Pick<TransportSnapshot, "length" | "endReason" | "endTick"> & { version: number; warning?: string }
                >;
            };
        }
    }
</script>

<script lang="ts">
    import type { CapabilityOutcome } from "./capability";
    import { onMount, setContext } from "svelte";
    import { version } from "../package.json";
    import { createTransport, TRANSPORT_CONTEXT } from "./transport";
    const transport = createTransport();
    setContext(TRANSPORT_CONTEXT, transport);
    import Panel from "./Panel.svelte";
    import Timeline from "./Timeline.svelte";
    import View from "./View.svelte";
    import { loadSavedRideReader } from "./authoring/view-module";
    import { createRideSelection } from "./ride-selection";
    import type { ProjectRide } from "./world";
    import { hostViewExchange, hostViewOffsetHeader, hostViewPage, hostViewRide } from "./authoring/host-view-route";
    let project: ProjectRide | undefined;
    let reader: ReturnType<typeof loadSavedRideReader> | undefined;
    const hosted = location.pathname === hostViewPage;
    const sessionKey = "kexedit-host-view-session";
    const hostViewHeadings = {
        join: "Could not open the ride link",
        read: "The shared ride is unavailable",
        show: "The ride could not be displayed",
    };
    type HostViewFailure = { heading: string; detail: string };
    let token = hosted ? location.hash.slice(1) : "";
    if (token) history.replaceState(history.state, "", hostViewPage);
    const lifetime = new AbortController();
    let poll: ReturnType<typeof setTimeout> | undefined;
    const selection = createRideSelection();
    let shellReady = $state(false);
    let savedVerdict = $state<Awaited<ReturnType<typeof openRide>>>();
    let savedError = $state.raw<HostViewFailure>();
    let copyFeedback = $state<string>();

    function failHostView(step: keyof typeof hostViewHeadings, route: string, cause: unknown) {
        if (lifetime.signal.aborted) return;
        const reason = cause instanceof Response ? `HTTP ${cause.status}`
            : cause instanceof Error ? `${cause.name}: ${cause.message}` : `Error: ${String(cause)}`;
        savedError = {
            heading: hostViewHeadings[step],
            detail: `Step: ${step} (${route})\n${reason}\nTime: ${new Date().toISOString()}`,
        };
        copyFeedback = undefined;
    }

    async function copyDetails(failure: HostViewFailure) {
        let label: string;
        try {
            await navigator.clipboard.writeText(`KexEdit ${version}\n${failure.detail}\n\nUser agent: ${navigator.userAgent}`);
            label = "Copied";
        } catch {
            label = "Copy failed";
        }
        if (savedError === failure) copyFeedback = label;
    }
    /** Open saved JSON text or a File read-only, and return the projected ride's verdict. */
    async function openRide(source: string | File, rewind = true, offset = 0, onProjectAttempt?: () => void) {
        if (!shellReady || !project) throw new Error("KexEdit view is not ready");
        return selection.open(async check => {
            const text = typeof source === "string" ? source : new Uint8Array(await source.arrayBuffer());
            check();
            reader ??= loadSavedRideReader().catch(error => { reader = undefined; throw error; });
            return { text, read: await reader };
        }, ({ read, text }) => {
            if (!project) throw new Error("Ride open was superseded");
            onProjectAttempt?.();
            let version: number;
            let warning: string | undefined;
            if (typeof text === "string") version = project(read, text, hosted);
            else {
                const file = read(text);
                warning = file.warning;
                // Converted files carry no viewer overrides.
                version = project(() => file, file.converted ? "{}" : new TextDecoder().decode(text));
            }
            transport.setObservationOffset(offset);
            // Opening starts paused at zero; a followed host edit keeps the person's playback.
            if (rewind) transport.setPlaying(false);
            transport.scrub(rewind ? 0 : transport.snapshot()!.playhead);
            const { length, endReason, endTick } = transport.snapshot()!;
            const verdict = { version, length, endReason, endTick, ...(warning && { warning }) };
            savedVerdict = verdict;
            return verdict;
        });
    }

    async function viewReady() {
        shellReady = true;
        if (!hosted) return;
        const request = (route: string, bearer: string, method = "GET") => fetch(route, {
            method,
            signal: lifetime.signal,
            credentials: "omit",
            redirect: "error",
            headers: { Authorization: `Bearer ${bearer}` },
        });
        let session: string;
        const joinRoute = token ? `POST ${hostViewExchange}` : hostViewPage;
        try {
            if (token) {
                const exchange = request(hostViewExchange, token, "POST");
                token = "";
                const response = await exchange;
                if (!response.ok) {
                    failHostView("join", joinRoute, response);
                    return;
                }
                session = await response.text();
                sessionStorage.setItem(sessionKey, session);
            } else {
                session = sessionStorage.getItem(sessionKey) ?? "";
                if (!session) throw new Error("Missing host view session");
            }
        } catch (error) {
            failHostView("join", joinRoute, error);
            return;
        }
        let previous: string | undefined;
        let previousOffset: number | undefined;
        const follow = async () => {
            const requested = selection.current();
            try {
                const response = await request(hostViewRide, session);
                if (response.status === 403) {
                    failHostView("join", `GET ${hostViewRide}`, response);
                    return;
                }
                if (!response.ok) {
                    failHostView("read", `GET ${hostViewRide}`, response);
                    return;
                }
                const text = await response.text();
                if (lifetime.signal.aborted) return;
                const offset = Number(response.headers.get(hostViewOffsetHeader) ?? 0);
                if (requested() && (text !== previous || offset !== previousOffset)) {
                    const first = !savedVerdict;
                    try {
                        await openRide(text, first, offset, () => {
                            // Retry reader acquisition, but don't solve the same rejected ride on every poll.
                            previous = text;
                            previousOffset = offset;
                        });
                        savedError = undefined;
                    } catch (error) {
                        failHostView("show", `GET ${hostViewRide}`, error);
                    }
                }
                if (!lifetime.signal.aborted) poll = setTimeout(follow, 250);
            } catch (error) {
                failHostView("read", `GET ${hostViewRide}`, error);
            }
        };
        await follow();
    }

    let shell: HTMLElement;
    onMount(() => {
        const controls = { openRide };
        if (!hosted) window.kexedit = controls;
        const textContent = (target: EventTarget | null) => target instanceof HTMLElement &&
            (target.isContentEditable || target.matches('textarea:not(:disabled), input:not(:disabled):is(:not([type]), [type="text"], [type="search"], [type="email"], [type="url"], [type="password"], [type="number"])'));
        const preventFocus = (event: PointerEvent) => {
            if (event.target instanceof Element && !textContent(event.target) &&
                event.target.closest('button, input, select, [tabindex], canvas')) {
                event.preventDefault();
                if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
            }
        };
        const releaseFocus = (event: FocusEvent) => {
            if (event.target instanceof HTMLElement && !textContent(event.target)) event.target.blur();
        };
        shell.addEventListener('pointerdown', preventFocus, true);
        shell.addEventListener('focusin', releaseFocus);
        return () => {
            selection.dispose();
            reader = undefined;
            if (window.kexedit === controls) delete window.kexedit;
            lifetime.abort();
            clearTimeout(poll);
            project = undefined;
            shell.removeEventListener('pointerdown', preventFocus, true);
            shell.removeEventListener('focusin', releaseFocus);
        };
    });

    let entranceArmed = $state(false);
    let capability = $state<CapabilityOutcome | null>(null);

    // Reveal the layout first. The first RAF records a visible, splash-free frame; the second
    // RAF arms the compositor entrance after that frame has painted.
    $effect(() => {
        if (!shellReady) return;
        let cleanupArm = () => {};
        const visibleFrame = requestAnimationFrame(() => {
            const armFrame = requestAnimationFrame(() => {
                entranceArmed = true;
            });
            cleanupArm = () => cancelAnimationFrame(armFrame);
        });
        return () => {
            cancelAnimationFrame(visibleFrame);
            cleanupArm();
        };
    });
</script>

<svelte:head>
    <meta name="theme-color" content="#1d2021" />
</svelte:head>

<main
    bind:this={shell}
    class={`shell${shellReady ? "" : " shell-booting"}${entranceArmed ? " shell-entrance-armed" : ""}`}
    data-region="shell"
    data-shell-ready={shellReady}
    data-ride-version={savedVerdict?.version}
    data-ride-length={savedVerdict?.length}
    data-ride-end-tick={savedVerdict?.endTick}
    data-capability={capability?.status ?? "checking"}
    aria-hidden={!shellReady || !!savedError}
    inert={!!savedError}
>
    <Panel title="View" region="view">
        <View onProject={(apply) => (project = apply)} onCapability={(outcome) => (capability = outcome)} onReady={viewReady} />
    </Panel>
    <Panel title="Timeline" region="timeline">
        <Timeline />
    </Panel>
</main>

{#if savedVerdict?.warning}
    <output style="position: fixed; top: 1rem; left: 1rem">{savedVerdict.warning}</output>
{/if}
{#if savedError}
    <div class="startup-capability" role="alert">
        <div class="startup-capability-card">
            <h1>{savedError.heading}</h1>
            <pre class="startup-capability-detail">{savedError.detail}</pre>
            <button class="startup-capability-copy" type="button" onclick={() => savedError && copyDetails(savedError)}>
                {copyFeedback ?? "Copy details"}
            </button>
        </div>
    </div>
{/if}

{#if capability?.status === "block"}
    <div class="startup-capability" data-region="capability-block" role="alert" aria-live="assertive">
        <div class="startup-capability-card">
            <p class="startup-capability-kicker">KexEdit cannot start</p>
            <h1>WebGPU is required</h1>
            <p>{capability.reason}</p>
        </div>
    </div>
{/if}
