import type { Plugin, System, World } from "@dylanebert/shallot";
import { LaneDisplay, readRide, RideHeader, Transport, type RideEntity } from "./ride";
import { scrub } from "./trajectory/transport";
import { MotionPlugin, TransportSystem } from "./playback";
import { projectLanes, type LaneSpan } from "./timeline/lanes";
import { observationSeries, projectObservations, type ObservationTrace } from "./timeline/observations";
import { RiderView } from "./rider-view";

type Observations = { traces: ObservationTrace[]; error?: undefined } | { traces?: undefined; error: string };

export interface TransportSnapshot {
    playhead: number; length: number; headerRate: number; playing: boolean; rate: number;
    loop: boolean; endReason: string; endTick: number; refusal?: RideEntity["refusal"]; held: boolean;
    lanes: LaneSpan[][]; observations?: Observations; showingObservations: boolean; riderView?: boolean;
}
type Listener = (snapshot: TransportSnapshot | null) => void;
export const TransportObservers = { create: () => new Set<() => void>() };
const TransportObservationSystem: System = {
    name: "KexEditTransportObservation", group: "simulation", after: [TransportSystem],
    update(world) {
        for (const publish of world.resource(TransportObservers)) publish();
    },
};
export const TransportObservationPlugin: Plugin = {
    name: "KexEditTransportObservation", dependencies: [MotionPlugin], systems: [TransportObservationSystem],
};
export const TRANSPORT_CONTEXT = Symbol("KexEdit transport");

/** One editor's UI bridge. Disposal releases its World; no app shares state or subscriptions. */
export function createTransport() {
    let world: World | undefined;
    let toggleRider: (() => boolean) | undefined;
    let snapshot: TransportSnapshot | null = null;
    const listeners = new Set<Listener>();
    let offset = 0;
    let showingObservations = false;
    let cached: { source: RideEntity; offset: number; display: Pick<TransportSnapshot, "lanes" | "observations"> } | undefined;
    function timelineDisplay(world: World, ride: RideEntity) {
        if (cached && cached.source.lanes === ride.lanes && cached.source.trajectory === ride.trajectory
            && cached.source.observe === ride.observe && cached.offset === offset) return cached.display;
        const { ranges } = world.resource(LaneDisplay);
        let observations: Observations | undefined;
        let lanes: LaneSpan[][] | undefined;
        if (ride.observe) {
            try {
                const series = observationSeries(ride.observe(offset));
                const { endTick } = ride.header;
                observations = { traces: projectObservations(series, endTick, ranges) };
                lanes = projectLanes(ride.lanes, ranges, tick => tick <= endTick ? series.speed.valueAt(tick) : null);
            } catch (error) {
                observations = { error: error instanceof Error ? error.message : String(error) };
            }
        }
        const display = { lanes: lanes ?? projectLanes(ride.lanes, ranges), observations };
        cached = { source: ride, offset, display };
        return display;
    }
    const publish = () => {
        const eid = world && [...world.query([RideHeader, Transport])][0];
        if (world && eid !== undefined) {
            const ride = readRide(world, eid);
            snapshot = { ...ride.transport, length: ride.header.length, headerRate: ride.header.rate,
                endReason: ride.header.endReason, endTick: ride.header.endTick, refusal: ride.refusal,
                ...timelineDisplay(world, ride), showingObservations,
                riderView: toggleRider && world.resource(RiderView).active,
                held: ride.header.endReason !== "complete" && ride.transport.playhead > ride.header.endTick };
        } else {
            cached = undefined;
            snapshot = null;
        }
        for (const listener of listeners) listener(snapshot);
    };
    const write = (action: (world: World, eid: number) => void) => {
        const eid = world && [...world.query([RideHeader, Transport])][0];
        if (world && eid !== undefined) { action(world, eid); publish(); }
    };
    return {
        bind(next: World, toggle?: () => boolean) {
            if (world) throw new Error("transport is already bound");
            world = next;
            toggleRider = toggle;
            const observers = next.resource(TransportObservers);
            observers.add(publish);
            next.onDispose(() => {
                observers.delete(publish);
                world = undefined;
                toggleRider = undefined;
                publish();
            });
            publish();
        },
        subscribe(listener: Listener) { listeners.add(listener); listener(snapshot); return () => { listeners.delete(listener); }; },
        snapshot: () => snapshot,
        toggleRiderView() {
            if (toggleRider?.()) publish();
        },
        toggleObservations() {
            if (!snapshot?.observations) return;
            showingObservations = !showingObservations;
            publish();
        },
        setObservationOffset(meters: number) {
            if (offset === meters) return;
            offset = meters;
            publish();
        },
        togglePlaying() { write((w, eid) => w.storage(Transport).playing.set(eid, snapshot?.playing ? 0 : 1)); },
        setPlaying(playing: boolean) { write((w, eid) => w.storage(Transport).playing.set(eid, +playing)); },
        setRate(rate: number) {
            if (!Number.isFinite(rate) || rate < 0) throw new Error("transport rate: expected finite >= 0");
            write((w, eid) => w.storage(Transport).rate.set(eid, rate));
        },
        scrub(playhead: number) { write((w, eid) => w.storage(Transport).playhead.set(eid, scrub(playhead, readRide(w, eid).header))); },
    };
}
export type EditorTransport = ReturnType<typeof createTransport>;
