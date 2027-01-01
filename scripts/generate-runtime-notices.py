"""Collect third-party notices for the runtime archive or the Blender Path ZIP."""
import json
from pathlib import Path
import shutil
import subprocess
import sys


def include(label, path):
    text = path.read_bytes()
    if not text.strip():
        raise SystemExit(f'Empty third-party notice: {path}')
    sys.stdout.buffer.write(f'\n--- {label} ---\n'.encode() + text + b'\n')


def write_blitz_notices(metafile, node_license, platform, node_version):
    sys.stdout.buffer.write(f'''kexedit-blitz is modified from the official Node.js v{node_version} {platform}
executable by embedding the KexEdit Blitz bundle with Node's --build-sea.
Upstream binary and source: https://nodejs.org/dist/v{node_version}/
'''.encode())
    for name in ('IndividualKex', 'Open-Coasters'):
        include(f'{name} (Blitz assets)', Path(f'src/track/assets/{name}-LICENSE.md'))
    include(f'Node.js v{node_version} {platform} | LICENSE', node_license)
    include(f'Node.js v{node_version} | supplemental notices',
            Path(f'scripts/runtime-notices/node-v{node_version}-supplement.txt'))

    bundle = json.loads(metafile.read_bytes())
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


def write_native_notices(target):
    root = Path(shutil.which('blood')).resolve().parent
    if target.endswith('-windows-msvc'):
        root = root.parent  # Windows release puts bin/blood.exe below the notices.
    version = subprocess.check_output(['blood', '--version'], text=True).strip()
    sys.stdout.buffer.write(f'\nNative build toolchain: {version}; target {target}\n'.encode())
    for name in ('LICENSE', 'THIRD-PARTY-NOTICES.md', 'UNICODE-LICENSE.txt'):
        include(f'Blood runtime, standard library and math | {name}', root / name)
    if target.endswith('-musl'):
        include('musl 1.2.5 | COPYRIGHT', Path('scripts/runtime-notices/musl-1.2.5-COPYRIGHT'))


if len(sys.argv) == 7 and sys.argv[1] == 'runtime':
    _, _, target, metafile, license_file, platform, node_version = sys.argv
    sys.stdout.buffer.write(f'KexEdit {platform} runtime: third-party notices\n\n'.encode())
    write_blitz_notices(Path(metafile), Path(license_file), platform, node_version)
elif len(sys.argv) == 3 and sys.argv[1] == 'path':
    _, _, target = sys.argv
    sys.stdout.buffer.write(b'''KexEdit Path: third-party notices

Native inputs: kexedit CLI and libkexedit_authoring.so.
Host shared libraries are not included in this ZIP.
''')
else:
    raise SystemExit('Usage: generate-runtime-notices.py {path TARGET | runtime TARGET BLITZ_METAFILE NODE_LICENSE PLATFORM NODE_VERSION}')
write_native_notices(target)
