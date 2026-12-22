"""Run in isolated Blender with --enable-event-simulate and -- ARCHIVE CLI EVIDENCE_DIR."""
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
        return addon.overlay and addon.overlay.batches and addon.overlay.upload is None

    def capture(label):
        # Let the compositor receive the redraw before reading Blender's window pixels.
        area.tag_redraw()
        yield lambda: True
        with bpy.context.temp_override(window=window, area=area, region=region):
            assert bpy.ops.screen.screenshot(filepath=str(evidence / f'{label}.png')) == {'FINISHED'}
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
    other.type = 'VIEW_3D'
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

    # A large path should span multiple upload slices, yielding to other timers.
    large = json.loads(original)
    large.update(length=100_000, transitions=[])
    large['initialLanes']['pitch']['value'] = 1
    replace(json.dumps(large).encode())
    with bpy.context.temp_override(window=window, area=area, region=region):
        assert bpy.ops.kexedit.open_path(filepath=str(ride)) == {'FINISHED'}
    slices = set()
    samples = [monotonic()]
    draw_overlay = addon.Overlay.draw

    def record_draw(overlay):
        draw_overlay(overlay)
        slices.add(len(overlay.batches))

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
    yield from capture('09-large')
    state['09-large']['observed_batch_counts'] = sorted(slices)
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
        (evidence / 'failure.txt').write_text(traceback.format_exc())
    bpy.ops.wm.quit_blender()
    return None


bpy.app.timers.register(tick, first_interval=.5)
