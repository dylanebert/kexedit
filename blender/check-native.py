"""Focused ownership checks, or end-to-end checks given a release library."""

import argparse
import ctypes
import gzip
import json
import math
import struct
from pathlib import Path
from unittest import TestCase
from unittest.mock import Mock

import native

ROOT = Path(__file__).resolve().parent.parent
CANONICAL = ROOT / 'oracle/rust-core/canonical'
SAVED = ROOT / 'src/authoring'
CHORD, RIGHT, UP = 0xebdbb2, 0xcc241d, 0x6b9d65


def focused():
    chords = struct.pack('=18f', 0, 0, 0, 1, 0, 0, 1, 0, 0, 2, 0, 0, 2, 0, 0, 2.5, 0, 0)
    path = {'spacing': 1, 'length': 2.5}
    first, stop, edges = native.chord_selection(chords, path, (0.25, 2.25))
    assert (first, stop, edges.tolist()) == (2, 4, [0.25, 0, 0, 1, 0, 0, 2, 0, 0, 2.25, 0, 0])
    first, stop, edges = native.chord_selection(chords, path, (1, 2.5))
    assert (first, stop, edges.tolist()) == (2, 6, [])
    first, stop, edges = native.chord_selection(chords, path, (2.125, 2.375))
    assert first >= stop and edges.tolist() == [2.125, 0, 0, 2.375, 0, 0]

    for streams, expected in [
        ([b'{"error":"invalid ride"}'], native.RideError),
        ([b'{'], json.JSONDecodeError),
        ([b'{"path":null}', RuntimeError('copy failed')], RuntimeError),
        ([b'{"path":null}', b''], None),
    ]:
        reader = native.RideReader.__new__(native.RideReader)
        reader._solve = Mock(return_value=123)
        reader._copy = Mock(side_effect=streams)
        reader._free = Mock()
        try:
            result = reader.read(b'ride')
            assert result == {'path': None, 'lines': {}}
        except Exception as error:
            assert type(error) is expected, (expected, error)
        else:
            assert expected is None, expected
        reader._solve.assert_called_once_with(b'ride', 4)
        reader._free.assert_called_once_with(123)
    def missing_stream(_result, _stream, length):
        ctypes.cast(length, ctypes.POINTER(ctypes.c_size_t))[0] = 1
        return None

    reader = native.RideReader.__new__(native.RideReader)
    reader._solve = Mock(return_value=None)
    reader._bytes = Mock(side_effect=missing_stream)
    reader._free = Mock()
    with TestCase().assertRaisesRegex(native.RideError, 'missing result'):
        reader.read(b'ride')
    reader._bytes.assert_not_called()
    reader._free.assert_not_called()
    reader._solve.return_value = 123
    with TestCase().assertRaisesRegex(native.RideError, 'missing stream 0 data'):
        reader.read(b'ride')
    reader._free.assert_called_once_with(123)
    print('focused: release once on success and failures; reject inconsistent native pointers')


def straight(rotation):
    length = 10
    lanes = {axis: [{'start': 0, 'end': length, 'quantity': axis + 'RadPerSecond',
                     'values': [0] * length}] for axis in ('pitch', 'yaw', 'roll')}
    lanes['speed'] = [{'start': 0, 'end': length, 'quantity': 'speedMps',
                       'values': [6.25] * length, 'accelerationLimit': 1}]
    return json.dumps({'kex': 1, 'version': 6, 'length': length, 'lanes': lanes,
                       'initial': {'position': [1, 2, 3], 'rotation': rotation, 'speed': 6.25},
                       'constants': {'g': 8, 'heartToCom': 0, 'mass': 500, 'friction': 0,
                                     'drag': 0}}).encode()


def compare_lines(label, actual, expected, tolerance):
    assert actual.keys() == expected.keys(), (label, actual.keys(), expected.keys())
    for rgb, points in expected.items():
        assert len(actual[rgb]) == len(points), (label, hex(rgb), len(actual[rgb]), len(points))
        for i, (got, want) in enumerate(zip(actual[rgb], points)):
            assert all(math.isclose(a, b, rel_tol=0, abs_tol=tolerance)
                       for a, b in zip(got, want)), (label, hex(rgb), i, got, want)


def analytic(reader):
    for label, rotation, forward, right, up in [
        ('straight', [0, 0, 0, 1], (0, 1, 0), (1, 0, 0), (0, 0, 1)),
        # Cyclic world frame: X -> Y, Y -> Z, Z -> X, before Blender conversion.
        ('rotated', [.5, .5, .5, .5], (-1, 0, 0), (0, 0, 1), (0, -1, 0)),
    ]:
        result = reader.read(straight(rotation))
        assert (result['endReason'], result['endTick']) == ('complete', 10), result
        assert result['path'] == {'spacing': .5, 'length': .625}, result['path']

        def add(p, v, s):
            return tuple(a + b*s for a, b in zip(p, v))

        p0, p1, p2 = [add((1, -3, 2), forward, s) for s in (0, .5, .625)]
        expected = {CHORD: [p0, p1, p1, p2]}
        for rgb, axis in ((RIGHT, right), (UP, up)):
            expected[rgb] = [v for p in (p0, p1, p2) for v in (p, add(p, axis, .5))]
        compare_lines(label, result['lines'], expected, 1e-7)
    print('analytic: straight and cyclically rotated frames, both endpoints and all colors')


def compare_export(reader, path, reference):
    with path.open('rb') as document:
        result = reader.read(document.read())
    for key in ('endReason', 'endTick'):
        assert result[key] == reference[key], (path.name, key, result[key], reference[key])
    lines = {int(rgb): [(x, -z, y) for x, y, z in points]
             for rgb, points in reference['lines'].items()}
    # Allow a few f32 ULPs at the largest world coordinate in these fixtures.
    compare_lines(path.name, result['lines'], lines, 2e-5)
    return result


def wide(reader):
    analytic(reader)
    paths = sorted(CANONICAL.glob('*.kex')) + sorted(SAVED.glob('*.ride.json'))
    assert {json.loads(path.read_bytes())['version'] for path in paths} == set(range(1, 7))
    # Original TypeScript exports, in world axes; identical exports share one payload.
    with gzip.open(Path(__file__).with_name('native-expectations.json.gz'), 'rt') as file:
        fixture = json.load(file)
    stalled_path = SAVED / 'stalled.kex'
    rides = {path.relative_to(ROOT).as_posix() for path in [*paths, stalled_path]}
    assert rides == fixture['rides'].keys(), (rides, fixture['rides'].keys())

    def check(path):
        key = fixture['rides'][path.relative_to(ROOT).as_posix()]
        return compare_export(reader, path, fixture['exports'][key])

    for path in paths:
        check(path)
    stalled = check(stalled_path)
    assert stalled['endReason'] == 'stalled' and stalled['endTick'] == 12, stalled
    assert stalled['refusal']['tick'] == 12 and len(stalled['lines'][CHORD]) == 2, stalled
    stopped = json.loads((SAVED / 'stalled.kex').read_bytes())
    stopped['initial']['speed'] = 0
    empty = reader.read(json.dumps(stopped).encode())
    assert (empty['endReason'], empty['endTick']) == ('stalled', 0), empty
    assert empty['path'] is None and empty['lines'] == {}, empty
    print(f'export parity: {len(paths) + 1} files across versions 1–6; stalled and empty prefixes')

    oversized = json.loads((CANONICAL / 'first-drop.kex').read_bytes())
    oversized['length'] = 2_472_960
    valid = straight([0, 0, 0, 1])
    kept = reader.read(valid)
    for _ in range(32):
        for document, expected in [
            (b'\xff', 'expected UTF-8'), (b'{}', 'version'),
            (valid + b'\x00', 'JSON'),
            (json.dumps(oversized).encode(), 'ride intents: cannot materialize 2472960 ticks'),
        ]:
            try:
                reader.read(document)
            except native.RideError as error:
                assert expected in str(error), (expected, error)
            else:
                raise AssertionError(f'missing diagnostic: {expected}')
        assert reader.read(valid) == kept
    print('recovery: 32 cycles of encoding, document and solve failures followed by valid geometry')


if __name__ == '__main__':
    if not __debug__:
        raise SystemExit('run the native checks without Python optimization')
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('library', nargs='?', help='omit for the focused reader checks')
    parser.add_argument('--wrong-axis', action='store_true', help='negative control for the analytic check')
    args = parser.parse_args()
    if not args.library:
        focused()
    elif args.wrong_axis:
        native._blender = lambda x, y, z: (x, z, y)
        analytic(native.RideReader(args.library))
    else:
        wide(native.RideReader(args.library))
