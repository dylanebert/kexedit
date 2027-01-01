import gzip
import hashlib
import json
from pathlib import Path
from statistics import median
import subprocess as sp
import sys
from time import perf_counter_ns

sys.path.insert(0, 'blender')
from native import RideReader

out = Path('.artifacts/r22')
libs = ['r/release/libkexedit_authoring.so', 'b.so']
cli = [out / 'r/release/kexedit', out / 'b']
wasm = [Path('src/authoring') / folder / 'kexedit_view.wasm' for folder in
        ['rust/target/wasm32-unknown-unknown/release', 'viewer/target']]
rounds = int(sys.argv[1])


def report(name, rows):
    def stats(xs):
        return f'{median(xs):.4f} [{min(xs):.4f},{max(xs):.4f}]'
    print(name, *(stats(rows[j]) for j in range(2)))


def pairs(warm):
    for i in range(-warm, rounds):
        for j in (i % 2, 1 - i % 2):
            yield i, j


for file in [*cli, *(out / lib for lib in libs), *wasm]:
    data = file.read_bytes()
    if file not in wasm:
        sp.run(['strip', '-o', out / 'stripped', file], check=True)
        stripped = (out / 'stripped').read_bytes()
    else:
        stripped = data
    print(file, len(data), len(stripped), len(gzip.compress(stripped, 9)))

for file, ticks, distance in [('src/authoring/first-drop.kex', 650, 159.58270263671875),
                              (out / 'Taiga.kex', 9646, 1052.8145751953125)]:
    print(file, flush=True)
    data = Path(file).read_bytes()
    expected = {}
    for mode in ['', 'stages']:
        readers = [RideReader(out / mode / lib) for lib in libs]
        rows = [[], []]
        stages = [[[], []] for _ in range(4)]
        for i, j in pairs(6):
            r = readers[j]
            start = perf_counter_ns()
            h = r._solve(data, len(data))
            elapsed = (perf_counter_ns() - start) / 1e6
            assert h
            try:
                info = json.loads(r._copy(h, 0))
                poses = r._copy(h, 1)
            finally:
                r._free(h)
            assert (info['endReason'], info['endTick'], info['path']['length']) == ('complete', ticks, distance)
            assert len(poses) > 32 and len(poses) % 32 == 0
            if mode:
                marks = info.pop('marks')
                assert len(marks) == 5 and marks == sorted(marks)
                if i >= 0:
                    for series, a, b in zip(stages, marks, marks[1:]):
                        series[j].append((b-a)/1000)
            result = info, hashlib.sha256(poses).digest()
            assert expected.setdefault(j, result) == result
            if i >= 0:
                rows[j].append(elapsed)
        if mode:
            for label, samples in zip(['open', 'resolve', 'prefix', 'path'], stages):
                report(label, samples)
        else:
            report('reader', rows)
    rows = [[], []]
    rss = [[], []]
    outputs = {}
    for i, j in pairs(2):
        cmd = [cli[j], 'solve', file]
        start = perf_counter_ns()
        text = sp.check_output(cmd)
        elapsed = (perf_counter_ns() - start) / 1e6
        assert text.startswith(f'Verdict: complete\nTicks: {ticks} of {ticks}\nSigned distance [m]: {distance}\n'.encode())
        assert outputs.setdefault(j, text) == text
        if i >= 0:
            rows[j].append(elapsed)
            peak = sp.run([out / 'peak', *cmd], check=True, capture_output=True)
            assert peak.stdout == text
            rss[j].append(int(peak.stderr))
    report('solve', rows)
    report('KiB', rss)
    rows = [[], []]
    command = ['node', 'benchmarks/blood-core/view.mjs', file, str(ticks), str(rounds), str(distance)]
    if '--baseline' in sys.argv:
        assert sp.check_output([out / 'debug', 'solve', file]) == outputs[1]
        r = RideReader(out / 'debug.so')
        h = r._solve(data, len(data))
        assert h
        try:
            assert (json.loads(r._copy(h, 0)), hashlib.sha256(r._copy(h, 1)).digest()) == expected[1]
        finally:
            r._free(h)
        command.append(out / 'debug.wasm')
    for line in sp.check_output(command, text=True).splitlines():
        j, ms = line.split()
        rows[int(j)].append(float(ms))
    assert all(len(row) == rounds for row in rows)
    report('viewer', rows)
