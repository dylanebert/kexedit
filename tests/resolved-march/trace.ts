import { align, fields } from "../../oracle/rust-core/rk4";
import { check, compare } from "../../oracle/rust-core/compare";

export type Trace = readonly (readonly number[])[];

export function compareTrace(
    caseId: string, actual: Trace, expected: Trace,
    boundsAt: (tick: number) => readonly number[], geometric = false,
) {
    check(caseId, "trace.length", actual.length, expected.length);
    for (const [tick, row] of actual.entries()) {
        const at = `tick ${tick}`;
        check(caseId, `${at} component count`, row.length, fields.length);
        const bounds = boundsAt(tick);
        const values = geometric ? align(row, expected[tick]) : row;
        for (const [j, field] of fields.entries()) {
            compare(caseId, `${at} ${field}`, values[j], { kind: "scalar", value: expected[tick][j], bound: bounds[j] });
        }
    }
}
