"""The selectable Blender proxy for the followed initial frame."""
from uuid import uuid4

import bpy

from .file_edit import apply, transition_target
from .pose import from_blender, pose_ops, same_pose, to_blender


TAG = 'kexedit_anchor_session'


def transform_active():
    return any(op.bl_idname.startswith('TRANSFORM_OT_')
               for window in bpy.context.window_manager.windows for op in window.modal_operators)


def undo_step():
    stack = bpy.context.window_manager.undo_stack
    active = stack.active if stack else None
    return active.as_pointer() if active else None


def object_pose(obj):
    return tuple(obj.location), tuple(obj.rotation_quaternion)


def selection(window_id):
    window = next((w for w in bpy.context.window_manager.windows if w.as_pointer() == window_id), None)
    if window is None:
        return None
    layer = window.view_layer
    active = layer.objects.active
    if active and active.mode != 'OBJECT':
        return None
    selected = [obj for obj in layer.objects if obj.select_get(view_layer=layer)]
    return layer, active, selected


def remove_proxy(obj):
    bpy.data.objects.remove(obj, do_unlink=True)


class Anchor:
    def __init__(self, path, scene, window_id):
        self.path = path
        self.scene = scene.name
        self.token = uuid4().hex
        self.name = None
        self.authored = self.baseline = self.edit_path = None
        self.editable = False
        self.done, self.undone = [], []
        self.changes = []
        self.transition = None
        self.revision = self.observed_revision = ''
        self.error = None
        self.window_id = window_id
        self.open_selection = selection(window_id)

    def check_selection(self):
        if self.open_selection is not None and selection(self.window_id) != self.open_selection:
            self.open_selection = None

    def select_on_open(self, obj, editable):
        self.check_selection()
        initial, self.open_selection = self.open_selection, None
        if not editable or initial is None:
            return
        layer, _, selected = initial
        layer.update()
        if layer.objects.get(obj.name) != obj or not obj.visible_get(view_layer=layer):
            return
        for previous in selected:
            previous.select_set(False, view_layer=layer)
        obj.select_set(True, view_layer=layer)
        layer.objects.active = obj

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
            self.open_selection = None
            self.editable = False
            if obj:
                obj.hide_viewport = True
            return
        editable, pose, edit_path, self.observed_revision = overlay.frame[:4]
        if self.edit_path != edit_path:
            self.done.clear()
            self.undone.clear()
            self.edit_path = edit_path
        if pose is None:
            self.open_selection = None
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
            obj.empty_display_size = 3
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
        if created:
            self.select_on_open(obj, editable)
            if not bpy.app.background and bpy.ops.ed.undo_push.poll():
                bpy.ops.ed.undo_push(message='Open KexEdit Anchor')

    def sample(self):
        obj = self.object()
        if obj is None or self.baseline is None:
            return
        pose = object_pose(obj)
        step = undo_step()
        previous = self.changes[-1][1] if self.changes else self.baseline
        if same_pose(previous, pose):
            return
        if self.changes and self.changes[-1][0] == step:
            self.changes[-1] = step, pose
        else:
            self.changes.append((step, pose))

    def commit(self):
        self.sample()
        changes, self.changes = self.changes, []
        if not changes or (obj := self.object()) is None:
            return False
        if not self.editable:
            obj.location, obj.rotation_quaternion = self.baseline
            return False
        for step, native_after in changes:
            before = self.authored
            try:
                after = from_blender(native_after, self.baseline, before)
                if before == after:
                    continue
                follows_history = self.observed_revision == self.revision
                self.write(before, after, revision=self.observed_revision)
            except (OSError, ValueError, ZeroDivisionError) as error:
                self.error = str(error)
                obj.location, obj.rotation_quaternion = self.baseline
                break
            self.record(step, None, before, after, follows_history)
            self.baseline = native_after
        return True  # Refresh from disk on success and on refusal.

    def write(self, before, after, *, revision):
        self.revision = apply(self.path, pose_ops(before, after), expected_path=self.edit_path, revision=revision)
        self.observed_revision = self.revision
        self.authored = after
        self.error = None

    def write_target(self, index, before, after, *, baseline, path, revision):
        saved = transition_target(self.path, index, before, after, baseline=baseline,
                                  expected_path=path, revision=revision)
        if saved is not None:
            self.revision = self.observed_revision = saved
            self.error = None
        return saved

    def record(self, step, index, before, after, follows_history):
        if not follows_history:
            self.done.clear()
        self.done.append((step, index, before, after))
        self.undone.clear()

    def restore_history(self, step, redo):
        source, dest = (self.undone, self.done) if redo else (self.done, self.undone)
        if step is None or not source or source[-1][0] != step:
            return
        _, index, before, after = source[-1]
        if not redo:
            before, after = after, before
        try:
            if index is None:
                self.write(before, after, revision=self.revision)
            else:
                self.write_target(index, before, after, baseline=before,
                                  path=self.edit_path, revision=self.revision)
        except (OSError, ValueError) as error:
            self.error = str(error)
            source.clear()
            dest.clear()
        else:
            dest.append(source.pop())
