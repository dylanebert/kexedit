import { readFileSync } from 'node:fs';
import { createHash } from 'node:crypto';
import assert from 'node:assert/strict';

const [file, count, rounds, distance] = process.argv.slice(2);
const input = readFileSync(file);
const modules = ['rust/target/wasm32-unknown-unknown/release', 'viewer/target'].map(dir =>
    new WebAssembly.Instance(new WebAssembly.Module(readFileSync(`src/authoring/${dir}/kexedit_view.wasm`))).exports);
if (process.argv[6]) modules.push(new WebAssembly.Instance(new WebAssembly.Module(readFileSync(process.argv[6]))).exports);
const pages = w => w.memory.buffer.byteLength / 65536;
const history = modules.map(w => [pages(w)]);
const hashes = [];
const warm = 16;
for (let i = 0; i < +rounds + warm; ++i) {
    const order = [i % 2, 1 - i % 2];
    if (!i && modules[2]) order.push(2);
    for (const j of order) {
        const w = modules[j];
        const p = w.view_input_alloc(input.length);
        assert(p);
        new Uint8Array(w.memory.buffer, p, input.length).set(input);
        const start = performance.now();
        const h = w.view_solve(p, input.length);
        const ms = performance.now() - start;
        assert(h);
        w.view_input_free(p, input.length);
        function span(k) {
            const s = w.view_result_span(h, k);
            assert(s >> 32n);
            return Buffer.from(w.memory.buffer, Number(s & 0xffffffffn), Number(s >> 32n));
        }
        const header = JSON.parse(span(0));
        assert.equal(header.trajectory.endTick, +count);
        assert.equal(header.trajectory.endReason, 'complete');
        assert.equal(header.path.header.length, +distance);
        assert.equal(span(1).length, 64 * (+count + 1));
        const hash = createHash('sha256').update(span(0)).update(span(1)).update(span(2)).update(span(4)).digest('hex');
        hashes[j] ??= hash;
        assert.equal(hash, hashes[j]);
        w.view_result_free(h);
        history[j].push(pages(w));
        if (i >= warm) console.log(j, ms);
    }
}
console.error('pages', JSON.stringify(history), 'digests', hashes);
if (modules[2]) assert.equal(hashes[2], hashes[1]);
