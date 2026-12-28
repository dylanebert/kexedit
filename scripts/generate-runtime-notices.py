"""Collect notices for the packaged runtime from the inputs used to build it."""
import html
import json
from pathlib import Path
import re
import subprocess
import sys


def command(*args):
    return subprocess.check_output(args, text=True).strip()


def include(label, path):
    text = path.read_bytes()
    if not text.strip():
        raise SystemExit(f'Empty runtime notice: {path}')
    sys.stdout.buffer.write(f'\n--- {label} ---\n'.encode() + text + b'\n')


sys.stdout.buffer.write(b'''KexEdit Linux x64 runtime: third-party notices (rehearsal only)

Not cleared for publication. Bun's upstream license inventory and the
available license texts below are not a complete redistribution bundle.
Before distributing, verify notices and corresponding source for the exact
embedded Bun baseline build and its linked or embedded components. In
particular, document and verify how recipients can exercise the LGPL rights
for JavaScriptCore/WebKit and any other statically linked LGPL components,
including TinyCC, and relink the packaged application with a modified library.
''')

for name in ('IndividualKex', 'Open-Coasters'):
    include(f'{name} (Blitz assets)', Path(f'src/track/assets/{name}-LICENSE.md'))

if command('bun', '--revision') != '1.5.0+9749a871a':
    raise SystemExit('Bun changed: review the runtime notices and redistribution audit')
upstream = Path('scripts/runtime-notices')
for row in (upstream / 'sources.tsv').read_text().splitlines():
    name, url = row.split('\t')
    include(f'{name} | {url}', upstream / name)

bundle = json.loads(Path(sys.argv[1]).read_bytes())
packages = set()
for output in bundle['outputs'].values():
    for module, info in output['inputs'].items():
        if 'node_modules/' in module and info['bytesInOutput'] > 0:
            path = module.rsplit('node_modules/', 1)[1].split('/')
            packages.add('/'.join(path[:2] if path[0].startswith('@') else path[:1]))
npm = {'tinyest': '0.3.4', 'tsover-runtime': '0.0.7', 'typed-binary': '4.3.3', 'typegpu': '0.12.8'}
if packages != npm.keys():
    raise SystemExit(f'Blitz bundled dependencies changed: {sorted(packages)}')
for name, version in npm.items():
    path = Path('node_modules') / name
    if json.loads((path / 'package.json').read_bytes())['version'] != version:
        raise SystemExit(f'Blitz dependency {name} changed: review its runtime notices')
    include(f'{name} {version}', path / 'LICENSE')

metadata = json.loads(command(
    'cargo', 'metadata', '--offline', '--locked', '--format-version', '1',
    '--manifest-path', 'src/authoring/rust/Cargo.toml', '--features', 'motion',
    '--filter-platform', sys.argv[2],
))
crates = {p['name']: p for p in metadata['packages'] if p['source']}
licenses = {
    'itoa': 'LICENSE-MIT', 'libm': 'LICENSE.txt', 'memchr': 'LICENSE-MIT',
    'ryu-js': 'LICENSE-BOOST', 'serde_core': 'LICENSE-MIT',
    'serde_json': 'LICENSE-MIT', 'zmij': 'LICENSE-MIT',
}
if crates.keys() != licenses.keys():
    raise SystemExit(f'Solver dependencies changed: {sorted(crates)}')
for name, file in licenses.items():
    crate = crates[name]
    include(f"{name} {crate['version']}", Path(crate['manifest_path']).with_name(file))

docs = Path(sys.argv[3])
for name in ('MIT.txt', 'Apache-2.0.txt'):
    include(f'Rust standard library | {name}', docs / 'licenses' / name)
source = (docs / 'COPYRIGHT-library.html').read_text(encoding='utf-8')
body = source.split('<body>', 1)[1].split('</body>', 1)[0]
plain = html.unescape(re.sub(r'<[^>]+>', '', body))
sys.stdout.buffer.write(b'\n--- Rust standard library | COPYRIGHT-library.html (text) ---\n')
sys.stdout.buffer.write(plain.encode('utf-8'))
