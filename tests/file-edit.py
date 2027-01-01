"""File-writer contract. Run with the native executable as the only argument."""
import errno
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

cli = Path(sys.argv[1]).resolve(strict=True)
repo = Path(__file__).resolve().parents[1]
original = (repo / 'src/authoring/first-drop.kex').read_bytes()
edit = b'[{"p":["initial","speed"],"od":6.7,"oi":0}]'
inverse = b'[{"p":["initial","speed"],"od":0,"oi":6.7}]\n'
changed = original.replace(b'"speed": 6.7', b'"speed": 0', 1)


def run(*args, error=None, cwd=None):
    p = subprocess.run([cli, *args], cwd=cwd, capture_output=True, timeout=5)
    if error is not None:
        assert p.returncode == 1 and not p.stdout and error in p.stderr, (args, p)
        return p.stderr
    assert p.returncode == 0 and not p.stderr, (args, p)
    return p.stdout


def windows(root):
    ride = root / 'ride.kex'
    ride.write_bytes(original)
    apply = ('apply', ride, edit.decode())

    def refuse(args, diagnostic):
        stderr = run(*args, cwd=root, error=diagnostic)
        assert ride.read_bytes() == original
        return stderr

    lock = root / 'ride.kex.kexedit-lock'
    lock.mkdir()
    refuse(apply, b'ride is locked by another writer')
    lock.rmdir()
    assert list(root.iterdir()) == [ride]
    # The Windows CRT shares reads and writes, but not deletion or replacement.
    with ride.open('rb'):
        error = refuse(apply, b'cannot replace ride:')
        assert error.endswith(b'\nNo changes written.\n'), error
        assert list(root.iterdir()) == [ride]

    target = ('--target', 'ride.sock')
    for args in [('host', ride, *target), ('get', *target), ('stop', *target)]:
        refuse(args, b'Live targets require Unix sockets.')
    for source in [(ride,), target]:
        refuse(('capture', *source, '--output', 'drop.png'), b'capture: requires a Unix executable')
    assert list(root.iterdir()) == [ride]
    assert run(*apply, cwd=root) == inverse and ride.read_bytes() == changed
    assert list(root.iterdir()) == [ride]


if os.name == 'nt':
    with tempfile.TemporaryDirectory() as scratch:
        windows(Path(scratch).resolve())
    sys.exit(0)


def revision(path):
    s = path.stat()
    return f'{s.st_dev}:{s.st_ino}:{s.st_size}:{s.st_mtime_ns}:{s.st_ctime_ns}'


def connect(fifo, process):
    # Opening the writer proves the CLI reached --ops-file with its snapshot pinned.
    deadline = time.monotonic() + 5
    while process.poll() is None and time.monotonic() < deadline:
        try:
            return os.open(fifo, os.O_WRONLY | os.O_NONBLOCK)
        except OSError as e:
            if e.errno != errno.ENXIO:
                raise
            time.sleep(.005)
    raise AssertionError('writer never reached the ops file')


def race(root, swap):
    parent = root / 'rides'
    parent.mkdir()
    ride = parent / 'ride'
    ride.write_bytes(original)
    alias = root / 'alias'
    alias.symlink_to(ride)
    lock = parent / 'ride.kexedit-lock'
    fifo = root / 'ops'
    os.mkfifo(fifo)
    with subprocess.Popen([cli, 'apply', alias, '--ops-file', fifo], stdout=subprocess.PIPE, stderr=subprocess.PIPE) as p:
        try:
            with os.fdopen(connect(fifo, p), 'wb') as f:
                assert lock.stat().st_mode & 0o777 == 0o700
                run('undo', ride, inverse, error=b'locked')
                if swap == 'lock':
                    lock.rmdir()
                    lock.mkdir()
                elif swap == 'parent':
                    parent.rename(root / 'moved')
                    parent.mkdir()
                    ride.write_bytes(original)
                elif swap == 'ride':
                    ride.unlink()
                    ride.write_bytes(original)
                else:
                    ride.write_bytes(original + b' ')
                before = revision(ride), ride.read_bytes()
                f.write(edit)
            out, err = p.communicate(timeout=5)
        finally:
            if p.poll() is None:
                p.kill()
    assert p.returncode == 1 and not out and (b'saved again' if swap == 'contents' else b'ownership changed') in err, (swap, out, err)
    assert (revision(ride), ride.read_bytes()) == before and alias.is_symlink()
    if swap == 'lock':
        lock.rmdir()  # the old owner must leave the new, empty lock in place
    if swap == 'parent':
        moved = root / 'moved' / 'ride'
        assert moved.read_bytes() == original and list(moved.parent.iterdir()) == [moved]
    assert list(parent.iterdir()) == [ride]


for case in ('lock', 'parent', 'ride', 'contents'):
    with tempfile.TemporaryDirectory() as scratch:
        race(Path(scratch).resolve(), case)

with tempfile.TemporaryDirectory() as scratch:
    ride = Path(scratch).resolve() / 'ride'
    ride.write_bytes(original)
    ride.chmod(0o640)
    start = revision(ride)
    with ride.open('rb') as old:
        reply = run('apply-for-file', ride, start, edit)
        assert json.loads(reply) == revision(ride) != start
        assert old.read() == original and ride.read_bytes() == changed
        assert ride.stat().st_mode & 0o777 == 0o640
    assert run('undo', ride, inverse) == original
    run('apply-for-file', ride, start, edit, error=b'saved again')
    assert ride.read_bytes() == original
    for data, ops, reason in [
        (b'{', edit, b'malformed JSON'),
        ((repo / 'oracle/rust-core/canonical/manual.kex').read_bytes(), edit, b'requires a version 5 ride'),
        (original, edit[:-1] + b',' + edit[1:], b'op 1'),
        (original, b'[{"p":[],"p":[]}]', b'duplicate JSON member'),
    ]:
        ride.write_bytes(data)
        before = revision(ride)
        run('apply', ride, ops, error=reason)
        assert revision(ride) == before and ride.read_bytes() == data and list(ride.parent.iterdir()) == [ride]
print('file writer: alias exclusion, four intervening saves/ownership changes, revision ABA, atomic replacement and refusal cleanup passed')
