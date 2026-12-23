"""Translate Taiga's A-free source data for the native guide fit."""

import argparse
import json
from pathlib import Path
import subprocess

import numpy as np

LANES = ('pitch', 'yaw', 'roll')
EXIT = 2071


def truncate(doc, length):
    doc['length'] = length
    for lane, regions in doc['lanes'].items():
        cut = [r for r in regions if r['start'] < length]
        cut[-1]['end'] = length
        for key in ('values', 'accelerationLimit'):
            if isinstance(cut[-1].get(key), list):
                cut[-1][key] = cut[-1][key][:length-cut[-1]['start']]
        doc['lanes'][lane] = cut
    return doc


def travel(trace):
    speed = np.frombuffer(trace, '<f8').reshape(-1, 8)[:, 7]
    return np.r_[0, np.cumsum((speed[1:] + speed[:-1]) * 0.005)]


def mapped_controls(original, history, map_ticks, end):
    # The frozen through layout: omissions, held targets and structural zeros.
    omit = {'pitch': {234}, 'yaw': {2986, 3364, 3439}, 'roll': {234, 1761, 2121, 3226, 3448}}
    lanes = {}
    for lane in LANES:
        keys = {tick: [value, skew] for tick, value, skew in history[lane]}
        ticks = [r['start'] for r in original['lanes'][lane] if r['start'] not in omit[lane]] + [5755]
        if lane == 'pitch':
            for start, stop in [(376, 535), (1286, 1349), (1433, 1485), (1732, 1814), (2121, 2342)]:
                keys[stop][0] = keys[start][0]
        elif lane == 'yaw':
            keys[1732] = [0, 1]
            keys[3272] = keys[3131]
            ticks.insert(ticks.index(3131)+1, 3272)
        else:
            keys[348][0] = keys[658][0]
            keys[2048][0] = 0
        times = np.rint(map_ticks(ticks))
        times[-1] = end
        lanes[lane] = [[float(t), *keys[k]] for t, k in zip(times, ticks)]
    return lanes


def active_variables(keys, end):
    result = []
    for lane, name in enumerate(LANES):
        a = keys[name]
        for i in range(1, len(a)-1):
            if a[i-1][0] >= end:
                break
            if i < len(a)-2:
                result.append([lane, i, i, 0, 12.0])
            value = a[i][1]
            if value in (0, a[i-1][1], a[-1][1]) or (lane == 0 and value == a[0][1]):
                continue
            result.append([lane, i, i + int(value == a[i+1][1]), 1, 0.25])
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ('archive', 'guide', 'rust_example', 'out'):
        parser.add_argument(arg, type=Path)
    parser.add_argument('--through', action='store_true', help='fit both free coasts through brake entry')
    a = parser.parse_args()
    a.out.mkdir(mode=0o700)

    def save(name, doc):
        path = a.out / name
        path.write_text(json.dumps(doc))
        return path

    def distance(name, doc):
        return travel(subprocess.check_output([a.rust_example, 'trace', save(name, doc)]))

    def read(path):
        return json.loads(path.read_text())

    old = distance('old-map.kex', truncate(read(a.archive / 'rides/A-full-prefix-comparison.kex'), 5755))
    guide = read(a.guide)
    end = guide['lanes']['speed'][3]['end']
    ref = distance('guide-map.kex', truncate(read(a.guide), end))

    def map_ticks(ticks):
        return np.interp(np.interp(ticks, np.arange(len(old)), old), ref, np.arange(len(ref)))

    root = a.archive / 'sparse'
    keys = mapped_controls(read(a.archive / 'rides/02-Drift-Recovered.ride.json'),
                           read(root / 'history/seed.json'), map_ticks, end)
    fit_end = end if a.through else EXIT
    variables = active_variables(keys, fit_end)
    with np.load(root / 'survey/pairs.npz') as survey:
        fit = survey['fit']
        assert np.count_nonzero(fit) == 349 and np.count_nonzero(~fit) == 86
        times = map_ticks(survey['ticks'][fit])
        within = times <= fit_end
        pairs = [[float(t), *p.tolist()] for t, p in zip(times[within], survey['pairs'][fit][within])]
    assert len(pairs) == (349 if a.through else 114)
    data = dict(keys=keys, variables=variables, fit_pairs=pairs)
    if a.through:
        assert guide['lanes']['speed'][2]['start'] == EXIT
        data.update(fit_end=end, launch_tick=EXIT)
    else:
        assert len(variables) == 76
        truncate(guide, EXIT)
    save('guide.kex', guide)
    save('fit-input.json', data)


if __name__ == '__main__':
    main()
