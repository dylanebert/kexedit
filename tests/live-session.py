"""Unix session invariants. Pass the native executable as the only argument."""
from contextlib import closing
from itertools import permutations
import json
from pathlib import Path
import select
import socket
import subprocess
import sys
from tempfile import TemporaryDirectory
from time import monotonic, sleep

cli = Path(sys.argv[1]).resolve(strict=True)
original = (Path(__file__).resolve().parents[1] / 'src/authoring/first-drop.kex').read_bytes()


def document(speed):
    return original.replace(b'"speed": 6.7', f'"speed": {speed}'.encode(), 1)


def edit(old, new):
    return json.dumps([{'p': ['initial', 'speed'], 'od': old, 'oi': new}])


def connect():
    peer = socket.socket(socket.AF_UNIX)
    peer.settimeout(3)
    peer.connect(str(target))
    return peer


def send(*words, framed=True):
    peer = connect()
    peer.sendall(json.dumps(words).encode())
    if framed:
        peer.shutdown(socket.SHUT_WR)
    return peer


def reply(peer):
    with peer, peer.makefile('rb') as stream:
        return json.load(stream)


def wait_for(test):
    deadline = monotonic() + 3
    while not test():
        assert monotonic() < deadline, 'host did not publish'
        sleep(.005)


def history():
    # Model visible commits, not attempted operations. Concurrent winners are
    # determined from their receipts, never from the order of connect().
    counts = dict(race=0, lost=0, refused=0, undo=0)
    for order in permutations(('race', 'lost', 'refused', 'undo')):
        stack = [6.7]
        for action in (*order, 'undo', 'undo'):
            old = stack[-1]
            new = len(stack) * 2
            counts[action] += 1
            if action == 'race':
                peers = [send('apply', edit(old, n)) for n in (new, new + 1)]
                results = list(map(reply, peers))
                assert sum('stdout' in r for r in results) == 1, results
                winner = int('stdout' in results[1])
                assert results[1 - winner]['code'] == 1
                stack.append(new + winner)
            elif action == 'lost':
                send('apply', ' ' * 20000 + edit(old, new)).close()
                wait_for(lambda: ride.read_bytes() == document(new))
                stack.append(new)
            elif action == 'refused':
                assert reply(send('apply', edit(99, new)))['code'] == 1
            else:
                result = reply(send('undo'))
                if len(stack) > 1:
                    stack.pop()
                    assert result.get('stdout', '').encode() == document(stack[-1]), (order, stack, result.get('error'))
                else:
                    assert 'no edit in history' in result['error'], (order, result)
            assert ride.read_bytes() == reply(send('get'))['stdout'].encode() == document(stack[-1]), order
    print('session orders:', counts)


with TemporaryDirectory() as directory:
    root = Path(directory).resolve()
    ride = root / 'ride.kex'
    ride.write_bytes(original)
    lock = root / 'ride.kex.kexedit-lock'
    target = root / 'live'
    target.symlink_to('missing')
    command = [cli, 'host', ride, '--target', 'live']
    refused = subprocess.run(command, cwd=root, capture_output=True, timeout=3)
    assert refused.returncode == 1 and target.is_symlink() and not lock.exists()
    target.unlink()
    with subprocess.Popen(command, cwd=root, umask=0) as host:
        try:
            wait_for(lambda: (lock / 'host-target').exists() and (lock / 'host-target').read_bytes())
            assert (lock / 'host-target').read_bytes() == bytes(target)
            assert target.stat().st_mode & 0o777 == 0o600
            with closing(send('apply', edit(6.7, 99), framed=False)) as partial:
                history()
                with connect() as broken:
                    broken.sendall(b'["apply",')
                    broken.shutdown(socket.SHUT_WR)
                    assert reply(broken)['code'] == 1
                with connect() as malformed:
                    malformed.sendall(br'["get","\ud800"]')
                    malformed.shutdown(socket.SHUT_WR)
                    assert reply(malformed)['error'] == 'invalid host request'
                # A new revision of this same inode cannot authorize edits to a stale tree.
                ride.write_bytes(document(12))
                s = ride.stat()
                revision = f'{s.st_dev}:{s.st_ino}:{s.st_size}:{s.st_mtime_ns}:{s.st_ctime_ns}'
                assert 'stale ride snapshot' in reply(send('apply-for-file', str(ride), revision, edit(6.7, 0)))['error']
                assert reply(send('get'))['stdout'].encode() == original
                assert ride.read_bytes() == document(12)
                stop = connect()
                target.unlink()
                target.write_bytes(b'replacement')
                stop.sendall(b'["stop"]')
                stop.shutdown(socket.SHUT_WR)
                assert reply(stop) == {'stdout': ''} and not lock.exists()
                assert target.read_bytes() == b'replacement'
                assert reply(partial)['error'] == 'host is stopping'
                assert host.wait(timeout=3) == 0
        finally:
            if host.poll() is None:
                host.kill()
    target.unlink()
    # A peer that read the entire mutation but lost its acknowledgement must
    # see no retry. A read has no ambiguous side effect.
    with socket.socket(socket.AF_UNIX) as listener:
        listener.bind(str(target))
        listener.listen()
        listener.settimeout(3)
        ops = root / 'ops.json'
        ops.write_text(edit(6.7, 0))
        for verb, response in [('apply', b''), ('undo', b'{}'), ('undo', br'{"stdout":"\ud800"}'), ('get', b'{')]:
            args = ['--ops-file', ops] if verb == 'apply' else []
            with subprocess.Popen([cli, verb, '--target', target, *args], stdout=subprocess.PIPE, stderr=subprocess.PIPE) as client:
                with listener.accept()[0] as peer, peer.makefile('rb') as stream:
                    peer.settimeout(3)
                    assert json.load(stream) == ([verb, ops.read_text()] if args else [verb])
                    peer.sendall(response)
                out, err = client.communicate(timeout=3)
                assert client.returncode == 1 and not out and (b'outcome_unknown:' in err) == (verb != 'get'), err
                assert not select.select([listener], [], [], 0)[0], 'client retried'
print('snapshot, endpoint ownership, EOF framing, stop and ambiguous replies passed')
