"""Submit guarded edits through the native file writer or its owning host."""
import json
from math import isfinite
from pathlib import Path
import socket
import stat
import subprocess


CLI = Path(__file__).with_name('kexedit')


def transition_target(path, index, authored, proposed, *, baseline, expected_path, revision):
    """Replace one target at its canonical v5 index, returning the saved revision.

    Use the exact authored value as the guard, not the displayed baseline.
    An unchanged display (or unchanged authored value) makes no request and
    returns None: no save, revision receipt or undo entry to record.
    """
    if type(index) is not int or index < 0:
        raise ValueError('Expected a nonnegative transition index.')
    if type(proposed) not in (int, float) or (type(proposed) is float and not isfinite(proposed)):
        raise ValueError('Expected a finite transition target.')
    if proposed == baseline or proposed == authored:
        return None
    ops = [{'p': ['transitions', index, 'to'], 'od': authored, 'oi': proposed}]
    return apply(path, ops, expected_path=expected_path, revision=revision)


def cli_executable():
    # Blender's ZIP installer does not preserve the executable bit.
    mode = CLI.stat().st_mode
    if not mode & stat.S_IXUSR:
        CLI.chmod(mode | stat.S_IXUSR)
    return CLI


def apply(path, ops, *, expected_path, revision):
    path = path.resolve(strict=True)
    if str(path) != expected_path:
        raise ValueError('The selected ride now points to a different file.')
    request = ['apply-for-file', str(path), revision, json.dumps(ops)]
    lock = path.with_name(path.name + '.kexedit-lock')
    try:
        lock.stat()
    except FileNotFoundError:
        # The CLI acquires its own lock; a host that starts in this gap wins or
        # loses that race normally. Never retry an ambiguous mutation.
        try:
            process = subprocess.run([cli_executable(), *request],
                                     capture_output=True, text=True, timeout=2)
        except subprocess.TimeoutExpired as error:
            raise ValueError('Edit outcome unknown; following the saved ride.') from error
        if process.returncode:
            raise ValueError(process.stderr.strip())
        output = process.stdout
    else:
        target = (lock / 'host-target').read_bytes()
        encoded = json.dumps(request).encode()
        with socket.socket(socket.AF_UNIX) as peer:
            peer.settimeout(2)
            peer.connect(target)
            try:
                peer.sendall(encoded)
                peer.shutdown(socket.SHUT_WR)
                with peer.makefile('rb') as response:
                    reply = json.load(response)
                if 'stdout' not in reply and 'error' not in reply:
                    raise ValueError('Missing host reply')
            except (OSError, ValueError) as error:
                raise ValueError('Edit outcome unknown; following the saved ride.') from error
        if 'error' in reply:
            raise ValueError(reply['error'])
        output = reply['stdout']
    return json.loads(output)
