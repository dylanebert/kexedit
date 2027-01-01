"""Collect third-party notices for the runtime archive or the Blender Path ZIP."""
import html
import json
import os
import shutil
from pathlib import Path
import re
import subprocess
import sys


def command(*args):
    return subprocess.check_output(args, text=True).strip()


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


def write_native_notices(target, rustc, features):
    if os.environ.get('KEXEDIT_CORE') == 'blood':
        root = Path(shutil.which('blood')).resolve().parent
        if target.endswith('-windows-msvc'):
            root = root.parent  # Windows release puts bin/blood.exe below the notices.
        version = command('blood', '--version')
        sys.stdout.buffer.write(f'\nNative build toolchain: {version}; target {target}\n'.encode())
        for name in ('LICENSE', 'THIRD-PARTY-NOTICES.md', 'UNICODE-LICENSE.txt'):
            include(f'Blood runtime, standard library and math | {name}', root / name)
    else:
        write_rust_notices(target, rustc, features)
    if target.endswith('-musl'):
        include('musl 1.2.5 | COPYRIGHT', Path('scripts/runtime-notices/musl-1.2.5-COPYRIGHT'))


def write_rust_notices(target, rustc, features):
    version = command(rustc, '--version')
    sysroot = Path(command(rustc, '--print', 'sysroot'))
    docs = sysroot / 'share/doc/rust'
    src = sysroot / 'lib/rustlib/src/rust'
    if not (docs / 'COPYRIGHT-library.html').is_file():
        raise SystemExit('Missing Rust library notices. Install rust-docs for the build toolchain.')
    if not (src / 'library/compiler-builtins/LICENSE.txt').is_file():
        raise SystemExit('Missing Rust compiler-builtins notices. Install rust-src for the build toolchain.')

    crates = {}
    for feature in features:
        metadata = json.loads(command(
            'cargo', 'metadata', '--offline', '--locked', '--format-version', '1',
            '--manifest-path', 'src/authoring/rust/Cargo.toml', '--features', feature,
            '--filter-platform', target,
        ))
        crates.update({p['id']: p for p in metadata['packages'] if p['source']})
    licenses = {
        'itoa': 'LICENSE-MIT', 'libm': 'LICENSE.txt', 'memchr': 'LICENSE-MIT',
        'ryu-js': 'LICENSE-BOOST', 'serde_core': 'LICENSE-MIT',
        'serde_json': 'LICENSE-MIT', 'zmij': 'LICENSE-MIT',
    }
    if 'cli' in features:
        licenses['libc'] = 'LICENSE-MIT'
    names = {p['name'] for p in crates.values()}
    if names != licenses.keys():
        raise SystemExit(f'Native dependencies changed ({", ".join(features)}): {sorted(names)}')
    sys.stdout.buffer.write(f'\nNative build toolchain: {version}; target {target}\n'.encode())
    for crate in sorted(crates.values(), key=lambda p: (p['name'], p['version'], p['id'])):
        name = crate['name']
        include(f"{name} {crate['version']}", Path(crate['manifest_path']).with_name(licenses[name]))

    for name in ('MIT.txt', 'Apache-2.0.txt'):
        include(f'Rust standard library | {name}', docs / 'licenses' / name)
    source = (docs / 'COPYRIGHT-library.html').read_text(encoding='utf-8')
    body = source.split('<body>', 1)[1].split('</body>', 1)[0]
    plain = html.unescape(re.sub(r'<[^>]+>', '', body))
    sys.stdout.buffer.write(b'\n--- Rust standard library | COPYRIGHT-library.html (text) ---\n')
    sys.stdout.buffer.write(plain.encode('utf-8'))
    builtins = src / 'library/compiler-builtins'
    include('Rust compiler-builtins | LICENSE.txt', builtins / 'LICENSE.txt')
    include('Rust compiler-builtins bundled libm | LICENSE.txt', builtins / 'libm/LICENSE.txt')
    if target.endswith('-musl'):
        include('Rust toolchain LLVM libunwind | LICENSE.TXT', src / 'src/llvm-project/libunwind/LICENSE.TXT')


if len(sys.argv) == 8 and sys.argv[1] == 'runtime':
    _, _, target, rustc, metafile, license_file, platform, node_version = sys.argv
    sys.stdout.buffer.write(f'KexEdit {platform} runtime: third-party notices\n\n'.encode())
    write_blitz_notices(Path(metafile), Path(license_file), platform, node_version)
    write_native_notices(target, rustc, ('motion',))
elif len(sys.argv) == 4 and sys.argv[1] == 'path':
    _, _, target, rustc = sys.argv
    sys.stdout.buffer.write(b'''KexEdit Path: third-party notices

Native inputs: kexedit CLI and libkexedit_authoring.so.
Host shared libraries are not included in this ZIP.
''')
    write_native_notices(target, rustc, ('cli', 'ffi'))
else:
    raise SystemExit('Usage: generate-runtime-notices.py {path TARGET RUSTC | runtime TARGET RUSTC BLITZ_METAFILE NODE_LICENSE PLATFORM NODE_VERSION}')
