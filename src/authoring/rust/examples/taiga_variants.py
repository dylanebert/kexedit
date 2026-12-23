"""Publish both Taiga variants from one guide fit; score saved rides separately."""

import argparse
from importlib.util import module_from_spec, spec_from_file_location
import json
from pathlib import Path
import subprocess
import sys

import numpy as np

import guide_prefix

LANES = guide_prefix.LANES
SEAM, LAUNCH, BRAKE = 182, 2071, 5938
SECTIONS = [(0, 1034), (0, 374), (374, 466), (466, 570),
            (570, 800), (800, 1034), (905, 998)]


def read(path):
    return json.loads(path.read_text())


def variant(fitted, guide, end):
    """Use the fitted force spans before brake; keep this guide's other motion."""
    lanes = dict(guide['lanes'])
    for lane in LANES:
        prefix = [r for r in fitted['lanes'][lane] if r['start'] < end]
        suffix = [r for r in lanes[lane] if r['end'] > end]
        assert prefix[-1]['end'] == suffix[0]['start'] == end, lane
        assert prefix[0]['quantity'] == lanes[lane][0]['quantity'], lane
        lanes[lane] = prefix + suffix
    return dict(guide, lanes=lanes)


def trace(binary, path):
    # The native example reopens the file, requires completion and marches its saved entry.
    return np.frombuffer(subprocess.check_output([binary, 'trace', path]), '<f8').reshape(-1, 8)


def replay(label, ride, guide):
    assert len(ride) == len(guide), label
    launch_error = ride[LAUNCH, 7] - guide[LAUNCH, 7]
    downstream = abs(ride[BRAKE:] - guide[BRAKE:])
    closure = 1000 * np.linalg.norm(ride[-1, :3] - ride[0, :3])
    print(label, 'launch speed/error', ride[LAUNCH, 7], launch_error,
          'brake component errors', downstream[0].tolist(),
          'downstream component maxima', downstream.max(0).tolist(),
          'closure mm', closure, 'entry/exit speeds', ride[[0, -1], 7].tolist(),
          'ticks', len(ride) - 1, flush=True)
    assert abs(launch_error) < 1e-6, (label, LAUNCH, launch_error)
    check_components(label, ride, guide, BRAKE, len(ride))
    assert closure < 1, (label, closure)


def check_components(label, actual, target, start, stop):
    error = abs(actual[start:stop] - target[start:stop])
    bad = np.argwhere(~(error <= 1e-5))
    if len(bad):
        i, j = bad[0]
        raise AssertionError(f'{label}: tick {start+i}, component {j}, error {error[i, j]}')


def reproduce(archive, guides, binary, out):
    subprocess.run([sys.executable, Path(guide_prefix.__file__), archive,
                    guides / 'A-free.kex', binary, out, '--through'], check=True)
    pulse = out / 'pulse'
    pulse.mkdir()
    subprocess.run([binary, 'fit', out / 'guide.kex', out / 'fit-input.json', pulse], check=True)
    fitted_path = pulse / 'fitted.kex'
    fitted = read(fitted_path)
    for tag in 'AB':
        guide = guides / f'{tag}-free.kex'
        path = pulse / f'{tag}.kex'
        path.write_text(json.dumps(variant(fitted, read(guide), BRAKE)))
        replay(f'{tag} before calibration', trace(binary, path), trace(binary, guide))
    fitted_path.unlink()
    # Measure authored rates on the actual force regions, before changing quantity at the seam.
    control_report(read(pulse / 'controls.json'), pulse)
    subprocess.run([sys.executable, archive / 'pov/launch.py', pulse, out / 'steady'], check=True)
    for tag in 'AB':
        path = pulse / f'{tag}.kex'
        before = trace(binary, path)
        guide = trace(binary, guides / f'{tag}-free.kex')
        doc = read(path)
        tail = doc['lanes']['speed'][-1]
        retime = tail['start'] + np.flatnonzero(np.array(tail['values']) == tail['values'][0])[-1] + 1
        after = trace(binary, out / 'steady' / f'{tag}.kex')
        seam_error = abs(after[SEAM] - before[SEAM]).max()
        launch_error = after[LAUNCH, 7] - guide[LAUNCH, 7]
        downstream = abs(after[BRAKE:retime+1] - guide[BRAKE:retime+1])
        closure = 1000 * np.linalg.norm(after[-1, :3] - after[0, :3])
        print(tag, 'calibrated seam max component error', seam_error,
              'launch speed/error vs guide', after[LAUNCH, 7], launch_error,
              'brake max component error vs guide', downstream[0].max(),
              'downstream max component error vs guide until retime', downstream.max(),
              'closure mm', closure, 'entry/exit speeds', after[[0, -1], 7].tolist(),
              'ticks', len(after) - 1)
        check_components(f'{tag} calibration', after, before, SEAM, retime+1)
        assert abs(launch_error) < 1e-6, (tag, LAUNCH, launch_error)
        check_components(f'{tag} calibrated vs guide', after, guide, BRAKE, retime+1)
        assert abs(after[-1, 7] - after[0, 7]) < 1e-6 and closure < 1, tag


def control_report(keys, pulse=None):
    samples, spans, holds = [], [], []
    clock = np.arange(BRAKE) + .5
    for j, keys_lane in enumerate(keys):
        k = np.asarray(keys_lane)
        i = np.searchsorted(k[:, 0], clock, side='right') - 1
        l, v, s = k[i].T
        r, w, _ = k[i+1].T
        q = (clock - l) / (r - l)
        p = 2 * np.maximum(s, 1/s)
        t = np.where(s >= 1, q, 1-q)
        f = t**p * (1 + p*(1-t))
        u = v + (w-v) * np.where(s >= 1, f, 1-f)
        if pulse is not None:
            for tag in 'AB':
                regions = read(pulse / f'{tag}.kex')['lanes'][LANES[j]]
                regions = [r for r in regions if r['start'] < BRAKE]
                np.testing.assert_array_equal([(r['start'], r['end']) for r in regions],
                                              np.column_stack((k[:-1, 0], k[1:, 0])))
                np.testing.assert_allclose(np.concatenate([r['values'] for r in regions]), u,
                                           atol=1e-14, rtol=0)
        samples.append(u)
        spans.append(len(k) - 1)
        holds.append(int(np.count_nonzero(np.diff(k[:, 1]) == 0)))
    samples = np.array(samples)
    rates = 100 * abs(np.diff(samples))
    roll = np.array(keys[2])
    reversal = roll[(roll[:, 0] >= 3110) & (roll[:, 0] <= 3343)]
    crossing = np.flatnonzero(np.diff(np.signbit(samples[2, 3110:3343]))) + 3110
    lat = np.array(keys[1])
    target = lat[abs(lat[:, 0] - 5516) <= 1]
    peak, tick = rates.max(1), rates.argmax(1)
    print('authored spans', spans, 'holds', holds, 'peak rates', peak, 'steps', tick,
          'Roll reversal', reversal.tolist(), 'zero crossings', crossing,
          'final Lateral', target.tolist(), flush=True)
    assert spans == [46, 35, 44] and holds == [8, 10, 5]
    assert reversal[:, 0].tolist() == [3110, 3343] and len(crossing) == 1
    assert reversal[0, 1] > 0 > reversal[1, 1]
    assert len(target) == 1 and target[0, 1] > 0
    return peak, tick


def compare(archive, binary, out):
    from scipy.spatial.transform import Rotation

    # Use the frozen scorer itself without executing its extraction driver.
    spec = spec_from_file_location('taiga_survey', archive / 'sparse/survey/extract.py')
    survey = module_from_spec(spec)
    spec.loader.exec_module(survey)
    with np.load(archive / 'sparse/survey/pairs.npz') as data:
        pairs, fit, stations = data['pairs'], data['fit'], data['station']
    assert (fit.sum(), (~fit).sum()) == (349, 86)
    ref = read(archive / 'accepted/controls.json')
    peak, tick = control_report([ref[lane] for lane in LANES])
    actual_peak, actual_tick = control_report(read(out / 'pulse/controls.json'), out / 'pulse')
    assert (actual_peak <= 1.02 * peak).all() and (abs(actual_tick - tick) <= 1).all()

    def rail(states):
        states = states[:BRAKE+1]
        frame = Rotation.from_quat(states[:, 3:7]).as_matrix()
        ticks, residual = survey.project(np.column_stack((states[:, :3], frame[:, :, 0],
                                                         frame[:, :, 1])), pairs)
        assert (np.diff(ticks) > 0).all(), 'survey projection reverses'
        return 1000 * np.linalg.norm(residual, axis=2)

    failures = []
    for tag in 'AB':
        accepted = trace(binary, archive / 'accepted' / f'{tag}.kex')
        actual = trace(binary, out / 'steady' / f'{tag}.kex')
        expected_rail, actual_rail = rail(accepted), rail(actual)
        for lo, hi in SECTIONS:
            for label, split in [('fit', fit), ('reserved', ~fit)]:
                sel = (lo < stations) & (stations <= hi) & split
                expected = np.percentile(expected_rail[sel], [95, 100])
                measured = np.percentile(actual_rail[sel], [95, 100])
                passed = (measured <= expected + [5, 10]).all()
                print(tag, (lo, hi), label, int(sel.sum()), 'P95/worst mm', measured,
                      'accepted', expected, 'PASS' if passed else 'MISS')
                if not passed:
                    failures.append((tag, lo, hi, label))
        replay(f'{tag} calibrated vs accepted', actual, accepted)
    assert not failures, failures


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest='command', required=True)
    for name, args in [('reproduce', ('archive', 'guides', 'binary', 'out')),
                       ('compare', ('archive', 'binary', 'out'))]:
        command = sub.add_parser(name)
        for arg in args:
            command.add_argument(arg, type=lambda s: Path(s).resolve())
    args = vars(parser.parse_args())
    command = args.pop('command')
    (reproduce if command == 'reproduce' else compare)(**args)


if __name__ == '__main__':
    main()
