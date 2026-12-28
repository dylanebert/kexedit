from pathlib import Path

import blf
import bpy
import gpu
from bpy.app.handlers import persistent
from bpy_extras.io_utils import ImportHelper
from mathutils import Vector

from .anchor import Anchor, TAG, object_pose, remove_proxy, transform_active, undo_step
from .live import Watch, reap_workers
from .native import chord_selection


HEARTLINE = 0xebdbb2


def line_batch(points):
    fmt = gpu.types.GPUVertFormat()
    pos = fmt.attr_add(id='pos', comp_type='F32', len=3, fetch_mode='FLOAT')
    count = len(points) // 12
    vertices = gpu.types.GPUVertBuf(fmt, count)
    vertices.attr_fill(pos, points.cast('f', shape=(count, 3)))
    return gpu.types.GPUBatch(type='LINES', buf=vertices)


def line_batches(points):
    chunk_bytes = 8192 * 12
    for start in range(0, len(points), chunk_bytes):
        yield line_batch(points[start:start + chunk_bytes])


def path_batches(lines):
    for rgb, points in lines.items():
        color = tuple(byte / 255 for byte in rgb.to_bytes(3, 'big')) + (1,)
        for batch in line_batches(points):
            yield rgb, color, batch


def selection_batches(chords, selection):
    first, stop, edges = selection
    yield from line_batches(chords[first * 12:stop * 12])
    if edges:
        yield line_batch(memoryview(edges).cast('B'))


class Overlay:
    def __init__(self, geometry):
        self.name, self.status, self.lines, self.bounds, self.frame = geometry
        self.batches = []
        self.shader = None
        self.upload = None
        self.upload_progress = False
        self.selection = None
        self.selection_upload = None
        self.selection_batches = []

    def select(self, item):
        travel = item and item['travel']
        self.selection = (chord_selection(self.lines[HEARTLINE], self.frame[5], travel)
                          if HEARTLINE in self.lines and travel and travel[0] < travel[1] else None)
        self.selection_batches.clear()
        self.selection_upload = (selection_batches(self.lines[HEARTLINE], self.selection)
                                 if self.selection is not None else None)

    def draw_selection(self):
        if self.selection_batches:
            active = bpy.context.preferences.themes[0].view_3d.object_active
            self.shader.uniform_float('color', tuple(active) + (1,))
            self.shader.uniform_float('lineWidth', 4.0)
            for batch in self.selection_batches:
                batch.draw(self.shader)

    def draw(self):
        if not self.lines or not bpy.context.space_data.overlay.show_overlays:
            return
        if self.shader is None:
            self.shader = gpu.shader.from_builtin('POLYLINE_UNIFORM_COLOR')
            self.upload = path_batches(self.lines)
        # Share the existing upload budget with selection; touch only the
        # active interval, not every possible selection in the document.
        for slot in range(3):
            if self.selection_upload is not None and (slot == 0 or self.upload is None):
                batch = next(self.selection_upload, None)
                if batch is not None:
                    self.selection_batches.append(batch)
                    self.upload_progress = True
                    continue
                self.selection_upload = None
            if self.upload is None:
                break
            batch = next(self.upload, None)
            if batch is None:
                self.upload = None
                continue
            self.batches.append(batch)
            self.upload_progress = True
        self.shader.bind()
        self.shader.uniform_float('viewportSize', gpu.state.viewport_get()[2:])
        first_orientation = next((i for i, batch in enumerate(self.batches) if batch[0] != HEARTLINE),
                                 len(self.batches))
        self.draw_batches(self.batches[:first_orientation])
        self.draw_selection()
        self.draw_batches(self.batches[first_orientation:])

    def draw_batches(self, batches):
        self.shader.uniform_float('lineWidth', 2.0)
        for _, color, batch in batches:
            self.shader.uniform_float('color', color)
            batch.draw(self.shader)


overlay = None
handle = None
watch = None
watch_status = None
frame_target = None
anchor = None
sync_pending = False
history_previous = None
restoring_history = False


def viewport_target(context):
    area, window = context.area, context.window
    if window and area and area.type == 'VIEW_3D':
        view = context.region_data or area.spaces.active.region_3d
        return tuple(item.as_pointer() for item in (window, window.screen, area, view))


def view_lock(space):
    if space.lock_object:
        return 'Clear Lock to Object.'
    if space.lock_cursor:
        return 'Uncheck To 3D Cursor.'


def fit(area, view, bounds, *, automatic=False):
    space = area.spaces.active
    if view_lock(space):
        return False
    regions = [r for r in area.regions if r.type == 'WINDOW']
    region = next((r for r in regions if r.data == view), regions[0] if len(regions) == 1 else None)
    if not region or min(region.width, region.height) <= 0:
        return False
    if view.view_perspective == 'CAMERA':
        if automatic:
            return False
        view.view_perspective = 'PERSP'
    low, high = map(Vector, bounds)
    view.view_location = (low + high) / 2
    aspect = max(region.width, region.height) / min(region.width, region.height)
    radius = max((high - low).length / 2 * 1.1, .01)
    view.view_distance = radius * (1 + (aspect * space.lens / 30) ** 2) ** .5
    near, far = view.view_distance - radius, view.view_distance + radius
    if space.clip_end <= far:
        space.clip_end = far * 1.01
    if space.clip_start >= near:
        space.clip_start = near * .99
    area.tag_redraw()
    return True


def frame_first(context, target, bounds):
    window_id, screen_id, area_id, view_id = target
    for window in context.window_manager.windows:
        if window.as_pointer() != window_id or window.screen.as_pointer() != screen_id:
            continue
        for area in window.screen.areas:
            if area.as_pointer() != area_id or area.type != 'VIEW_3D':
                continue
            space = area.spaces.active
            for view in space.region_quadviews or (space.region_3d,):
                if view.as_pointer() == view_id:
                    fit(area, view, bounds, automatic=True)
                    return


def restart_watch():
    global watch, watch_status, overlay, sync_pending
    path = watch.target
    watch.close()
    schedule_reap()
    watch = Watch(path)
    watch_status, overlay, sync_pending = 'Updating', None, False
    if not bpy.app.timers.is_registered(poll_watch):
        bpy.app.timers.register(poll_watch)
    redraw(bpy.context)


def poll_watch():
    global overlay, watch_status, frame_target, sync_pending
    active = transform_active()
    if not active and anchor.commit():
        restart_watch()
    update = watch.poll()
    if update is not None:
        watch_status, result = update
        overlay = Overlay(result) if result is not None else None
        sync_pending = watch_status != 'Updating'
        if frame_target and overlay and overlay.bounds:
            frame_first(bpy.context, frame_target, overlay.bounds)
            frame_target = None
        redraw(bpy.context)
    if sync_pending and not active:
        anchor.sync(overlay)
        sync_pending = False
        if overlay:
            overlay.select(selected_transition()[1])
    if watch.closed:
        schedule_reap()
        return None
    if overlay and (overlay.upload is not None or overlay.selection_upload is not None) and overlay.upload_progress:
        overlay.upload_progress = False
        redraw(bpy.context)
        return 0.01
    return 0.01 if active or watch_status == 'Updating' else 0.1


def schedule_reap():
    if not bpy.app.timers.is_registered(reap_workers) and reap_workers() is not None:
        bpy.app.timers.register(reap_workers, first_interval=0.1, persistent=True)


def stop_watch():
    global watch, watch_status
    if watch is not None:
        watch.close()
        if bpy.app.timers.is_registered(poll_watch):
            bpy.app.timers.unregister(poll_watch)
        watch = watch_status = None
        schedule_reap()


def redraw(context):
    for window in context.window_manager.windows:
        for area in window.screen.areas:
            if area.type == 'VIEW_3D':
                area.tag_redraw()


@persistent
def reset(_):
    global anchor, overlay, frame_target, sync_pending, history_previous
    stop_watch()
    if anchor:
        anchor.close()
    anchor = overlay = frame_target = history_previous = None
    sync_pending = False


@persistent
def remove_stale_proxies(_):
    for obj in list(bpy.data.objects):
        if TAG in obj and (anchor is None or obj.get(TAG) != anchor.token):
            remove_proxy(obj)


@persistent
def sample_transform(_scene, _depsgraph):
    if anchor and not restoring_history:
        anchor.check_selection()
        if not transform_active():
            anchor.sample()


@persistent
def history_pre(_):
    global history_previous, restoring_history
    if anchor:
        anchor.open_selection = None
        if anchor.commit():
            restart_watch()
        history_previous = undo_step()
        restoring_history = True


def history_post(redo):
    global history_previous, restoring_history
    remove_stale_proxies(None)
    if anchor:
        anchor.restore_history(undo_step() if redo else history_previous, redo)
        # An undo snapshot can contain an old proxy pose even when this was a
        # different object’s edit. Never let it become a new ride edit.
        obj = anchor.object()
        anchor.baseline = object_pose(obj) if obj else None
        anchor.editable = False
        restart_watch()
    history_previous = None
    restoring_history = False


@persistent
def undo_post(_):
    history_post(False)


@persistent
def redo_post(_):
    history_post(True)


def draw():
    if overlay:
        overlay.draw()


class KEXEDIT_OT_open(bpy.types.Operator, ImportHelper):
    bl_idname = 'kexedit.open_path'
    bl_label = 'Open KexEdit Ride'
    filename_ext = '.kex'
    filter_glob: bpy.props.StringProperty(default='*.kex;*.ride.json', options={'HIDDEN'})

    def invoke(self, context, event):
        # Capture before ImportHelper switches context to the file browser.
        self.target = viewport_target(context)
        self.window_id = context.window.as_pointer()
        return ImportHelper.invoke(self, context, event)

    def execute(self, context):
        global anchor, watch, watch_status, frame_target
        path = Path(bpy.path.abspath(self.filepath)).absolute()
        reset(None)
        frame_target = getattr(self, 'target', viewport_target(context))
        window_id = getattr(self, 'window_id', context.window.as_pointer() if context.window else None)
        anchor = Anchor(path, context.scene, window_id)
        watch = Watch(path)
        watch_status = 'Updating'
        bpy.app.timers.register(poll_watch)
        redraw(context)
        return {'FINISHED'}


class KEXEDIT_OT_clear(bpy.types.Operator):
    bl_idname = 'kexedit.clear_path'
    bl_label = 'Clear KexEdit Path'

    def execute(self, context):
        reset(None)
        redraw(context)
        return {'FINISHED'}


class KEXEDIT_OT_frame(bpy.types.Operator):
    bl_idname = 'kexedit.frame_path'
    bl_label = 'Fit KexEdit Path'

    @classmethod
    def poll(cls, context):
        return bool(overlay and overlay.lines and context.area and context.area.type == 'VIEW_3D')

    def execute(self, context):
        space = context.space_data
        if unlock := view_lock(space):
            self.report({'WARNING'}, f'Fit Path needs an unlocked view. View > View Lock: {unlock}')
            return {'CANCELLED'}
        view = context.region_data or space.region_3d
        return {'FINISHED'} if fit(context.area, view, overlay.bounds) else {'CANCELLED'}


QUANTITIES = {
    'normalG': ('Normal load', 'g'),
    'lateralG': ('Lateral load', 'g'),
    'pitchRadPerSecond': ('Pitch rate', 'rad/s'),
    'yawRadPerSecond': ('Yaw rate', 'rad/s'),
    'rollRadPerSecond': ('Roll rate', 'rad/s'),
    'pitchRad': ('Pitch angle', 'rad'),
    'yawRad': ('Yaw angle', 'rad'),
    'rollRad': ('Roll angle', 'rad'),
    'accelerationMps2': ('Acceleration', 'm/s²'),
    'speedMps': ('Speed', 'm/s'),
}


def transitions():
    if overlay and anchor.editable and not sync_pending:
        return overlay.frame[4] or ()
    return ()


def transition_key(item):
    return tuple(item[key] for key in ('lane', 'quantity', 'start', 'end'))


def transition_label(item):
    return f"{item['lane'].title()} · Ride ticks {item['start']}–{item['end']}"


def selected_transition():
    items = transitions()
    if items and anchor.transition is None:
        return 0, items[0]
    return next(((i, item) for i, item in enumerate(items)
                 if transition_key(item) == anchor.transition), (None, None))


class KEXEDIT_OT_select_transition(bpy.types.Operator):
    bl_idname = 'kexedit.select_transition'
    bl_label = 'Select Transition'
    bl_options = {'INTERNAL'}

    index: bpy.props.IntProperty(options={'SKIP_SAVE'})
    revision: bpy.props.StringProperty(options={'SKIP_SAVE'})

    def execute(self, context):
        items = transitions()
        if not items or not 0 <= self.index < len(items) or self.revision != overlay.frame[3]:
            return {'CANCELLED'}
        item = items[self.index]
        anchor.transition = transition_key(item)
        overlay.select(item)
        redraw(context)
        return {'FINISHED'}


class KEXEDIT_MT_transitions(bpy.types.Menu):
    bl_label = 'Transitions'

    def draw(self, context):
        for i, item in enumerate(transitions()):
            op = self.layout.operator('kexedit.select_transition', text=transition_label(item))
            op.index, op.revision = i, overlay.frame[3]


class KEXEDIT_OT_edit_target(bpy.types.Operator):
    bl_idname = 'kexedit.edit_target'
    bl_label = 'Edit Transition Target'
    bl_options = {'INTERNAL'}

    target: bpy.props.FloatProperty(name='Target', precision=6, options={'SKIP_SAVE'})

    @classmethod
    def poll(cls, context):
        return (context.mode == 'OBJECT' and selected_transition()[1] is not None
                and context.preferences.edit.use_global_undo and bpy.ops.ed.undo_push.poll())

    def invoke(self, context, event):
        self.index, self.item = selected_transition()
        self.token = anchor.token
        self.path, self.revision = overlay.frame[2:4]
        self.target = self.item['to']
        self.baseline = self.target  # RNA stores this field as f32, not the authored f64.
        return context.window_manager.invoke_props_dialog(self, confirm_text='Save Target')

    def draw(self, context):
        quantity, unit = QUANTITIES[self.item['quantity']]
        self.layout.label(text=transition_label(self.item))
        self.layout.label(text=quantity)
        self.layout.prop(self, 'target', text=f'Target ({unit})')

    def execute(self, context):
        if not hasattr(self, 'token') or not anchor or self.token != anchor.token:
            return {'CANCELLED'}
        if anchor.commit():
            restart_watch()
        before = self.item['to']
        follows_history = self.revision == anchor.revision
        try:
            saved = anchor.write_target(self.index, before, self.target, baseline=self.baseline,
                                        path=self.path, revision=self.revision)
        except (OSError, ValueError) as error:
            anchor.error = str(error)
            self.report({'ERROR'}, anchor.error)
            restart_watch()
            return {'CANCELLED'}
        if saved is None:
            return {'CANCELLED'}
        # Only a saved edit gets a Blender step. Record its receipt alongside
        # anchor transforms in Blender's single undo order.
        bpy.ops.ed.undo_push(message=self.bl_label)
        anchor.record(undo_step(), self.index, before, self.target, follows_history)
        restart_watch()
        return {'FINISHED'}


def diagnostic_rows(text, width, measure):
    # Keep sidebar height and work bounded, even for long unbroken values.
    rows = []
    rest = text[:1024]
    for _ in range(5):
        rest = rest.lstrip()
        if not rest:
            break
        line, newline, tail = rest.partition('\n')
        end = min(256, len(line))
        if measure(line[:end]) > width:
            low, high = 1, end
            while low < high:
                middle = (low + high + 1) // 2
                if measure(line[:middle]) <= width:
                    low = middle
                else:
                    high = middle - 1
            end = low
        if end < len(line):
            split = line.rfind(' ', 0, end + 1)
            end = split if split > 0 else end
            rows.append(line[:end])
            rest = line[end:] + newline + tail
        else:
            rows.append(line)
            rest = tail
    return rows, bool(rest.strip() or len(text) > 1024)


class KEXEDIT_OT_copy_diagnostic(bpy.types.Operator):
    bl_idname = 'kexedit.copy_path_diagnostic'
    bl_label = 'Copy Full Diagnostic'

    def execute(self, context):
        if not watch or overlay or watch_status in (None, 'Updating'):
            return {'CANCELLED'}
        context.window_manager.clipboard = watch_status
        return {'FINISHED'}


class KEXEDIT_PT_path(bpy.types.Panel):
    bl_label = 'KexEdit Path'
    bl_space_type = 'VIEW_3D'
    bl_region_type = 'UI'
    bl_category = 'KexEdit'

    def draw(self, context):
        layout = self.layout
        layout.operator('kexedit.open_path', icon='FILE_FOLDER')
        if watch:
            layout.label(text=f"{'Selected' if watch.closed else 'Watching'}: {watch.target.name}")
        if overlay:
            space = context.space_data
            shown = space.overlay.show_overlays
            unlock = view_lock(space) if overlay.lines else None
            if not overlay.lines:
                layout.label(text='No solved path')
            elif not shown:
                layout.label(text='Viewport overlays hidden', icon='INFO')
            else:
                layout.label(text='Displayed path' if anchor.editable else 'Displayed path (read-only)')
            layout.label(text=overlay.status)
            if unlock:
                layout.label(text='Fit blocked by view lock', icon='INFO')
                layout.label(text='In View > View Lock:')
                layout.label(text=unlock)
            elif overlay.lines and shown:
                layout.label(text='Red: right     Green: up')
        elif watch and watch_status == 'Updating':
            layout.label(text='Updating path…')
        elif watch:
            layout.label(text='Path unavailable', icon='ERROR')
            scale = context.preferences.system.ui_scale
            blf.size(0, 13 * scale)
            width = max(1, context.region.width - 68 * scale)
            rows, more = diagnostic_rows(watch_status, width, lambda text: blf.dimensions(0, text)[0])
            for row in rows:
                layout.label(text=row)
            if more:
                layout.operator('kexedit.copy_path_diagnostic', icon='COPYDOWN')
            layout.label(text='Open the file again.' if watch.closed else 'Save a corrected file to retry.')
        if anchor and anchor.error:
            rows, _ = diagnostic_rows(anchor.error, max(1, context.region.width - 68),
                                      lambda text: blf.dimensions(0, text)[0])
            for row in rows:
                layout.label(text=row, icon='ERROR')
        if overlay or watch:
            row = layout.row(align=True)
            row.operator('kexedit.frame_path', text='Fit Path')
            row.operator('kexedit.clear_path', text='Clear')
        if transitions():
            layout.separator()
            col = layout.column(align=True)
            col.label(text='Transition Target')
            _, item = selected_transition()
            col.menu('KEXEDIT_MT_transitions', text=transition_label(item) if item else 'Select Transition')
            if item:
                quantity, unit = QUANTITIES[item['quantity']]
                col.label(text=f"{quantity}: {item['to']:.6g} {unit}")
                if item['travel'] is None:
                    col.label(text='Interval not solved')
                elif overlay.selection is None:
                    col.label(text='No heartline in interval')
                col.operator('kexedit.edit_target', text='Edit Target')


classes = (KEXEDIT_OT_open, KEXEDIT_OT_clear, KEXEDIT_OT_frame, KEXEDIT_OT_copy_diagnostic,
           KEXEDIT_OT_select_transition, KEXEDIT_MT_transitions, KEXEDIT_OT_edit_target, KEXEDIT_PT_path)


def register():
    global handle
    for cls in classes:
        bpy.utils.register_class(cls)
    bpy.app.handlers.load_pre.append(reset)
    bpy.app.handlers.load_post.append(remove_stale_proxies)
    bpy.app.handlers.exit_pre.append(reset)
    bpy.app.handlers.depsgraph_update_post.append(sample_transform)
    bpy.app.handlers.undo_pre.append(history_pre)
    bpy.app.handlers.redo_pre.append(history_pre)
    bpy.app.handlers.undo_post.append(undo_post)
    bpy.app.handlers.redo_post.append(redo_post)
    handle = bpy.types.SpaceView3D.draw_handler_add(draw, (), 'WINDOW', 'POST_VIEW')


def unregister():
    bpy.types.SpaceView3D.draw_handler_remove(handle, 'WINDOW')
    bpy.app.handlers.load_pre.remove(reset)
    bpy.app.handlers.load_post.remove(remove_stale_proxies)
    bpy.app.handlers.exit_pre.remove(reset)
    bpy.app.handlers.depsgraph_update_post.remove(sample_transform)
    bpy.app.handlers.undo_pre.remove(history_pre)
    bpy.app.handlers.redo_pre.remove(history_pre)
    bpy.app.handlers.undo_post.remove(undo_post)
    bpy.app.handlers.redo_post.remove(redo_post)
    reset(None)
    for cls in reversed(classes):
        bpy.utils.unregister_class(cls)
