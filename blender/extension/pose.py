"""Convert the authored initial frame and submit conditional pose edits."""
import json
from math import hypot
import os
from pathlib import Path
import socket
import stat
import subprocess


CLI = Path(__file__).with_name('kexedit')
FIELDS = ('position', 'rotation')


def to_blender(pose):
    (x, y, z), (qx, qy, qz, w) = pose
    # Conjugate the rotation by the +90° X change of basis.
    return (x, -z, y), (w, qx, -qz, qy)


def from_blender(pose, baseline, authored):
    p, q = pose
    old_p, old_q = baseline
    x, y, z = p
    actual = (x, z, -y)
    unchanged = (p[0] == old_p[0], p[2] == old_p[2], p[1] == old_p[1])
    position = tuple(old if keep else new for old, new, keep in zip(authored[0], actual, unchanged))
    w, qx, qy, qz = q
    length = hypot(*q)
    sign = -1 if sum(a * b for a, b in zip(q, old_q)) < 0 else 1
    # Keep the authored precision of the untouched channel, not Blender floats.
    return (position,
            authored[1] if same_rotation(q, old_q) else tuple(sign * n / length for n in (qx, qz, -qy, w)))


def same_rotation(a, b):
    return a == b or a == tuple(-n for n in b)


def same_pose(a, b):
    return a[0] == b[0] and same_rotation(a[1], b[1])


def pose_ops(before, after):
    # Guard the entire initial frame even when only one channel changed.
    return [{'p': ['initial', field], 'od': old, 'oi': new}
            for field, old, new in zip(FIELDS, before, after)]


def cli_executable():
    # Blender's ZIP installer does not preserve the executable bit.
    mode = CLI.stat().st_mode
    if not mode & stat.S_IXUSR:
        CLI.chmod(mode | stat.S_IXUSR)
    return CLI


def apply(path, ops, *, expected_path, revision=''):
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
