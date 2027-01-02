"""Exercise the extracted runtime without PATH tools or Node preload hooks."""
import json
import os
from pathlib import Path
import subprocess
import sys


def invoke(executable, payload, *args):
    missing = Path.cwd() / 'nonexistent'
    env = {'PATH': str(missing), 'NODE_OPTIONS': f'--require="{missing / "kexedit-preload.cjs"}"'}
    suffix = ''
    if os.name == 'nt':
        env['SystemRoot'] = os.environ['SystemRoot']
        suffix = '.exe'
    result = subprocess.run(
        [str(Path.cwd() / (executable + suffix)), *args], input=payload, capture_output=True,
        env=env, timeout=30,
    )
    assert result.returncode == 0 and not result.stderr, (executable, args, result.stderr)
    return json.loads(result.stdout)


ride = Path(sys.argv[1]).read_bytes()
preview = invoke('kexedit-solve', ride, '--preview')
full = invoke('kexedit-solve', ride)
ticks = full.pop('ticks')
cars = full.pop('cars')
assert full == preview, 'preview and full disagree on the solved prefix'
assert (preview['end'], preview['tick'], preview['reason']) == ('complete', 160, None), preview
assert len(preview['path']['meters']) == len(preview['path']['poses']) > 0, 'missing pose stream'
assert len(ticks) == len(cars) == 161 and all(len(row) == 4 for row in cars), 'missing tick or car rows'

track = invoke('kexedit-blitz', json.dumps({'ticks': ticks, 'end': preview['end']}).encode())
assert set(track) == {'frames', 'walls', 'meshes', 'parts'}, track.keys()
assert len(track['frames']) >= len(ticks) and track['frames'][-1]['distance'] > 0, 'missing track run'
assert {wall['owner'] for wall in track['walls']} == {'rail', 'spine'}, 'missing wall profile'
assert track['parts'] and all(0 <= part['mesh'] < len(track['meshes']) for part in track['parts']), 'missing rigid meshes'
print('Extracted runtime: preview, full and track passed with no PATH tools and an invalid Node preload')
