"""Run in isolated Blender with --enable-event-simulate and -- ARCHIVE CLI EVIDENCE_DIR."""
from array import array
import faulthandler
import importlib
import json
import os
from pathlib import Path
import struct
import subprocess
import sys
from time import monotonic
import traceback

import bpy
from bpy_extras.view3d_utils import location_3d_to_region_2d
from mathutils import Vector

if not __debug__:
    raise SystemExit('run the viewport checks without Python optimization')

faulthandler.enable()
bpy.context.preferences.view.show_splash = False
archive, cli, evidence = map(lambda p: Path(p).resolve(), sys.argv[-3:])
source = Path(__file__).resolve().parents[1] / 'src/authoring/first-drop.kex'
original = source.read_bytes()
ride = evidence / 'first-drop.kex'
ride.write_bytes(original)


def replace(data):
    temp = ride.with_suffix('.tmp')
    temp.write_bytes(data)
    temp.replace(ride)


def scenario():
    assert bpy.ops.extensions.package_install_files(filepath=str(archive), repo='user_default',
                                                    enable_on_install=True) == {'FINISHED'}
    addon = importlib.import_module('bl_ext.user_default.kexedit_path')
    assert Path(addon.__file__).is_relative_to(os.environ['BLENDER_USER_RESOURCES'])
    window = bpy.context.window_manager.windows[0]
    area = next(a for a in window.screen.areas if a.type == 'VIEW_3D')
    # A second viewport on the same screen must not be framed.
    outliner = next(a for a in window.screen.areas if a.type == 'OUTLINER')
    other = next(a for a in window.screen.areas if a.type == 'PROPERTIES')
    other.type = 'VIEW_3D'
    other_view = other.spaces.active.region_3d
    other_view.view_location = (41, 42, 43)
    other_state = tuple(other_view.view_location), other_view.view_distance
    space = area.spaces.active
    space.show_region_ui = True
    space.overlay.show_floor = False
    space.overlay.show_axis_x = space.overlay.show_axis_y = False
    region = next(r for r in area.regions if r.type == 'WINDOW')
    view = space.region_3d
    camera = bpy.data.objects['Camera']
    camera_state = camera.matrix_world.copy(), camera.data.lens
    state = {}

    def pose():
        return (tuple(view.view_location), view.view_distance, tuple(view.view_rotation), view.view_perspective)

    def live():
        return (addon.overlay and addon.overlay.batches and addon.overlay.upload is None
                and addon.overlay.selection_upload is None)

    def capture(label):
        # Let the compositor receive the redraw before reading Blender's window pixels.
        area.tag_redraw()
        yield lambda: True
        path = str(evidence / f'{label}.png')
        if os.environ.get('KEXEDIT_XVFB_CAPTURE') == '1':
            # Mesa can return a black Blender screenshot even when Xvfb shows the path.
            subprocess.run(['import', '-window', 'root', path], check=True)
        else:
            with bpy.context.temp_override(window=window, area=area, region=region):
                assert bpy.ops.screen.screenshot(filepath=path) == {'FINISHED'}
        state[label] = dict(view=pose(), overlays=space.overlay.show_overlays,
                            status=addon.watch_status, path=addon.overlay.status if addon.overlay else None,
                            batches=len(addon.overlay.batches) if addon.overlay else 0)
        (evidence / 'state.json').write_text(json.dumps(state, indent=2))

    yield lambda: True
    sidebar = next(r for r in area.regions if r.type == 'UI')
    sidebar.active_panel_category = 'KexEdit'
    unframed = pose()
    with bpy.context.temp_override(window=window, area=area, region=region):
        assert bpy.ops.kexedit.open_path('INVOKE_DEFAULT', filepath=str(ride)) == {'RUNNING_MODAL'}

    def browser():
        for w in bpy.context.window_manager.windows:
            for a in w.screen.areas:
                if a.type == 'FILE_BROWSER' and a.spaces.active.params:
                    return w, a

    yield browser
    picker, browser_area = browser()
    params = browser_area.spaces.active.params
    params.directory = os.fsencode(evidence) + b'/'
    params.filename = ride.name
    browser_region = next(r for r in browser_area.regions if r.type == 'WINDOW')
    picker.event_simulate(type='RET', value='PRESS', x=browser_region.x + browser_region.width // 2,
                          y=browser_region.y + browser_region.height // 2)
    yield live
    first = addon.overlay.lines
    assert pose() != unframed, 'File browser open did not fit its source viewport'
    assert (tuple(other_view.view_location), other_view.view_distance) == other_state
    projected = [location_3d_to_region_2d(region, view, Vector(point))
                 for points in first.values() for point in struct.iter_unpack('=3f', points)]
    assert all(p is not None and 0 < p.x < region.width and 0 < p.y < region.height for p in projected)
    anchor = addon.anchor.object()
    assert bpy.context.view_layer.objects.active == anchor and bpy.context.selected_objects == [anchor]
    other.type = 'PROPERTIES'
    yield from capture('01-open')

    state['01-open']['projected_bounds'] = [min(p.x for p in projected), min(p.y for p in projected),
                                             max(p.x for p in projected), max(p.y for p in projected)]
    state['01-open']['region_size'] = [region.width, region.height]

    anchor = addon.anchor.object()
    assert anchor.name == 'First Drop — Anchor' and anchor.type == 'EMPTY'
    assert anchor.empty_display_type == 'PLAIN_AXES' and anchor.mode == 'OBJECT'
    assert {obj.name for obj in bpy.context.scene.objects} == {'Camera', 'Cube', 'Light', anchor.name}
    # Pick away from the origin, where the default cube and cursor overlap.
    projected_anchor = location_3d_to_region_2d(region, view, Vector((1.75, 0, 0)))
    ax, ay = round(region.x + projected_anchor.x), round(region.y + projected_anchor.y)

    def event(kind, x=ax, y=ay, **modifiers):
        window.event_simulate(type=kind, value='NOTHING' if kind == 'MOUSEMOVE' else 'PRESS',
                              x=x, y=y, **modifiers)
        if kind != 'MOUSEMOVE':
            window.event_simulate(type=kind, value='RELEASE', x=x, y=y, **modifiers)

    def file_pose():
        initial = json.loads(ride.read_bytes())['initial']
        return initial['position'], initial['rotation']

    def revision():
        stat = ride.stat()
        return stat.st_ino, stat.st_mtime_ns, stat.st_ctime_ns

    def native_active():
        return any(op.bl_idname.startswith('TRANSFORM_OT_') for op in window.modal_operators)

    event('MOUSEMOVE')
    # The first G must move the Empty without a manual click, then cancel.
    original_revision = revision()
    event('G')
    yield native_active
    event('MOUSEMOVE', ax + 85, ay + 35)
    yield lambda: addon.anchor.object().location.length > .1
    assert revision() == original_revision and addon.overlay.lines == first
    event('ESC')
    yield lambda: not native_active() and not addon.anchor.object().location.length
    yield lambda: True
    assert revision() == original_revision, 'Cancelled grab wrote the file'
    bpy.data.objects['Cube'].hide_set(True)
    addon.anchor.object().select_set(False)
    event('LEFTMOUSE')
    yield lambda: bpy.context.view_layer.objects.active == addon.anchor.object() and addon.anchor.object().select_get()

    # Confirm one native grab and follow the newly integrated world-space line.
    event('G')
    yield native_active
    event('MOUSEMOVE', ax + 70, ay + 50)
    yield lambda: addon.anchor.object().location.length > .1
    x, y, z = addon.anchor.object().location
    grab_position = [x, z, -y]
    event('RET', ax + 70, ay + 50)
    yield lambda: live() and file_pose()[0] == grab_position
    assert struct.unpack_from('=3f', addon.overlay.lines[0xebdbb2]) == (x, y, z)

    def endpoint_radius():
        chords = addon.overlay.lines[0xebdbb2]
        start = Vector(struct.unpack_from('=3f', chords))
        end = Vector(struct.unpack_from('=3f', chords, len(chords) - 12))
        return (end - start).length

    translated_radius = endpoint_radius()

    # Drive the native dialog with keyboard input. Its numeric field is
    # just above and to the left of the invocation point (single field).
    tx, ty = region.x + region.width // 2, region.y + region.height // 2
    scale = bpy.context.preferences.system.ui_scale
    fx, fy = tx - round(60 * scale), ty + round(30 * scale)
    anchored = ride.read_bytes()
    anchored_lines = addon.overlay.lines
    anchored_revision = revision()
    anchored_step = addon.undo_step()

    def selection_pixels(label, expected):
        image = bpy.data.images.load(str(evidence / f'{label}.png'))
        try:
            image.colorspace_settings.name = 'Non-Color'
            width, height = image.size
            pixels = array('f', [0]) * (width * height * 4)
            image.pixels.foreach_get(pixels)
        finally:
            bpy.data.images.remove(image)
        color = bpy.context.preferences.themes[0].view_3d.object_active
        chords = addon.overlay.lines[0xebdbb2]
        spacing = addon.overlay.frame[5]['spacing']
        counts = []
        for item in addon.overlay.frame[4]:
            if item['travel'] is None:
                continue
            start, end = item['travel']
            hits = 0
            for fraction in (.2, .35, .5, .65, .8):
                i = int((start + (end - start) * fraction) / spacing)
                p = Vector(struct.unpack_from('=3f', chords, i * 24))
                q = location_3d_to_region_2d(region, view, p)
                x, y = round(region.x + q.x), round(region.y + q.y)
                hits += any(all(abs(pixels[4 * (py * width + px) + c] - color[c]) < .07 for c in range(3))
                            for px in range(x - 3, x + 4) for py in range(y - 3, y + 4))
            counts.append(hits)
        assert all((hits >= 4 if i == expected else hits == 0) for i, hits in enumerate(counts)), (label, counts)
        state[label]['highlight_samples'] = counts

    def dialog(index):
        event('MOUSEMOVE', tx, ty)
        yield lambda: True
        with bpy.context.temp_override(window=window, area=area, region=region):
            assert bpy.ops.kexedit.select_transition(index=index, revision=addon.overlay.frame[3]) == {'FINISHED'}
            assert addon.selected_transition() == (index, addon.overlay.frame[4][index])
            assert bpy.ops.kexedit.edit_target('INVOKE_DEFAULT') == {'RUNNING_MODAL'}
        yield lambda: True

    def type_target():
        event('MOUSEMOVE', fx, fy)
        yield lambda: True
        event('LEFTMOUSE', fx, fy)
        yield lambda: True
        event('A', fx, fy, ctrl=True)
        for key, char in zip(('THREE', 'PERIOD', 'TWO', 'FIVE'), '3.25'):
            window.event_simulate(type=key, value='PRESS', unicode=char, x=fx, y=fy)
            window.event_simulate(type=key, value='RELEASE', x=fx, y=fy)
        event('RET', fx, fy)
        yield lambda: True

    yield from dialog(0)
    event('RET', tx, ty)  # Confirm the float32 display without rewriting f64.
    yield lambda: True
    assert revision() == anchored_revision and addon.undo_step() == anchored_step

    selected_overlay = addon.overlay
    yield from capture('pullout-before-selection')
    selection_pixels('pullout-before-selection', 0)
    event('MOUSEMOVE', tx, ty)
    yield lambda: True
    with bpy.context.temp_override(window=window, area=area, region=region):
        bpy.ops.wm.call_menu(name='KEXEDIT_MT_transitions')
    yield from capture('pullout-menu')
    mx, my = tx - round(40 * scale), ty - round(20 * scale)
    event('MOUSEMOVE', mx, my)
    yield lambda: True
    event('LEFTMOUSE', mx, my)
    yield lambda: addon.selected_transition()[0] == 1
    yield from capture('pullout-selected')
    selection_pixels('pullout-selected', 1)
    assert state['pullout-before-selection']['view'] == pose() and revision() == anchored_revision
    assert addon.overlay is selected_overlay, 'Selection replaced the published solve'

    # Hit the actual Edit Target button in the factory sidebar before driving
    # the remaining dialogs from a consistent cursor position.
    bx = sidebar.x + sidebar.width // 2
    by = sidebar.y + sidebar.height - round(266 * scale)
    event('MOUSEMOVE', bx, by)
    yield lambda: True
    event('LEFTMOUSE', bx, by)
    yield from capture('pullout-sidebar-dialog')
    event('ESC', bx, by)
    yield lambda: True

    yield from dialog(1)
    yield from capture('pullout-dialog')
    yield from type_target()
    yield from capture('pullout-draft')
    event('ESC', fx, fy)
    yield lambda: True
    assert revision() == anchored_revision and addon.undo_step() == anchored_step
    assert addon.overlay.lines == anchored_lines and ride.read_bytes() == anchored
    yield from capture('pullout-cancel')

    expected = json.loads(anchored)
    expected['transitions'][1]['to'] = 3.25
    yield from dialog(1)
    yield from type_target()
    event('RET', fx, fy)
    yield lambda: live() and json.loads(ride.read_bytes())['transitions'][1]['to'] == 3.25
    assert addon.overlay.lines != anchored_lines
    committed = ride.read_bytes()
    readback = subprocess.check_output([cli, 'get', ride])
    assert json.loads(readback) == expected, 'Target edit changed an unrelated parameter'
    (evidence / 'pullout-cli-readback.json').write_bytes(readback)
    yield from capture('pullout-saved')

    event('Z', tx, ty, ctrl=True)
    yield lambda: live() and ride.read_bytes() == anchored
    assert addon.overlay.lines == anchored_lines
    yield from capture('pullout-undo')
    event('Z', tx, ty, ctrl=True)
    yield lambda: live() and file_pose()[0] == [0, 0, 0]
    assert addon.overlay.lines == first
    event('Z', tx, ty, ctrl=True, shift=True)
    yield lambda: live() and ride.read_bytes() == anchored
    event('Z', tx, ty, ctrl=True, shift=True)
    yield lambda: live() and ride.read_bytes() == committed
    yield from capture('pullout-redo')
    event('Z', tx, ty, ctrl=True)
    yield lambda: live() and ride.read_bytes() == anchored

    event('MOUSEMOVE')
    yield lambda: True

    # Trackball rotation uses both unconstrained screen axes.
    original_rotation = file_pose()[1]
    event('R')
    yield native_active
    event('R')
    event('MOUSEMOVE', ax + 65, ay + 110)
    yield lambda: abs(addon.anchor.object().rotation_quaternion.angle) > .05
    event('RET', ax + 65, ay + 110)
    yield lambda: live() and file_pose()[1] != original_rotation
    assert sum(abs(x) > .01 for x in file_pose()[1][:3]) >= 2, file_pose()
    assert abs(endpoint_radius() - translated_radius) > .01, 'Rotation only rigidly placed the solved path'
    yield from capture('anchor-rotated')

    event('Z', ctrl=True)
    yield lambda: live() and file_pose() == (grab_position, original_rotation)
    event('Z', ctrl=True)
    yield lambda: live() and file_pose() == ([0, 0, 0], original_rotation)
    assert addon.overlay.lines == first
    bpy.data.objects['Cube'].hide_set(False)
    outliner_region = next(r for r in outliner.regions if r.type == 'WINDOW')
    with bpy.context.temp_override(window=window, area=outliner, region=outliner_region):
        assert bpy.ops.outliner.show_active() == {'FINISHED'}
    yield from capture('anchor-outliner')
    # Factory-startup View Layer tree: Scene Collection, Collection, the
    # three startup objects, then the unparented Empty at the scene root.
    anchor = addon.anchor.object()
    anchor.select_set(False)
    scale = bpy.context.preferences.system.ui_scale
    out_x = outliner_region.x + round(105 * scale)
    out_y = outliner_region.y + outliner_region.height - round(110 * scale)
    event('MOUSEMOVE', out_x, out_y)
    event('LEFTMOUSE', out_x, out_y)
    yield lambda: bpy.context.view_layer.objects.active == anchor and anchor.select_get()

    view.view_location.x += .5
    view.view_distance *= 1.07
    user_pose = pose()
    initial = subprocess.check_output([cli, 'get', ride])
    yaw = json.loads(initial)['initialLanes']['yaw']['value']
    operation = json.dumps([dict(p=['initialLanes', 'yaw', 'value'], od=yaw, oi=yaw + .25)])
    inverse = evidence / 'inverse.json'
    with inverse.open('wb') as output:
        subprocess.run([cli, 'apply', ride, operation], stdout=output, check=True)
    changed = ride.read_bytes()
    yield lambda: live() and addon.overlay.lines != first
    assert pose() == user_pose and ride.read_bytes() == changed
    yield from capture('02-change')

    subprocess.run([cli, 'undo', ride, '--ops-file', inverse], stdout=subprocess.DEVNULL, check=True)
    assert subprocess.check_output([cli, 'get', ride]) == initial
    yield lambda: live() and addon.overlay.lines == first
    assert pose() == user_pose
    yield from capture('03-undo')

    # An external pose edit supersedes native history; Ctrl-Z must not echo
    # an old Blender snapshot back over the file.
    event('MOUSEMOVE')
    event('G')
    yield native_active
    event('MOUSEMOVE', ax + 50, ay + 65)
    yield lambda: addon.anchor.object().location.length > .1
    event('RET', ax + 50, ay + 65)
    yield lambda: live() and file_pose()[0] != [0, 0, 0]
    authored = file_pose()[0]

    def external_position(old, new):
        subprocess.run([cli, 'apply', ride, json.dumps([dict(p=['initial', 'position'], od=old, oi=new)])],
                       stdout=subprocess.DEVNULL, check=True)

    external_position(authored, [1, 2, 3])
    external_position([1, 2, 3], authored)
    reauthored = revision()
    followed = addon.watch
    event('Z', ctrl=True)
    yield lambda: live() and addon.watch is not followed
    assert file_pose()[0] == authored and revision() == reauthored

    # Follow a different external pose and ignore an unrelated Blender step's
    # older snapshot. Then undo two new native grabs back to the followed pose.
    external_position(authored, [4, 5, 6])
    external = revision()
    yield lambda: live() and tuple(addon.anchor.object().location) == (4, -6, 5)
    followed = addon.watch
    event('Z', ctrl=True)
    yield lambda: live() and addon.watch is not followed
    assert tuple(addon.anchor.object().location) == (4, -6, 5) and revision() == external

    # Queue two confirmed native edits before any watcher timer can consume them.
    def grab_twice():
        event('MOUSEMOVE')
        event('G')
        event('MOUSEMOVE', ax + 35, ay + 50)
        event('RET', ax + 35, ay + 50)
        event('G', ax + 35, ay + 50)
        event('MOUSEMOVE', ax + 80, ay + 85)
        event('RET', ax + 80, ay + 85)

    grab_twice()
    yield lambda: live() and file_pose()[0] != [4, 5, 6]
    last_pose = file_pose()
    event('Z', ax + 80, ay + 85, ctrl=True)
    yield lambda: live() and file_pose() != last_pose
    middle_pose = file_pose()
    assert middle_pose[0] != [4, 5, 6], 'Two confirmed grabs were saved as one edit'
    event('Z', ax + 80, ay + 85, ctrl=True)
    yield lambda: live() and file_pose()[0] == [4, 5, 6]
    event('Z', ax + 80, ay + 85, ctrl=True, shift=True)
    yield lambda: live() and file_pose() == middle_pose

    # Force a cooperating CLI client between the queued writes, with the same
    # final values as the first write. The second must compare its revision.
    write = addon.anchor.write
    intervening = []

    def interleave(*args, **kwargs):
        write(*args, **kwargs)
        if not intervening:
            authored = file_pose()[0]
            external_position(authored, [1, 2, 3])
            external_position([1, 2, 3], authored)
            intervening.append(revision())

    addon.anchor.write = interleave
    try:
        grab_twice()
        yield lambda: live() and bool(intervening)
        assert 'saved again' in (addon.anchor.error or '') and revision() == intervening[0]
    finally:
        addon.anchor.write = write

    yield from dialog(1)
    yield from type_target()
    event('RET', fx, fy)
    yield lambda: live() and json.loads(ride.read_bytes())['transitions'][1]['to'] == 3.25
    saved = ride.read_bytes()
    yield from dialog(0)
    yield from type_target()
    replace(saved)  # Same values, different revision, while the dialog is open.
    replacement = revision()
    yield lambda: live() and addon.anchor.observed_revision != addon.anchor.revision
    event('RET', fx, fy)
    yield lambda: live() and 'saved again' in (addon.anchor.error or '')
    assert revision() == replacement and ride.read_bytes() == saved
    yield from capture('pullout-stale')

    # Dismiss Blender's error report, then try the last saved target's undo.
    assert addon.anchor.done[-1][1] == 1
    event('ESC', fx, fy)
    yield lambda: True
    followed = addon.watch
    event('MOUSEMOVE', tx, ty)
    yield lambda: True
    event('Z', tx, ty, ctrl=True)
    yield lambda: live() and addon.watch is not followed
    assert not addon.anchor.done and not addon.anchor.undone
    assert 'saved again' in addon.anchor.error and revision() == replacement and ride.read_bytes() == saved
    yield from capture('pullout-stale-undo')

    replace(b'{"kex":2}')
    yield lambda: addon.watch_status.startswith('ride document kex:') and addon.overlay is None
    yield from capture('04-invalid')
    replace(original)
    yield lambda: live() and addon.overlay.lines == first
    assert pose() == user_pose
    yield from capture('05-recovered')

    space.overlay.show_overlays = False
    yield from capture('06-overlays-off')
    assert live(), 'Hiding overlays cleared the loaded path'
    space.overlay.show_overlays = True
    with bpy.context.temp_override(window=window, area=area, region=region):
        assert bpy.ops.kexedit.frame_path() == {'FINISHED'}
    assert pose() != user_pose
    yield from capture('07-manual-fit')
    with bpy.context.temp_override(window=window, area=area, region=region):
        assert bpy.ops.kexedit.clear_path() == {'FINISHED'}
        assert not bpy.ops.kexedit.frame_path.poll()
    assert addon.watch is None and not bpy.app.timers.is_registered(addon.poll_watch)
    assert (camera.matrix_world, camera.data.lens) == camera_state and ride.read_bytes() == original
    yield from capture('08-clear')

    def coverage():
        projected = [location_3d_to_region_2d(region, view, Vector(point))
                     for points in addon.overlay.lines.values() for point in struct.iter_unpack('=3f', points)]
        return sum(p is not None and 0 < p.x < region.width and 0 < p.y < region.height for p in projected), len(projected)

    cube = bpy.data.objects['Cube']
    cursor = bpy.context.scene.cursor
    far = (10000, 20000, 30000)
    cube.location = cursor.location = far
    for lock in ('object', 'cursor'):
        if lock == 'object':
            space.lock_object = cube
        else:
            space.lock_cursor = True
        yield lambda: True
        locked_pose = pose()
        clips = space.clip_start, space.clip_end
        with bpy.context.temp_override(window=window, area=area, region=region):
            assert bpy.ops.kexedit.open_path(filepath=str(ride)) == {'FINISHED'}
        yield live
        yield from capture(f'lock-{lock}')
        locked_coverage = coverage()
        with bpy.context.temp_override(window=window, area=area, region=region):
            result = bpy.ops.kexedit.frame_path()
        assert result == {'CANCELLED'}, f'{lock} Fit returned {result} with coverage {locked_coverage}'
        assert pose() == locked_pose and (space.clip_start, space.clip_end) == clips, f'{lock} view mutated'
        assert (space.lock_object == cube) if lock == 'object' else space.lock_cursor
        assert locked_coverage[0] == 0, locked_coverage
        space.lock_object = None
        space.lock_cursor = False
        with bpy.context.temp_override(window=window, area=area, region=region):
            assert bpy.ops.kexedit.frame_path() == {'FINISHED'}
        yield from capture(f'unlock-{lock}-fit')
        inside, total = coverage()
        assert inside == total, (lock, inside, total)
        state[f'lock-{lock}']['coverage'] = locked_coverage
        state[f'unlock-{lock}-fit']['coverage'] = [inside, total]

    # Follow a physical refusal inside the first interval. The selected
    # portion stops at the prefix endpoint; the later interval is not drawn.
    partial = json.loads(original)
    partial['initial']['speed'] = 6
    partial['constants'].update(g=10, friction=.1)
    partial['initialLanes']['pitch']['value'] = 1
    for item in partial['transitions']:
        item.update(to=1, shape={'id': 'bezier', 'params': [1, 1]})
    partial['transitions'][0]['start'] = 35
    replace(json.dumps(partial).encode())
    with bpy.context.temp_override(window=window, area=area, region=region):
        assert bpy.ops.kexedit.open_path(filepath=str(ride)) == {'FINISHED'}
    yield live
    clips = addon.overlay.frame[4]
    assert addon.overlay.status.startswith('unsatisfiable at tick '), addon.overlay.status
    assert 0 < clips[0]['travel'][0] < clips[0]['travel'][1] == addon.overlay.frame[5]['length']
    assert clips[1]['travel'] is None
    yield from capture('selection-partial')
    selection_pixels('selection-partial', 0)
    with bpy.context.temp_override(window=window, area=area, region=region):
        assert bpy.ops.kexedit.select_transition(index=1, revision=addon.overlay.frame[3]) == {'FINISHED'}
    assert addon.overlay.selection is None
    yield from capture('selection-unsolved')
    selection_pixels('selection-unsolved', None)
    assert state['selection-partial']['view'] == pose()

    # A large path should span multiple upload slices, yielding to other timers.
    large = json.loads(original)
    large.update(length=100_000, transitions=[dict(lane='pitch', quantity='normalG', start=0, end=100_000,
                                                   to=1, shape={'id': 'bezier', 'params': [1, 1]})])
    large['initialLanes']['pitch']['value'] = 1
    replace(json.dumps(large).encode())
    with bpy.context.temp_override(window=window, area=area, region=region):
        assert bpy.ops.kexedit.open_path(filepath=str(ride)) == {'FINISHED'}
    slices, selection_slices, draws = set(), set(), []
    samples = [monotonic()]
    draw_overlay = addon.Overlay.draw

    def record_draw(overlay):
        before = len(overlay.batches) + len(overlay.selection_batches)
        draw_overlay(overlay)
        slices.add(len(overlay.batches))
        selection_slices.add(len(overlay.selection_batches))
        draws.append(len(overlay.batches) + len(overlay.selection_batches) - before)

    def large_ready():
        samples.append(monotonic())
        return live()

    addon.Overlay.draw = record_draw
    try:
        yield large_ready
    finally:
        addon.Overlay.draw = draw_overlay
    assert addon.overlay.status == 'complete at tick 100000'
    assert any(0 < count < len(addon.overlay.batches) for count in slices), 'No intermediate upload observed'
    assert any(0 < count < len(addon.overlay.selection_batches) for count in selection_slices), 'No selection upload slices observed'
    assert max(draws) <= 3, 'Upload budget exceeded'
    yield from capture('09-large')
    state['09-large']['observed_batch_counts'] = sorted(slices)
    state['09-large']['observed_selection_batch_counts'] = sorted(selection_slices)
    state['09-large']['max_sample_gap_seconds'] = max(b - a for a, b in zip(samples, samples[1:]))
    (evidence / 'state.json').write_text(json.dumps(state, indent=2))
    with bpy.context.temp_override(window=window, area=area, region=region):
        assert bpy.ops.kexedit.clear_path() == {'FINISHED'}


steps = scenario()
ready = lambda: True
deadline = monotonic() + 20


def tick():
    global ready, deadline
    try:
        if ready():
            ready = next(steps)
            deadline = monotonic() + 20
        assert monotonic() < deadline, f'Viewport interaction timed out at line {steps.gi_frame.f_lineno}'
        return .02
    except StopIteration:
        (evidence / 'passed').touch()
    except Exception:
        failure = traceback.format_exc()
        print(failure, file=sys.stderr, flush=True)
        (evidence / 'failure.txt').write_text(failure)
    bpy.ops.wm.quit_blender()
    return None


bpy.app.timers.register(tick, first_interval=.5)
