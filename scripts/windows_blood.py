"""Build the Windows x64 candidate without a redistributable CRT dependency."""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile


TARGET = 'x86_64-pc-windows-msvc'


def check_imports(exe):
    report = subprocess.check_output(['llvm-readobj', '--coff-imports', exe], text=True)
    imports = {line.split(': ', 1)[1].lower() for line in report.splitlines() if line.startswith('  Name: ')}
    unexpected = imports - {'kernel32.dll', 'api-ms-win-core-synch-l1-2-0.dll', 'bcrypt.dll', 'ws2_32.dll'}
    if 'Format: COFF-x86-64' not in report or 'kernel32.dll' not in imports or unexpected:
        raise SystemExit(f'{exe}: expected x64 with static CRT and system imports only, got {sorted(imports)}')


def check_notices(path):
    root = Path(shutil.which('blood')).resolve().parents[1]
    text = path.read_bytes()
    for name in ('LICENSE', 'THIRD-PARTY-NOTICES.md', 'UNICODE-LICENSE.txt'):
        notice = (root / name).read_bytes()
        if not notice.strip() or notice not in text:
            raise SystemExit(f'Missing Blood notice: {name}')


def build(entry, output):
    # Blood 0.0.28's Windows bootstrap forces -fms-runtime-lib=dll and excludes libcmt.
    # Keep its IR, resources and system libraries; link the static MSVC CRT instead.
    with tempfile.TemporaryDirectory(dir=output.parent) as scratch:
        ir = Path(scratch).resolve() / 'ir'
        subprocess.run(['blood', 'build', entry, '--release', '--target', TARGET, '--emit', 'ir', '-o', ir],
                       cwd=Path(__file__).resolve().parents[1] / 'src', check=True,
                       env=dict(os.environ, BLOOD_CPU='generic'))
        subprocess.run([os.environ.get('BLOOD_CC', 'clang'), f'--target={TARGET}', '-O3', '-ffp-contract=off',
                        '-ffunction-sections', '-fdata-sections', '-fms-runtime-lib=static', '-fuse-ld=lld',
                        *sorted(ir.glob('*.ll')), ir / 'blood0.res', '-Wl,/STACK:8388608,/OPT:REF,/MANIFEST:NO',
                        '-lkernel32', '-lsynchronization', '-lbcrypt', '-lws2_32', '-llegacy_stdio_definitions',
                        '-llibcmt', '-llibucrt', '-llibvcruntime', '-o', output], check=True)


if __name__ == '__main__':
    cli = Path('.artifacts/blood/kexedit.exe')
    build('kexedit.main', cli)
    check_imports(cli)
