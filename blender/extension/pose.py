"""Convert the authored initial frame and build conditional pose edits."""
from math import hypot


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
