"""Build and smoke a native headless runtime archive."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import struct
import subprocess
import sys
import tarfile
import tempfile
import zipfile


ROOT = Path(__file__).resolve().parent.parent
NODE_VERSION = '26.13.1'
UNIX_LICENSE = '8e603aa87c70d36e497004f0dec63111511cb61b7d65ace12e10ea791599286c'
# Hashes of the executable and adjacent distribution LICENSE, not a version probe.
PLATFORMS = {
    ('Linux', 'x86_64'): ('linux-x64', 'x86_64-unknown-linux-musl', 'Linux x64',
                          'd931c649850ffa7155b8ceffb400dc916ef325866e509cc52ae36e33e8fbb9a9', UNIX_LICENSE),
    ('Darwin', 'arm64'): ('macos-arm64', 'aarch64-apple-darwin', 'macOS arm64',
                         '266dec4dce3a6cdcf5cdc38722a00cf5ae6a12cc51068d2a227655bbb75751ec', UNIX_LICENSE),
    ('Windows', 'amd64'): ('windows-x64', 'x86_64-pc-windows-msvc', 'Windows x64',
                          'f5109dc868ec38703ad8f305e0aceece717cb60d4889873f434017af4e96cccb',
                          'cbc91dba25c546898544155e1c0fce897f00e3f1df0afc795b8da891d38f92d9'),
}


def digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def run(*args, **kwargs):
    subprocess.run(args, check=True, **kwargs)


def has_pe_certificate(path):
    with path.open('rb') as stream:
        stream.seek(0x3c)
        pe_offset, = struct.unpack('<I', stream.read(4))
        stream.seek(pe_offset + 24)
        if stream.read(2) != b'\x0b\x02':
            raise SystemExit(f'Expected a PE32+ executable: {path}')
        stream.seek(pe_offset + 24 + 112 + 4 * 8)
        return any(stream.read(8))  # PE32+ certificate table directory entry


def musl_sysroot(work, target):
    # Reuse the release target's musl, not its LLVM crtbegin/end or unwind library.
    rustc = os.environ.get('RUSTC', 'rustc')
    lib = Path(subprocess.check_output([rustc, '--print', 'target-libdir', '--target', target],
                                       text=True).strip()) / 'self-contained'
    sysroot = work / 'musl'
    dest = sysroot / 'usr/lib/x86_64-linux-musl'
    dest.mkdir(parents=True)
    for name in ('crt1.o', 'crti.o', 'crtn.o', 'libc.a'):
        shutil.copyfile(lib / name, dest / name)
    # musl implements libm in libc; its compatibility archive is empty.
    run('ar', 'rcs', dest / 'libm.a')
    return sysroot


def package(output, work, package_id, target, label, node, license_file, target_dir):
    windows = package_id == 'windows-x64'
    suffix = '.exe' if windows else ''
    solve, blitz = (f'kexedit-{name}{suffix}' for name in ('solve', 'blitz'))
    notices = 'THIRD_PARTY_NOTICES.txt'
    files = (solve, blitz, notices)
    staging = work / 'bin'
    staging.mkdir()
    cargo = ['cargo', 'build', '--locked', '--release', '--manifest-path', 'src/authoring/rust/Cargo.toml',
             '--features', 'motion', '--bin', 'kexedit-solve', '--target', target, '--target-dir', target_dir]
    if windows:
        # Do not depend on a Visual C++ Redistributable installed on the runner.
        cargo[1] = 'rustc'
        cargo += ['--', '-C', 'target-feature=+crt-static']
    blood = os.environ.get('KEXEDIT_CORE') == 'blood'
    if blood and windows:
        import windows_blood
        windows_blood.build('solver.main', staging / solve)
    elif blood:
        env = dict(os.environ, BLOOD_CPU='generic')
        if package_id == 'linux-x64':
            env['BLOOD_MUSL_SYSROOT'] = str(musl_sysroot(work, target))
        run('blood', 'build', 'solver.main', '--release', '--offline', '--target', target,
            '-o', staging / solve, cwd=ROOT / 'src', env=env)
    else:
        run(*cargo)
        shutil.copyfile(target_dir / target / 'release' / solve, staging / solve)
    (staging / solve).chmod(0o755)
    metafile = work / 'blitz.json'
    run('bun', 'build', '--target=node', '--format=cjs', f'--metafile={metafile}',
        '--outfile', work / 'blitz.cjs', 'src/track/kexedit-blitz.ts')
    config = {'main': 'blitz.cjs', 'mainFormat': 'commonjs', 'output': f'bin/{blitz}',
              'disableExperimentalSEAWarning': True, 'execArgvExtension': 'none'}
    if windows and has_pe_certificate(node):
        # Remove Authenticode before LIEF rewrites the PE resource layout.
        unsigned = work / 'node-unsigned.exe'
        shutil.copyfile(node, unsigned)
        run('signtool', 'remove', '/s', unsigned)
        if has_pe_certificate(unsigned):
            raise SystemExit('Node template still has an Authenticode certificate table')
        config['executable'] = unsigned.name
    (work / 'sea.json').write_text(json.dumps(config), encoding='utf-8')
    env = os.environ.copy()
    env.pop('NODE_OPTIONS', None)
    run(node, '--build-sea', 'sea.json', cwd=work, env=env)
    if package_id == 'macos-arm64':
        run('codesign', '--sign', '-', staging / blitz)
        run('codesign', '--verify', '--strict', staging / solve, staging / blitz)
    if windows and has_pe_certificate(staging / blitz):
        raise SystemExit('Modified Blitz has an unexpected Authenticode certificate table')
    with (staging / notices).open('wb') as stream:
        run(sys.executable, '-B', 'scripts/generate-runtime-notices.py', 'runtime', target,
            os.environ.get('RUSTC', 'rustc'), metafile, license_file, label, NODE_VERSION, stdout=stream)
    (staging / notices).chmod(0o644)

    extension = 'zip' if windows else 'tar.gz'
    archive = work / f'kexedit-runtime-{package_id}.{extension}'
    extracted = work / 'extracted'
    extracted.mkdir()
    if windows:
        with zipfile.ZipFile(archive, 'w', zipfile.ZIP_DEFLATED) as bundle:
            for name in files:
                bundle.write(staging / name, name)
        with zipfile.ZipFile(archive) as bundle:
            if bundle.namelist() != list(files):
                raise SystemExit(f'Unexpected archive members: {bundle.namelist()}')
            bundle.extractall(extracted)
    else:
        with tarfile.open(archive, 'w:gz') as bundle:
            for name in files:
                bundle.add(staging / name, name)
        with tarfile.open(archive) as bundle:
            if bundle.getnames() != list(files):
                raise SystemExit(f'Unexpected archive members: {bundle.getnames()}')
            if any(m.mode != mode for m, mode in zip(bundle.getmembers(), (0o755, 0o755, 0o644))):
                raise SystemExit('Unexpected archive member permissions')
            # Only the exact three regular files written above may be extracted.
            if not all(member.isfile() for member in bundle.getmembers()):
                raise SystemExit('Expected regular archive members')
            bundle.extractall(extracted)
    if (extracted / notices).read_bytes() != (staging / notices).read_bytes():
        raise SystemExit('Extracted notices differ from the generated notices')
    if blood and windows:
        windows_blood.check_imports(extracted / solve)
        windows_blood.check_notices(extracted / notices)
    if package_id == 'linux-x64':
        elf = subprocess.check_output(['readelf', '-lW', '-d', extracted / solve])
        if b'INTERP' in elf or b'NEEDED' in elf:
            raise SystemExit('Extracted Linux solver must be statically linked')
    run(sys.executable, '-I', '-B', ROOT / 'scripts/smoke-runtime.py', ROOT / 'src/track/paint-arc.kex',
        cwd=extracted)
    sums = work / 'SHA256SUMS'
    checksum = digest(archive)
    sums.write_bytes(f'{checksum}  {archive.name}\n'.encode())
    output.mkdir()
    shutil.move(archive, output / archive.name)
    shutil.move(sums, output / sums.name)
    if digest(output / archive.name) != checksum:
        raise SystemExit(f'Archive checksum mismatch: {output / archive.name}')
    print(output / archive.name)


def main():
    parser = argparse.ArgumentParser(description=__doc__, epilog=(
        f'Requires the official Node.js v{NODE_VERSION} distribution for your host on PATH, '
        'its LICENSE in the distribution directory, Python 3.11+, Bun dependencies from the lockfile, '
        'and rust-docs and rust-src for the build toolchain. Linux also needs x86_64-unknown-linux-musl.'))
    parser.add_argument('output', type=Path, metavar='NEW_OUTPUT_DIR')
    args = parser.parse_args()
    host = platform.system(), platform.machine().lower()
    if host not in PLATFORMS:
        parser.error(f'Unsupported runtime build host: {host[0]} {host[1]}')
    package_id, target, label, node_hash, license_hash = PLATFORMS[host]
    output = args.output.resolve()
    if output.exists():
        parser.error(f'Output directory already exists: {output}')
    if not output.parent.is_dir():
        parser.error(f'Output parent does not exist: {output.parent}')
    node_path = shutil.which('node')
    if not node_path:
        parser.error('Node.js was not found on PATH')
    node = Path(node_path).resolve()
    license_file = (node.parent if host[0] == 'Windows' else node.parent.parent) / 'LICENSE'
    for path, expected in ((node, node_hash), (license_file, license_hash)):
        if not path.is_file() or digest(path) != expected:
            parser.error(f'{path} did not match the official Node.js v{NODE_VERSION} {label} distribution')
    target_dir = Path(os.environ.get('CARGO_TARGET_DIR', ROOT / 'src/authoring/rust/target')).resolve()
    os.chdir(ROOT)
    with tempfile.TemporaryDirectory(prefix='.kexedit-runtime-', dir=output.parent) as scratch:
        package(output, Path(scratch), package_id, target, label, node, license_file, target_dir)


if __name__ == '__main__':
    main()
