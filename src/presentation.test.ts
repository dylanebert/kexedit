import { expect, test } from "bun:test";
import { carStations, carWireframe, DEFAULT_TRAIN_DISPLAY } from "./presentation";

test("default wireframes use four centered stations at fixed pitch and twelve edges each", () => {
    const stations = carStations(DEFAULT_TRAIN_DISPLAY);
    expect(stations).toHaveLength(4);
    for (const [i, station] of stations.entries()) {
        expect(station).toBeCloseTo((1.5 - i) * 2.45, 10);
        expect(carWireframe(DEFAULT_TRAIN_DISPLAY.cars[i]).segments.count).toBe(12);
    }
    const [long, short] = [{ ...DEFAULT_TRAIN_DISPLAY.cars[0], length: 4 }, DEFAULT_TRAIN_DISPLAY.cars[1]];
    const [nose, tail] = carStations({ cars: [long, short], gap: 0.25 });
    expect(nose + long.length / 2).toBeCloseTo(-(tail - short.length / 2), 10);
    expect(nose - long.length / 2 - (tail + short.length / 2)).toBeCloseTo(0.25, 10);
});
