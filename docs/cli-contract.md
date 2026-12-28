# CLI contract examples

The process check runs these examples against the native CLI. Changing a
prompt or its output changes the contract.

On Unix, `bash checks.sh run native-cli` builds the native CLI and runs
its Rust tests and release process contract. To check an existing binary:

```bash
timeout 30s bun tests/cli-contract.ts native -- /absolute/path/to/kexedit
```

Supply an executable and any fixed arguments after `--`, not a shell command.
The check runs headlessly from a temporary working directory, so use absolute
paths for executables or arguments that name local files (or an executable on
`PATH`). Put `--probe` before `--` for the exact sample and boundary controls
and rejection of `--json`. Use `--files` for file operations
without starting a Unix socket host.

Copy `src/authoring/first-drop.kex` to `drop.kex` and `live.kex` in a scratch
directory and run the examples there. Start `kexedit host live.kex --target ride.sock`
in another shell before the first live example. End with
`kexedit stop --target ride.sock`.

Help and results go to stdout. An unknown command or refused edit prints a
stderr diagnostic and exits 1. A physical refusal goes to stdout and exits 0;
a solve evaluation error goes to stderr and exits 2.

Native inspection prints the same text to a terminal or a pipe, for a file or
live target. `sample` starts with the input step number and gives each lane's
quantity, value and unit, or `free`. It does not solve: step N starts at tick N,
ends at N+1 (10 ms later), and exists for `0 <= N < length`, even in an unsolved
tail. V5 shapes are evaluated at the step midpoint.

`solve`, `trace` and `observe` start with the solve verdict (`complete`, `stalled` or
`unsatisfiable`). `Ticks: end of length` gives the last solved tick and authored
length. Extrema give the minimum and maximum with their tick indices (`@N`).
Numbers round-trip, including `-0`, and may use decimal exponents.

The endpoint is the last good row, even after a refusal. Position and omega
are in x, y, z order; rotation is a unit quaternion in x, y, z, w order.
Omega gives pitch, yaw and roll rates about local +X, +Y and −Z. Acceleration
is signed along local forward (−Z). For a force refusal, `Need` states the
required comparison and `Have` reports the rejected value. An energy refusal
reports the speed check without a direction-independent inequality.
`observe` reports the requested boundary and offset even without a reading.
At zero offset, tick N reads the reference heart's state at the end of the
incoming step N−1, not step N's prescription. Tick 0 uses the initial state
and the first step's motion when one was solved; an immediate refusal has no
reading. The last solved boundary can be read even if there is no next input
step. `get`, `apply` and `undo` still print JSON. TypeScript readers can
use [the inspection parser](../scripts/native-inspection.ts) for `solve`,
`sample` and `observe`.

For `trace`, read the verdict and extent first, then pass the header (the
line starting with `tick,`) and all following lines to a CSV reader. Tick N
is N/100 seconds from the start. Positions, quaternion components and
signed speed round-trip to the packed motion rows; loads use the same
calculation as zero-offset `observe`. The table retains repeated positions
and the initial pose and speed even on immediate refusal. Empty load fields
mean no accepted step at tick 0, not zero load. Trace does not build a spatial
path or apply the host's view offset. A nonfinite load fails the whole trace:
stdout stays empty, and stderr identifies the load and tick (exit 1).

```console
$ kexedit --help
Usage: kexedit <command> [arguments]

Inspect   solve    Evaluate motion and summarize the ride
          trace    Print pose, speed and loads for every solved tick
          sample   Read an authored input step
          observe  Read speed, forces and roll rate at a solved tick

Document  get      Print the ride as .kex JSON
          distance-preview  Plan a distance-constrained motion edit
          apply    Apply edits and print inverse operations
          undo     Reverse edits and print the restored ride

Session   host     Serve a ride locally
          stop     Stop a live host
          capture  Save a framed view as a PNG

Author unpowered coasts as free motion. Compare measured speeds with trace
or observe. For mixed v6 rides, use free regions without values on coasts
and speedMps only for drives, holds and braking.

solve, trace, sample and observe print full-precision text.
Run kexedit <command> --help for examples.
```

```console
$ kexedit slove
Unknown command 'slove'. Did you mean 'solve'?
```

```console
$ kexedit solve --help
Usage: kexedit solve <ride>
       kexedit solve --target <socket>

Show the verdict, last solved pose and extrema. Physical refusals exit 0.

Example: kexedit solve drop.kex
```

```console
$ kexedit solve drop.kex
Verdict: complete
Ticks: 650 of 650
Signed distance [m]: 159.58270263671875
Height [m]: min -91.7587890625 @595 max 0 @0
Speed [m/s]: min 6.699999809265137 @0 max 42.95576095581055 @595
Normal [g]: min -0.5173187853334096 @276 max 4.597305746610901 @579
Lateral [g]: min 0 @0 max 0 @0
Position [m]: 0 -86.9980239868164 -105.8514633178711
Rotation [xyzw]: 0.19884876906871796 0 0 0.9800301790237427
Omega [rad/s]: 0.6182672381401062 0 0
End speed [m/s]: 41.85440444946289
End acceleration [m/s²]: -3.7955503463745117
```

```console
$ kexedit trace --help
Usage: kexedit trace <ride>
       kexedit trace --target <socket>

Print the verdict and tick extent, then CSV from tick 0 through the last
solved tick, including stationary ticks. Time is tick / 100 seconds.
Pose is the reference heart position in meters and quaternion in xyzw order.
Speed is signed in m/s; loads are in units of the ride's gravity.
Loads use the incoming step at each arrival, or the first accepted step at
tick 0. If no step was accepted, the initial row has empty load fields.
Physical refusals exit 0; check the verdict before using the trace.

Example: kexedit trace drop.kex > trace.txt
```

```console
$ kexedit sample --help
Usage: kexedit sample <ride> <step>
       kexedit sample --target <socket> <step>

Read all four authored lanes without solving, even in an unsolved tail.
Step N runs from tick N to N+1 (10 ms); 0 <= N < length.
V5 shapes are evaluated at the step midpoint.

Example: kexedit sample drop.kex 324
```

```console
$ kexedit sample drop.kex 324
Input step: 324 (starts at tick 324)
Pitch: normalG -0.2553604450872734 g
Yaw: lateralG 0 g
Roll: rollRadPerSecond 0 rad/s
Speed: free
```

```console
$ kexedit observe --help
Usage: kexedit observe <ride> <tick> [--offset <meters>]
       kexedit observe --target <socket> <tick> [--offset <meters>]

Read speed, forces and roll rate, including at the last solved tick.
At zero offset, tick N uses the state and rates at the end of step N-1.
Tick 0 uses the initial state and first step's rates, if available.

--offset moves the reading along the path in meters (positive ahead).
Speed and forward acceleration stay at the requested tick. Loads use the
station's orientation. Angular rates, including the reported roll rate, are
scaled by tick speed / station speed. Nonzero offsets require forward travel
and a moving station on the solved path.
The default is zero for a file or the host's configured offset.

Example: kexedit observe drop.kex 325
```

Step 324 requests about −0.25536 g. The solver uses the starting speed and
orientation to choose the pitch rate, then holds that rate for 10 ms. At tick
325, the speed and orientation have changed, so the same rate gives about
−0.25922 g. Even at zero offset, the end load need not equal the input.

An offset changes the position on the train, not the time. For example, if
the train is moving at 6 m/s and a station was traversed at 9 m/s with a
roll rate of 1 rad/s, the reported rate there is 2/3 rad/s. Longitudinal g
can change with the slope even though forward acceleration stays the same.

`--offset` accepts signed decimals and unsigned binary, octal or hexadecimal integers (`0b`, `0o`, `0x`). Round
once to the nearest binary64 value, ties to even. Reject nonfinite results.
For large integers this can differ from Bun 1.4.5, even on whether a value
overflows.

```console
$ kexedit observe --target ride.sock 325
Verdict: complete
Ticks: 650 of 650
Observation: realized
Observation tick: 325
Offset [m]: 0
Normal [g]: -0.25922087270271854
Lateral [g]: 0
Longitudinal [g]: -0.00021868705852265844
Roll rate [rad/s]: 0
Speed [m/s]: 23.770206451416016
```

```console
$ kexedit apply --help
Usage: kexedit apply <ride> <ops> | kexedit apply --target <socket> <ops>

Edit a v5 ride in place and print inverse operations as JSON.
Use --ops-file <file> instead of inline JSON, or --plan-file <file> to apply
ops from distance-preview. If any ride input changes, preview again before
applying the plan. A live host keeps its own history.

Pass a nonempty JSON list of ops on the ride, not the file revision.
Each op has a path "p" of member names and list indices, and one change:
  "od" + "oi" replace a member; "oi" adds an absent member; "od" removes one.
  "li" inserts a list item at an index; "ld" removes one.
A mismatched "od" or "ld" refuses the whole edit.
For a v5 coast, set energy to {"kind":"free"} without a speed lane.
Keep explicit drives where equipment sets the speed.
A saved edit need not be feasible; check the verdict with solve or trace.

Appearance: optional "style" members "rail", "spine", "tie" take
three sRGB numbers in [0, 1]. Add the object if absent; delete an override
to restore its default. An invalid result refuses the whole edit.

Shapes:
bezier takes params [c1, c2], absolute cubic controls in the transition's units;
linear, smoothstep, sineInOut, quadIn, quadOut, smootherstep take params null.

Example: kexedit apply drop.kex --ops-file edit.json > inverse.json
```

Save the first JSON line below as `edit.json`. Apply writes the inverse to stdout;
redirect it to `inverse.json` for file undo.

```console
$ cat edit.json
[{"p":["initial","speed"],"od":6.7,"oi":0}]
$ kexedit apply drop.kex --ops-file edit.json > inverse.json
$ cat inverse.json
[{"p":["initial","speed"],"od":0,"oi":6.7}]
```

```console
$ kexedit apply drop.kex --ops-file edit.json
Edit refused at initial.speed (op 0): expected 6.7, found 0.
No changes written. The requested speed is already set.
```

The first edit saved a valid document, not a feasible motion. The rejected
retry left the speed at zero. Solving reports a physical refusal (exit 0):

```console
$ kexedit solve drop.kex
Verdict: unsatisfiable
Ticks: 0 of 650
Refusal tick: 0
Refusal lane: forces
Refusal quantity: speed magnitude
Need [m/s]: >= 5
Have [m/s]: 0
Signed distance [m]: 0
Height [m]: min 0 @0 max 0 @0
Speed [m/s]: min 0 @0 max 0 @0
Normal [g]: min 1 @0 max 1 @0
Lateral [g]: min 0 @0 max 0 @0
Position [m]: 0 0 0
Rotation [xyzw]: 0 0 0 1
Omega [rad/s]: 0 0 0
End speed [m/s]: 0
End acceleration [m/s²]: 0
```

```console
$ kexedit trace drop.kex
Verdict: unsatisfiable
Ticks: 0 of 650
Refusal tick: 0
Refusal lane: forces
Refusal quantity: speed magnitude
Need [m/s]: >= 5
Have [m/s]: 0
tick,time_s,x_m,y_m,z_m,qx,qy,qz,qw,speed_mps,normal_g,lateral_g,longitudinal_g
0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,1.0,0.0,,,
```

```console
$ kexedit observe drop.kex 0
Verdict: unsatisfiable
Ticks: 0 of 650
Refusal tick: 0
Refusal lane: forces
Refusal quantity: speed magnitude
Need [m/s]: >= 5
Have [m/s]: 0
Observation: unavailable
Observation tick: 0
Offset [m]: 0
```

```console
$ kexedit undo drop.kex --ops-file inverse.json > /dev/null
```

Run `kexedit solve drop.kex` again after undo to see the complete summary above.

Repeat the edit and undo on the separate hosted `live.kex` copy:

```console
$ kexedit apply --target ride.sock '[{"p":["initial","speed"],"od":6.7,"oi":0}]'
[{"p":["initial","speed"],"od":0,"oi":6.7}]
$ kexedit undo --target ride.sock > /dev/null
```

## Track appearance

On a v5 ride with no `style`, add the overrides together. `get` shows only
saved overrides, not the defaults. Each color is an opaque sRGB triple in
red, green, blue order. Rail and spine colors include their end caps;
tie color includes the end ties.

```console
$ kexedit apply drop.kex '[{"p":["style"],"oi":{"rail":[0.12,0.62,0.95],"spine":[0.9,0.26,0.07],"tie":[0.14,0.75,0.28]}}]'
[{"p":["style"],"od":{"rail":[0.12,0.62,0.95],"spine":[0.9,0.26,0.07],"tie":[0.14,0.75,0.28]}}]
$ kexedit apply --target ride.sock '[{"p":["style"],"oi":{"rail":[0.12,0.62,0.95],"spine":[0.9,0.26,0.07],"tie":[0.14,0.75,0.28]}}]'
[{"p":["style"],"od":{"rail":[0.12,0.62,0.95],"spine":[0.9,0.26,0.07],"tie":[0.14,0.75,0.28]}}]
```

To reset the rail alone, delete the saved value with
`[{"p":["style","rail"],"od":[0.12,0.62,0.95]}]`. Use the printed inverse
for file undo or `kexedit undo --target ride.sock` for hosted undo.

## Distance preview

These distance-preview examples use explicit drives because the command
requires them; do not add a drive just to fit measured speeds on a coast.

For a v5 driven force ride, select a tick scope with a level, unbanked
incoming frame and zero incoming lateral force. Keep normal force at 1 g
and roll rate at zero throughout the scope. For example, if `turn.kex` ends
at tick 62, preview a smoothstep from zero to 0.05 rad/m of yaw curvature
over 5 m of heartline travel within steps 5 through 61:

```bash
kexedit distance-preview turn.kex 5 62 5 0.05 > plan.json
kexedit apply turn.kex --plan-file plan.json > inverse.json
kexedit undo turn.kex --ops-file inverse.json
```

The preview does not write the ride. Its JSON reports the half-open `scope`
and `bake` tick ranges, `lengthM`, `endCurvatureRadPerM`, and
`durationChangeTicks` (zero). `ops` is the guarded timed edit. Apply uses
`ops`, not the preview summary. Use `--target SOCKET` in place of `turn.kex`
for host preview and apply; host undo needs no inverse file.

The bake replaces whole yaw transitions in the scope. It writes timed
`lateralG` transitions through the crossing tick, then holds the destination
force, not curvature. If that hold would change a yaw prescription outside
the scope, the edit is refused. Other lanes and ride duration stay fixed.
The saved ride contains no distance constraint. To preserve the profile
after changing speed, preview and apply the same request again. Applying
a stale preview fails without changing the ride.

For a pitch edit, replace the curvature argument with `--level-pitch`:

```bash
kexedit distance-preview grade.kex 0 40 2 --level-pitch > plan.json
```

This uses constant pitch curvature from the incoming grade to level over
2 m of **heartline** travel. Convert any rail distance before previewing.
Select whole pitch transitions in a driven v5 ride with an upright,
unbanked start. Set incoming `normalG` to the cosine of the pitch angle
for a straight approach. Keep lateral force and roll rate zero throughout
the scope. The preview reports `endPitchRad` (zero)
instead of `endCurvatureRadPerM`. Apply writes ordinary `normalG` transitions,
then holds 1 g. It refuses an incompatible unselected pitch prescription.

When the arc ends inside a tick, the bake turns by only the angle covered on
the arc. That tick uses one held rate, so its translation and load differ
from an exact arc followed by a straight within the same tick. The 1 g hold lasts until the next pitch transition.

For transport below the force policy's speed floor, use a driven v5 ride
with the three body-rate lanes (`pitchRadPerSecond`, `yawRadPerSecond`,
`rollRadPerSecond`). Do not mix force and rate lanes. For example, preview a
2 m yaw arc starting 1.25 m after tick 0, within steps 0 through 199:

```bash
kexedit distance-preview transport.kex 0 200 2 --rate yaw 1.25 -0.15 > plan.json
```

Use `pitch` or `yaw`, a nonnegative heartline offset from the scope start,
and signed body curvature in rad/m. The selected lane starts at zero, and
the other two rates must stay zero within the scope. The bake writes timed
rate transitions and holds. Within the scope, only steps overlapping the
arc turn. A step that crosses either boundary spreads the covered angle
over the whole step, approximating position and load. The preview reports
`axis`, `offsetM`, and `curvatureRadPerM`. After changing speed, preview
and apply again to preserve the arc.

Add `--taper <meters>` to ease from zero curvature at entry and back to
zero at exit. Each smoothstep takes that many heartline meters within the
arc (at most half its length). The requested curvature is the peak.
The total angle is `curvatureRadPerM * (lengthM - taperM)`. An omitted
`taperM` in the preview means zero.

In a driven v5 ride with all three body-rate lanes, an optional `speedMps`
speed seed and speed transitions supply timed target speeds. `energy.accel`
limits acceleration toward each target. Without the lane, `energy.target`
supplies the target at every tick. A distance bake uses realized heartline
travel under this drive, not the target speed.
