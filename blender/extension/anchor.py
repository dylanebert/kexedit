"""The selectable Blender proxy for the followed initial frame."""
from uuid import uuid4

import bpy

from .pose import apply, from_blender, pose_ops, same_pose, to_blender


TAG = 'kexedit_anchor_session'


def transform_active():
    return any(op.bl_idname.startswith('TRANSFORM_OT_')
               for window in bpy.context.window_manager.windows for op in window.modal_operators)


def object_pose(obj):
    return tuple(obj.location), tuple(obj.rotation_quaternion)


def remove_proxy(obj):
    bpy.data.objects.remove(obj, do_unlink=True)


class Anchor:
    def __init__(self, path, scene):
        self.path = path
        self.scene = scene.name
        self.token = uuid4().hex
        self.name = None
        self.authored = self.baseline = self.edit_path = None
        self.editable = False
        self.done, self.undone = [], []
        self.error = None

    def object(self):
        obj = bpy.data.objects.get(self.name) if self.name else None
        if obj is not None and obj.get(TAG) == self.token:
            return obj
        for obj in bpy.data.objects:
            if obj.get(TAG) == self.token:
                self.name = obj.name
                return obj

    def close(self):
        if obj := self.object():
            remove_proxy(obj)

    def sync(self, overlay):
        obj = self.object()
        if overlay is None:
            self.editable = False
            if obj:
                obj.hide_viewport = True
            return
        editable, pose, edit_path = overlay.frame
        if self.edit_path != edit_path:
            self.done.clear()
            self.undone.clear()
            self.edit_path = edit_path
        if pose is None:
            return
        scene = bpy.data.scenes.get(self.scene)
        if scene is None:
            return
        created = obj is None
        if created:
            title = self.path.name.removesuffix('.ride.json').removesuffix('.kex').replace('-', ' ').title()
            obj = bpy.data.objects.new(f'{title} — Anchor', None)
            obj[TAG] = self.token
            obj.empty_display_type = 'PLAIN_AXES'
            obj.show_in_front = True
            obj.hide_render = True
            obj.rotation_mode = 'QUATERNION'
            obj.lock_scale = (True,) * 3
            scene.collection.objects.link(obj)
            self.name = obj.name
        obj.hide_viewport = False
        self.editable = editable
        authored = tuple(map(tuple, pose))
        if self.authored != authored:
            # A different external pose supersedes the Blender pose history.
            self.done.clear()
            self.undone.clear()
        self.authored = authored
        obj.lock_location = obj.lock_rotation = (not editable,) * 3
        obj.lock_rotation_w = not editable
        obj.lock_rotations_4d = not editable
        obj.location, obj.rotation_quaternion = to_blender(self.authored)
        self.baseline = object_pose(obj)
        if created and not bpy.app.background and bpy.ops.ed.undo_push.poll():
            bpy.ops.ed.undo_push(message='Open KexEdit Anchor')

    def changed(self):
        obj = self.object()
        return obj and self.baseline and not same_pose(object_pose(obj), self.baseline)

    def commit(self):
        if not self.changed():
            return False
        obj = self.object()
        if not self.editable:
            obj.location, obj.rotation_quaternion = self.baseline
            return False
        before = self.authored
        native_before = self.baseline
        native_after = object_pose(obj)
        try:
            after = from_blender(native_after, native_before, before)
            if before == after:
                obj.location, obj.rotation_quaternion = self.baseline
                return False
            self.write(before, after)
        except (OSError, ValueError, ZeroDivisionError) as error:
            self.error = str(error)
            obj.location, obj.rotation_quaternion = self.baseline
        else:
            self.done.append((before, after, native_before, native_after))
            self.undone.clear()
            self.baseline = native_after
        return True  # Refresh from disk on success and on refusal.

    def write(self, before, after):
        apply(self.path, pose_ops(before, after), expected_path=self.edit_path)
        self.authored = after
        self.error = None

    def restore_history(self, previous, redo):
        obj = self.object()
        source, dest = (self.undone, self.done) if redo else (self.done, self.undone)
        if obj is None or previous is None or not source:
            return False
        before, after, native_before, native_after = source[-1]
        if not redo:
            before, after = after, before
            native_before, native_after = native_after, native_before
        if not (same_pose(previous, native_before) and same_pose(object_pose(obj), native_after)):
            return False
        try:
            self.write(before, after)
        except (OSError, ValueError) as error:
            self.error = str(error)
            source.clear()
            dest.clear()
        else:
            dest.append(source.pop())
        self.baseline = object_pose(obj)
        return True
