"""Linux release reader builds in disposable copies, never modify the checkout."""
import os
from pathlib import Path
import subprocess as sp
import sys
import time

out = Path('.artifacts/r22').resolve()
mode = sys.argv[1]
viewer = mode.startswith('view')
root = out / mode
root.mkdir(parents=True)
sp.run(['git', 'archive', 'fbaf7bc', 'src', 'scripts/build-view-wasm.sh', 'scripts/view-rustc.sh'], stdout=(root / 'src.tar').open('wb'), check=True)
sp.run(['tar', 'xf', 'src.tar'], cwd=root, check=True)
os.chdir(root / 'src')


def replace(file, old, new):
    p = Path(file)
    text = p.read_text()
    assert text.count(old) == 1, old
    p.write_text(text.replace(old, new))


def build(lang):
    cmd = (['cargo', 'rustc', '--locked', '--offline', '--release', '--manifest-path',
            'authoring/rust/Cargo.toml', '--target-dir', str(root / 'r'), '--features',
            'ffi', '--lib', '--crate-type', 'cdylib'] if lang == 'rust' else
           ['blood', 'build', 'native', '--release', '--emit', 'cdylib', '-o', str(root / 'b.so')])
    if viewer:
        cmd = ['bash', '../scripts/build-view-wasm.sh']
    start = time.perf_counter()
    sp.run(cmd, env=dict(os.environ, XDG_CACHE_HOME=str(root / 'cache'),
                         KEXEDIT_VIEW=lang, CARGO_NET_OFFLINE='true'), check=True)
    print(mode, lang, round(time.perf_counter() - start, 3), flush=True)


if mode == 'stages':
    # Single-threaded Linux process CPU microseconds. Return marks on the same handle.
    motion = 'trajectory/kernel/motion.rs'
    replace(motion, '    let prefix = evaluate_prefix(source)?;', '''    START.store(unsafe { clock() }, Relaxed);
    let prefix = evaluate_prefix(source)?;
    END.store(unsafe { clock() }, Relaxed);''')
    with open(motion, 'a') as f:
        f.write('''
use std::sync::atomic::{AtomicI64, Ordering::Relaxed};
unsafe extern "C" { pub fn clock() -> i64; }
pub static START: AtomicI64 = AtomicI64::new(0);
pub static END: AtomicI64 = AtomicI64::new(0);
''')
    ffi = 'authoring/rust/src/ffi.rs'
    replace(ffi, '    let (text, warning)', '''    use kexedit_trajectory_kernel::motion::{clock, START, END};
    use std::sync::atomic::Ordering::Relaxed;
    let a = unsafe { clock() };
    let (text, warning)''')
    replace(ffi, '    let solved = saved.solve()?;', '''    let b = unsafe { clock() };
    let solved = saved.solve()?;
    let marks = [a, b, START.load(Relaxed), END.load(Relaxed), unsafe { clock() }];''')
    replace(ffi, 'metadata: json!({"warning"', 'metadata: json!({"marks":marks,"warning"')
    replace('authoring/saved/ride.blood', 'fn details(', 'pub fn details(')
    replace('authoring/native/package.blood', '"malloc"', '"clock", "malloc"')
    meta = 'authoring/native/metadata.blood'
    replace(meta, 'fn publish(input:', '''extern service Timer { fn now() -> i64 = "clock" }
fn stamp() -> i64 needs { Timer } { Timer.now() }
fn publish(input:''')
    replace(meta, '-> (str,Option<kinematics.Path>) {', '-> (str,Option<kinematics.Path>) needs { Timer } {')
    replace('authoring/native/lib.blood', 'let (text,path) = publish(input)',
            'let (text,path) = provide { Timer } { publish(input) }')
    replace(meta, '        let (text,warning)', '        let a = stamp()\n        let (text,warning)')
    replace(meta, '        let prefix = saved.solve_ride(ride)?', '''        let b = stamp()
        let (length,s) = saved.details(ride)
        let intents = saved.resolve(ride)?
        let c = stamp()
        let prefix = kinematics.evaluate_prefix(length.to_f64(),s.initial,intents,100.0,s.constants)?
        let d = stamp()''')
    replace(meta, '        let (reason,why)', '        let e = stamp()\n        let (reason,why)')
    replace(meta, r'{\"warning\"', r'{\"marks\":[$a,$b,$c,$d,$e],\"warning\"')
    for lang in ['blood', 'rust']:
        build(lang)
else:
    order = ['rust', 'blood'] if int(mode.removeprefix('view')) % 2 else ['blood', 'rust']
    for lang in order:
        build(lang)
    for lang in reversed(order):
        # Same changed input to the march; do not use these binaries for timings.
        if lang == 'rust':
            replace('authoring/rust/src/ride.rs', 'SAVED_RIDE_RATE: f64 = 100.0;', 'SAVED_RIDE_RATE: f64 = 101.0;')
        else:
            replace('authoring/saved/ride.blood', 'intents,100.0,s.constants', 'intents,101.0,s.constants')
        build(lang)
