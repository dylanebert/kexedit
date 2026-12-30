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
          preview  Replay a v5 structural edit without saving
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

## Preview a structural edit

Preview reads one v5 snapshot and replays both versions locally. The affected
step window includes holds and downstream transitions whose incoming value
changes. Exit errors compare the heartline position, shortest rotation angle
and speed at the window's end tick. Suffix maxima use the shared solved ticks
from that exit through the last tick retained by both replays. Check both
verdicts: low errors on a shared prefix say nothing about an unsolved tail.

```console
$ kexedit preview --help
Usage: kexedit preview <ride> <edit> [--ops-out <new-file>]
       kexedit preview --target <socket> <edit> [--ops-out <new-file>]

Edits (ticks are nonnegative integers at 100 Hz):
  split <lane> <tick>                    Split inside a cubic transition.
  smooth <lane> <tick>                   Match slopes at a touching cubic join.
  zero-lateral <start> <end>             Remove a Lateral excursion between zeros.
  merge-normal <start> <peak-tick> <g>    Replace two Normal rises with one.

Lanes: pitch, yaw, roll, speed. Merge starts at the first rise's start tick.
Preview replays one v5 snapshot and its proposal without changing the ride.
Read the replay verdicts and the position, rotation and speed errors before applying.
--ops-out creates a new ops file only for a complete proposal. Apply it with
apply --ops-file; a change anywhere in the authored ride since preview refuses it.

Example: kexedit preview drop.kex split pitch 160 --ops-out split.json
```

```console
$ kexedit preview drop.kex split pitch 160 --ops-out split.json
Affected lane: pitch (normalG)
Affected steps: [0, 325)
Original transitions:
  [0, 325) to -0.2497659112738484 bezier [2.1056031633421624, -1.4692829768566478]
Proposal transitions:
  [0, 160) to 0.28444062940381504 bezier [1.2502189760566274, 0.8048972487170607]
  [160, 325) to -0.2497659112738484 bezier [-0.2522802592629695, -0.8689053445697311]
Original replay:
Verdict: complete
Ticks: 650 of 650
Proposal replay:
Verdict: complete
Ticks: 650 of 650
Exit error at tick 325: 0 m, 0 rad, 0 m/s
Suffix max error at ticks 325..=650: 0 m, 0 rad, 0 m/s
Operations written: split.json
```

A replay refusal or evaluation error appears in the preview report (exit 0).
If the proposal did not complete, preview writes no ops. Invalid operands or
selections and output errors go to stderr (exit 1). An existing output path
is never replaced.

To accept the proposal, run `kexedit apply drop.kex --ops-file split.json > split-inverse.json`.
Undo with `kexedit undo drop.kex --ops-file split-inverse.json`.
For a hosted ride, substitute `--target ride.sock` for the ride path in preview
and apply; hosted undo takes only `--target ride.sock`.

## Apply operations

```console
$ kexedit apply --help
Usage: kexedit apply <ride> <ops> | kexedit apply --target <socket> <ops>

Edit a v5 ride in place and print inverse operations as JSON.
Use --ops-file <file> instead of inline JSON. A live host keeps its own undo history.

Pass a nonempty JSON list of ops on the ride, not the file revision.
Each op has a path "p" of member names and list indices, and one change:
  "od" + "oi" replace a member; "oi" adds an absent member; "od" removes one.
  "li" inserts a list item at an index; "ld" removes one.
A mismatched "od" or "ld" refuses the whole edit.
Preview exports one guarded root replacement (path []).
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
