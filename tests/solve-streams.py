"""Run with the path to a native kexedit-solve, independently of packaging."""
import json
from pathlib import Path
import subprocess
import sys

root = Path(__file__).resolve().parents[1]
solver = sys.argv[1]


def invoke(data, *args, status=0, warning=b''):
    result = subprocess.run([solver, *args], input=data, capture_output=True)
    assert result.returncode == status, (args, result.returncode, result.stderr)
    assert result.stderr == warning, (args, result.stderr)
    return result.stdout


# Level driven cruise along -Z, 25 m/s at 100 Hz: every station is dyadic.
ride = json.loads((root / 'oracle/rust-core/canonical/straight.kex').read_bytes())
span = ride['spans'][0]
ride['initial']['speed'] = span['target'][0]['value'] = 25
origin = ride['initial']['position'] = [2000000.01, -2000000.02, 1e16]
span['end'] = 8
data = json.dumps(ride).encode() + b'\n'
assert invoke(data, '--import') == data
q = [0, 0, 0, 1]
preview = dict(origin=origin, end='complete', tick=8, reason=None, path=dict(
    spacing=0.5, poses=[[0, 0, -i/2, 0, *q] for i in range(5)]))
assert json.loads(invoke(data, '--preview')) == preview
full = json.loads(invoke(data))
assert full.pop('ticks') == [[[0, 0, -i/4], q, i/4, 25] for i in range(9)]
# Axles extrapolate on the same straight. The midpoint plus local -Y offset
# gives each center even beyond the endpoints. These millimeter values need
# at most four significant digits in the shortest Float32 wire spelling.
cars = full.pop('cars')
assert full == preview and len(cars) == 9
for i, row in enumerate(cars):
    assert len(row) == 4
    for j, (position, rotation) in enumerate(row):
        z = (2450*j - 3675 - 250*i)/1000
        assert position == [0, -0.5, z] and rotation == q, (i, j, position, rotation)

span['end'] = 7  # 1.75 m: no complete wheelbase
short = json.loads(invoke(json.dumps(ride).encode()))
assert short['cars'] == [] and len(short['ticks']) == 8 and short['path']
ride['initial']['speed'] = 4  # forces undefined below 5 m/s; no execution
assert json.loads(invoke(json.dumps(ride).encode())) == dict(
    end='unsatisfiable', tick=0, reason='Forces(SpeedMagnitude): need 5.0, have 4.0',
    origin=origin, path=None, ticks=[], cars=[])

# Level coast: 0.125 m/s less 0.01 m/s each tick from rolling friction.
stall = json.loads(invoke((root / 'src/authoring/stalled.kex').read_bytes()))
assert stall['end'] == 'stalled' and stall['tick'] == 12 and len(stall['ticks']) == 13
assert stall['reason'].startswith('Energy: need 0.0, have -') and stall['path']
assert invoke(b'\xff', '--import', status=1, warning=b'ride text: expected UTF-8\n') == b''
legacy = (root / 'src/authoring/shuttle.kex').read_bytes()
warning = b'Only part of the legacy ride was imported.\n'
converted = invoke(legacy, '--import', warning=warning)
assert json.loads(converted)['version'] == 6
# The full shuttle spans several writes and reverses travel direction.
shuttle = json.loads(invoke(legacy, warning=warning))
assert len(shuttle.pop('ticks')) == len(shuttle.pop('cars')) == shuttle['tick'] + 1
assert shuttle == json.loads(invoke(converted, '--preview'))
