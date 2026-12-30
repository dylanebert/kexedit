#!/usr/bin/env bash
set -euo pipefail

runner=$(realpath "${1:-checks.sh}")
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$tmp"
git init -q
git config user.name Checks
git config user.email checks@example.invalid
commit() {
    git add -A
    git -c commit.gpgsign=false commit -qm fixture
    git rev-parse HEAD
}
put() {
    if [[ $1 == */* ]]; then mkdir -p "${1%/*}"; fi
    printf '%s\n' "${2:-fixture}" > "$1"
}
expect() {
    local wanted=$1 actual
    local -a tiers
    shift
    actual=$(bash "$runner" plan "$@")
    read -ra tiers <<< "$actual"
    actual=${tiers[*]}
    if [[ $actual != "$wanted" ]]; then
        printf 'Expected [%s], got [%s] for %s\n' "$wanted" "$actual" "$*" >&2
        exit 1
    fi
}

put docs/notes.md
put tests/resolved-march/targets.check.ts
put src/authoring/rust/src/lib.rs
put oracle/rust-core/saved-ride.check.ts
base=$(commit)
full='selection release-benchmark kernel authoring-rust native-cli view-wasm application native-presentation gpu browser blender-package'
expect '' "$base" HEAD
put checks-plan.sh
selector=$(commit)
expect 'selection' "$base" "$selector"
# Exercise the documented entry point without running the selected tiers.
git branch fixture-base "$base"
git branch --set-upstream-to=fixture-base >/dev/null
put checks.sh 'case $1 in
    plan|plan-local) printf "%s %s\n" "$1" "${2:-no-base}" ;;
    run-local) shift; echo "$*" ;;
    *) exit 2 ;;
esac'
expect_base() {
    local wanted=$1 actual
    shift
    actual=$(bash "${runner%/*}/pre-land.sh" "$@")
    if [[ $actual != "$wanted" ]]; then
        echo "pre-land.sh ${1:-upstream}: expected merge base $wanted, got $actual" >&2
        exit 1
    fi
}
expect_base "plan-local $base"
expect_base "plan-local $selector" HEAD
expect_base 'plan no-base' --full
expect_base 'plan-local no-base' missing
rm checks.sh
expect "$full"
expect "$full" missing HEAD
presentation_hosts=presentation-windows
hosted_full="$full runtime-package native-windows $presentation_hosts blender-viewport"
expect "$hosted_full" --hosted
expect "$hosted_full" --hosted missing HEAD
expect "$hosted_full" --hosted "$base" missing
put docs/notes.md changed
put README.md
put oracle/rust-core/README.md
docs=$(commit)
expect '' "$selector" "$docs"
expect '' --hosted "$selector" "$docs"
[[ $(bash "$runner" plan --hosted "$selector" "$docs" | bash "$runner" ci-outputs) == $'plan=|\nneeds-bun=false' ]]
for bad in $'native-cli\nunknown\n' $'native-cli\n\n' $'unknown\n' $'native-cli|native-windows\n' \
    $'benchmark\n' $'native-cli native-cli\n' $'native-cli\r\n' ''; do
    if output=$(printf '%s' "$bad" | bash "$runner" ci-outputs 2> bad-plan); then
        printf 'Accepted malformed hosted plan: %q\n' "$bad" >&2
        exit 1
    fi
    [[ -z $output ]]
    grep -q 'Invalid hosted check' bad-plan
    rm bad-plan
done
put tests/resolved-march/targets.check.ts changed
kernel=$(commit)
expect 'kernel focus' "$docs" "$kernel"
put tests/editor.e2e.ts
interaction=$(commit)
expect 'browser' "$kernel" "$interaction"
expect "browser $presentation_hosts" --hosted "$kernel" "$interaction"
expect 'kernel focus browser' "$docs" "$interaction"
put benchmarks/rust-core/baseline.jsonl
put benchmarks/rust-core/notes/results.json
assets=$(commit)
expect '' "$interaction" "$assets"
put benchmarks/rust-core/check-release.sh 'echo release-workload-fixture'
put benchmarks/rust-core/release/src/main.rs
put benchmarks/rust-core/release/Cargo.toml
put benchmarks/rust-core/release.ts
put benchmarks/rust-core/generate.ts
release_bench=$(commit)
expect 'release-benchmark' "$assets" "$release_bench"
put benchmarks/rust-core/workloads.ts
workloads=$(commit)
expect 'release-benchmark' "$release_bench" "$workloads"
expect 'release-benchmark' --hosted "$release_bench" "$workloads"
[[ $(bash "$runner" plan --hosted "$release_bench" "$workloads" | bash "$runner" ci-outputs) == $'plan=|release-benchmark|\nneeds-bun=true' ]]
mkdir -p docs
git mv tests/resolved-march/targets.check.ts $'docs/old\nk ernel.md'
rename=$(commit)
expect 'kernel focus' "$workloads" "$rename"
git rm -q src/authoring/rust/src/lib.rs
deletion=$(commit)
expect 'authoring-rust native-cli view-wasm blender-package runtime-package' "$rename" "$deletion"
put oracle/rust-core/v6-motion-reference.jsonl
sampled=$(commit)
expect 'authoring-rust view-wasm' "$deletion" "$sampled"
put oracle/rust-core/v1-v4-motion-reference.jsonl
saved=$(commit)
expect 'authoring-rust view-wasm' "$sampled" "$saved"
put src/trajectory/kernel/execution.rs
native=$(commit)
expect 'kernel native-cli view-wasm blender-package runtime-package' "$saved" "$native"
expect 'kernel native-cli view-wasm blender-package runtime-package' --hosted "$saved" "$native"
put oracle/rust-core/execution-targets.check.ts
oracle_execution=$(commit)
expect 'kernel focus' "$native" "$oracle_execution"
expect 'kernel native-cli view-wasm focus blender-package runtime-package' "$saved" "$oracle_execution"
put src/trajectory/transport.test.ts
test=$(commit)
expect 'focus' "$oracle_execution" "$test"
put oracle/rust-core/edit-targets.check.ts
oracle=$(commit)
expect 'kernel authoring-rust focus' "$test" "$oracle"
put tests/native-documents.check.ts
native_documents=$(commit)
expect 'native-cli' "$oracle" "$native_documents"
expect 'native-cli native-windows' --hosted "$oracle" "$native_documents"
put tests/preload.ts
preload=$(commit)
expect 'kernel authoring-rust view-wasm application gpu' "$native_documents" "$preload"
put src/authoring/first-drop.kex
fixture=$(commit)
expect 'release-benchmark native-cli view-wasm application gpu browser blender-package' "$preload" "$fixture"
expect "release-benchmark native-cli view-wasm application gpu browser blender-package native-windows $presentation_hosts blender-viewport" --hosted "$preload" "$fixture"
put src/trajectory/fixtures.fixture.ts
trajectory_fixture=$(commit)
expect 'kernel application gpu browser' "$fixture" "$trajectory_fixture"
put src/trajectory/motion-types.ts
observe=$(commit)
expect 'kernel view-wasm application gpu browser' "$trajectory_fixture" "$observe"
put src/ride-selection.test.ts
train=$(commit)
expect 'application' "$observe" "$train"
put src/path/path.ts
path=$(commit)
expect 'kernel view-wasm application gpu browser runtime-package' "$train" "$path"
put tests/resolved-march/targets.check.ts
mixed=$(commit)
expect 'kernel view-wasm application gpu browser runtime-package' "$trajectory_fixture" "$mixed"
expect 'kernel view-wasm application gpu browser runtime-package' "$fixture" "$mixed"
put .github/workflows/other.yml
unknown=$(commit)
expect "$full" "$mixed" "$unknown"
expect "$hosted_full" --hosted "$mixed" "$unknown"
put tests/check-selection.sh
selector_test=$(commit)
expect 'selection' "$unknown" "$selector_test"
put src/trajectory/kernel/lib.rs
selector_kernel=$(commit)
expect 'selection kernel native-cli view-wasm blender-package runtime-package' "$unknown" "$selector_kernel"

# The selector can forget to schedule its own contracts; the runner must not.
mkdir "$tmp/mutant"
cp "$runner" "$tmp/mutant/checks.sh"
tee "$tmp/mutant/checks-plan.sh" >/dev/null <<'EOF'
select_checks() {
    local path
    while IFS= read -r -d '' path; do
        if [[ $path == src/trajectory/kernel/lib.rs ]]; then echo kernel; fi
    done
}
EOF
(
    runner="$tmp/mutant/checks.sh"
    expect 'selection' "$base" "$selector"
    expect 'selection' "$unknown" "$selector_test"
    expect 'selection kernel' "$unknown" "$selector_kernel"
)
reject_local() {
    local diagnostic=$1 output
    shift
    if output=$(bash "$runner" plan-local "$@" 2> "$tmp/local-error"); then
        printf 'Unreadable routine plan succeeded: [%s]\n' "$output" >&2
        exit 1
    fi
    [[ -z $output ]]
    grep -Fq "$diagnostic" "$tmp/local-error"
    rm "$tmp/local-error"
}
tee "$tmp/mutant/checks-plan.sh" >/dev/null <<'EOF'
select_checks() {
    echo native-cli
    return 1
}
select_local_checks() {
    echo static
    return 1
}
EOF
(
    runner="$tmp/mutant/checks.sh"
    expect "$hosted_full" --hosted "$base" "$selector"
    reject_local 'could not read the changed paths or run the selector' "$selector_test" "$selector_kernel"
    rm "$tmp/mutant/checks-plan.sh"
    reject_local 'could not read the changed paths or run the selector' "$selector_test" "$selector_kernel"
)
rm -r "$tmp/mutant"

# A failed diff must not leave a partial routine plan, even on a known kernel edit.
mkdir "$tmp/git-stub"
export REAL_GIT=$(command -v git)
tee "$tmp/git-stub/git" >/dev/null <<'EOF'
#!/usr/bin/env bash
if [[ $1 == diff && $2 == "$FAILED_DIFF" ]]; then exit 2; fi
exec "$REAL_GIT" "$@"
EOF
chmod +x "$tmp/git-stub/git"
(
    export PATH="$tmp/git-stub:$PATH" FAILED_DIFF=--name-only
    reject_local 'could not read the changed paths or run the selector' "$selector_test" "$selector_kernel"
    expect "$hosted_full" --hosted "$selector_test" "$selector_kernel"
    FAILED_DIFF=--quiet
    reject_local 'could not check for selector changes' "$selector_test" "$selector_kernel"
    expect "$hosted_full" --hosted "$selector_test" "$selector_kernel"
)
rm -r "$tmp/git-stub"

put checks.sh
runner_change=$(commit)
expect "$full" "$selector_kernel" "$runner_change"
expect "$full" "$unknown" "$runner_change"
expect_local() {
    local wanted=$1 actual
    local -a tiers
    shift
    actual=$(bash "$runner" plan-local "$@")
    read -ra tiers <<< "$actual"
    actual=${tiers[*]}
    if [[ $actual != "$wanted" ]]; then
        printf 'Expected local [%s], got [%s] for %s\n' "$wanted" "$actual" "$*" >&2
        exit 1
    fi
}
expect_local '' "$selector" "$docs"
expect_local 'selection' "$base" "$selector"
expect_local 'selection' "$unknown" "$selector_test"
expect_local 'kernel-local' "$selector_test" "$selector_kernel"
expect_local 'selection kernel-local' "$unknown" "$selector_kernel"
expect_local 'selection static' "$selector_kernel" "$runner_change"
expect_local 'selection static' "$mixed" "$unknown"
expect_local 'selection kernel-local static' "$unknown" "$runner_change"
local_full='selection kernel-local authoring-unit static'
expect_local "$local_full" missing HEAD 2> "$tmp/local-warning"
grep -Fq 'No usable comparison; running all routine checks.' "$tmp/local-warning"
rm "$tmp/local-warning"
expect_local "$local_full" "$base" missing 2>/dev/null
expect_local 'kernel-local' "$docs" "$kernel"
expect_local 'static' "$kernel" "$interaction"
expect_local 'kernel-local static' "$docs" "$interaction"
expect_local 'selection kernel-local authoring-unit static' "$docs" "$unknown"
put src/authoring/legacy_regions.rs
legacy_regions=$(commit)
expect 'kernel authoring-rust native-cli view-wasm focus blender-package runtime-package' "$runner_change" "$legacy_regions"
put src/trajectory/kernel/Cargo.toml
manifest=$(commit)
expect 'kernel native-cli view-wasm blender-package runtime-package' "$legacy_regions" "$manifest"
expect 'kernel native-cli view-wasm blender-package runtime-package native-windows' --hosted "$legacy_regions" "$manifest"
put src/trajectory/kernel/policy_test.rs
kernel_source=$(commit)
expect 'kernel native-cli view-wasm blender-package runtime-package' "$manifest" "$kernel_source"
put src/trajectory/kernel/extra-input.bin
unknown_kernel=$(commit)
expect "$full" "$kernel_source" "$unknown_kernel"

previous=$unknown_kernel
host_input() {
    put "$1" "$previous"
    local next
    next=$(commit)
    expect "$2" "$previous" "$next"
    expect "$2${2:+${3:+ }}$3" --hosted "$previous" "$next"
    previous=$next
}
for input in docs/cli-contract.md tests/cli-contract.ts tests/cli-contract-results.json \
    src/authoring/rust/src/bin/kexedit/help.rs; do
    host_input "$input" native-cli native-windows
done
host_input docs/driven-preview.kex native-cli native-windows
expect_local authoring-unit "$previous^" "$previous"
host_input src/authoring/rust/examples/pullout.kex 'authoring-rust native-cli' native-windows
expect_local authoring-unit "$previous^" "$previous"
for input in tests/native-launcher.sh src/authoring/rust/tests/live_socket.rs; do
    host_input "$input" native-cli ''
done
for module in live directory; do
    host_input "src/authoring/rust/src/bin/kexedit/$module.rs" 'native-cli native-presentation' ''
done
host_input src/authoring/rust/src/bin/kexedit/file_edit.rs 'native-cli native-presentation blender-package' native-windows
for module in main offset inspect; do
    host_input "src/authoring/rust/src/bin/kexedit/$module.rs" 'native-cli native-presentation' native-windows
done
host_input src/authoring/rust/tests/windows_file.rs '' native-windows
cli_only=$previous
host_input scripts/test-named.sh '' native-windows
for module in edit save lane_document state json envelope saved_ride lib; do
    host_input "src/authoring/rust/src/$module.rs" 'authoring-rust native-cli view-wasm blender-package runtime-package' native-windows
done
[[ $(bash "$runner" plan --hosted "$previous^" "$previous" | bash "$runner" ci-outputs) == \
    $'plan=|authoring-rust|native-cli|view-wasm|blender-package|runtime-package|native-windows|\nneeds-bun=true' ]]
for input in src/authoring/straight.ride.json src/authoring/manual.ride.json; do
    put "$input"
    next=$(commit)
    expect "$full" "$previous" "$next"
    previous=$next
done

view_base=$previous
put src/authoring/rust/src/bin/kexedit_view.rs
view_rust=$(commit)
put src/authoring/view-wasm.ts
view_binding=$(commit)
expect 'view-wasm application gpu browser' "$view_rust" "$view_binding"
put oracle/rust-core/view-wasm.check.ts
view_oracle=$(commit)
expect 'view-wasm' "$view_binding" "$view_oracle"

previous=$view_oracle
view_input() {
    put "$1" changed
    local next
    next=$(commit)
    expect "$2" "$previous" "$next"
    previous=$next
}
view_input src/authoring/geometric-handoff.kex 'view-wasm application gpu browser'
view_scene_input=$previous
view_input src/trajectory/observation.fixture.ts 'kernel view-wasm application gpu browser'
view_input src/transport.ts 'view-wasm application gpu browser'
view_input src/authoring/prescriptions.ts 'kernel view-wasm application gpu browser'
view_input src/authoring/saved-input.ts 'application'
view_input src/timeline/lanes.test.ts 'application'
view_input src/testing/sampled-ride.ts 'application gpu'
view_input src/timeline/lanes.ts 'view-wasm application gpu browser'
view_input src/timeline/observations.ts 'view-wasm application gpu browser'
view_input src/trajectory/motion-types.ts 'kernel view-wasm application gpu browser'
view_input oracle/rust-core/v1-v4-motion-reference.jsonl 'authoring-rust view-wasm'
view_input oracle/rust-core/v5-motion-reference.jsonl 'authoring-rust view-wasm'
view_input oracle/rust-core/v6-motion-reference.jsonl 'authoring-rust view-wasm'
view_input oracle/rust-core/saved-ride-release-reference.jsonl 'kernel authoring-rust view-wasm focus'
view_input scripts/build-view-wasm.sh 'view-wasm application gpu browser'
view_build_driver=$previous
view_input scripts/view-rustc.sh 'view-wasm application gpu browser'
view_build_wrapper=$previous
expect 'authoring-rust view-wasm' "$view_base" "$view_rust"

# Table-test package ownership directly; exercise the Git/CI boundary below.
(
    source "${runner%/*}/checks-plan.sh"
    hosted=true all=$hosted_full
    package_inputs() {
        local wanted=$1 raw input
        local -a tiers
        shift
        for input in "$@"; do
            raw=$(printf '%s\0' "$input" | select_checks)
            read -ra tiers <<< "$raw"
            if [[ ${tiers[*]} != "$wanted" ]]; then
                printf '%s: expected [%s], got [%s]\n' "$input" "$wanted" "${tiers[*]}" >&2
                exit 1
            fi
        done
    }
    package_inputs 'blender-package blender-viewport' blender/extension/__init__.py \
        blender/extension/worker.py blender/native.py blender/build.sh blender/check.py
    package_inputs blender-package blender/check-native.py blender/native-expectations.json.gz
    package_inputs 'blender-package runtime-package' scripts/generate-runtime-notices.py
    package_inputs 'blender-package runtime-package blender-viewport' scripts/package-release.sh \
        .github/workflows/release.yml .github/actions/check-packages/action.yml
    package_inputs blender-viewport blender/check-viewport.py blender/check-installed.sh
    package_inputs runtime-package src/authoring/rust/src/bin/kexedit-solve.rs src/track/kexedit-blitz.ts \
        scripts/package-runtime.sh scripts/package-runtime.py scripts/smoke-runtime.py scripts/runtime-notices/musl-1.2.5-COPYRIGHT \
        scripts/runtime-notices/node-v26.13.1-supplement.txt src/track/assets/Open-Coasters-LICENSE.md
    package_inputs "application gpu browser runtime-package $presentation_hosts" src/track/blitz.ts src/track/assets/ModernRail.json
    package_inputs "application gpu browser $presentation_hosts" src/track/wall-frames.ts
    package_inputs 'application gpu' src/track/fixture.ts
    package_inputs 'gpu browser runtime-package' src/track/paint-arc.kex
)
host_input blender/check-viewport.py '' blender-viewport
host_input src/track/kexedit-blitz.ts runtime-package ''
host_input src/App.svelte 'application gpu browser' "$presentation_hosts"
for plan in runtime-package blender-viewport 'blender-package runtime-package blender-viewport'; do
    [[ $(printf '%s\n' "$plan" | bash "$runner" ci-outputs) == "plan=|${plan// /|}|"$'\nneeds-bun=false' ]]
done
put src/track/kexedit-blitz.ts mixed
mixed_runtime=$(commit)
expect "application gpu browser runtime-package $presentation_hosts" --hosted "$previous^" "$mixed_runtime"
expect_local 'static' "$previous^" "$mixed_runtime"
put mystery/runtime.schema
unknown_runtime=$(commit)
expect "$hosted_full" --hosted "$previous" "$unknown_runtime"
expect_local 'selection static' "$previous" "$unknown_runtime"
previous=$unknown_runtime
view_input oracle/rust-core/canonical/first-drop.kex 'kernel authoring-rust native-cli focus blender-package'
view_input src/authoring/stalled.kex 'application gpu browser blender-package'
view_input blender/export.ts "$full"
for input in scripts/build-native-cli.sh bin/kexedit; do
    host_input "$input" 'native-cli application native-presentation browser' ''
done
host_input scripts/native-inspection.ts 'native-cli application native-presentation browser' native-windows
view_input tests/native-cli.ts 'native-cli application gpu browser'
view_input oracle/rust-core/compare.ts 'kernel authoring-rust native-cli focus'
# File edits own the committed capture input and the staging name for its output.
view_input src/authoring/rust/src/bin/kexedit/file_edit.rs 'native-cli native-presentation blender-package'
file_edit_presentation=$previous
for module in directory capture inspect live main offset presentation viewer; do
    view_input "src/authoring/rust/src/bin/kexedit/$module.rs" 'native-cli native-presentation'
done
view_input src/authoring/presentation-companion.ts 'native-presentation'
view_input tests/native-host-view.ts 'native-presentation'
presentation_only=$previous

# Shared editor and Unix-only capture/follow inputs route independently of the local plan.
host_input src/authoring/view-module-headless.ts 'view-wasm application gpu' ''
host_input src/authoring/view-module.ts 'view-wasm application gpu browser' "$presentation_hosts"
host_input src/View.svelte 'application gpu browser' "$presentation_hosts"
host_input src/capability.ts 'application gpu browser' "$presentation_hosts"
host_input scripts/build-view-wasm.sh 'view-wasm application gpu browser' "$presentation_hosts"
host_input tests/ride-fixture.ts browser "$presentation_hosts"
host_input playwright.config.ts browser "$presentation_hosts"
host_input tests/headless-device.ts 'application gpu browser' "$presentation_hosts"
host_input tests/headless-device.test.ts application ''
host_input tests/check-host-browser.ts '' "$presentation_hosts"
host_input src/path/path.ts 'kernel view-wasm application gpu browser runtime-package' "$presentation_hosts"
for path_module in segments view; do
    host_input "src/path/$path_module.ts" 'view-wasm application gpu browser' "$presentation_hosts"
done
host_input src/trajectory/trajectory.ts 'kernel view-wasm application gpu browser runtime-package' "$presentation_hosts"
host_input src/trajectory/transport.ts 'kernel view-wasm application gpu browser' "$presentation_hosts"
host_input src/authoring/prescriptions.ts 'kernel view-wasm application gpu browser' "$presentation_hosts"
host_input src/authoring/rust/src/ffi.rs 'authoring-rust native-cli view-wasm blender-package' ''
host_input src/trajectory/motion-types.ts 'kernel view-wasm application gpu browser' ''
host_input tests/host-view.e2e.ts browser ''
host_input src/authoring/capture.gpu.test.ts 'application gpu' ''
host_input tests/capture-device-companion.ts gpu ''
host_input scripts/view-rustc.sh 'view-wasm application gpu browser' ''
[[ $(printf '%s\n' presentation-windows | bash "$runner" ci-outputs) == \
    $'plan=|presentation-windows|\nneeds-bun=false' ]]
host_input tests/native-chrome.e2e.ts browser ''
host_input src/view.gpu.test.ts 'application gpu' ''

expect_local 'authoring-unit' "$file_edit_presentation^" "$file_edit_presentation"
expect_local 'static' "$presentation_only^" "$presentation_only"
expect_local 'static' "$previous^" "$previous"

# Exercise both pre-land modes with the real planner and a stubbed runner.
git reset -q --hard "$runner_change"
put checks.sh 'case $1 in
    plan|plan-local) exec bash "$REAL_RUNNER" "$@" ;;
    run-local) shift; echo "$*" ;;
    *) exit 2 ;;
esac'
export REAL_RUNNER="$runner"
expect_base 'selection static' "$selector_kernel"
expect_base 'selection kernel-local static' "$unknown"
expect_base "$full" --full
expect_base "$local_full" missing 2>/dev/null
rm -f checks.sh

# Record commands instead of building. The release-target suites are not run by bun test discovery.
put scripts/package-release.sh 'echo blender-package-fixture'
[[ $(bash "$runner" run blender-package) == $'\n== blender-package ==\nblender-package-fixture' ]]
put scripts/package-runtime.sh 'echo runtime-package-fixture'
[[ $(bash "$runner" run runtime-package) == $'\n== runtime-package ==\nruntime-package-fixture' ]]
put tests/check-selection.sh 'echo selector-fixture'
[[ $(bash "$runner" run selection | tail -n 1) == selector-fixture ]]
commands=$(bash "$runner" run $(bash "$runner" plan "$assets" "$release_bench"))
[[ $commands == $'\n== release-benchmark ==\nrelease-workload-fixture' ]]
mkdir bin
printf '#!/usr/bin/env bash\ncase "$1" in -s) echo "$MODEL_OS" ;; -m) echo "$MODEL_ARCH" ;; *) exit 2 ;; esac\n' > bin/uname
chmod +x bin/uname
for host in 'Linux x86_64' 'Linux aarch64' 'Darwin arm64' 'Darwin x86_64'; do
    read -r os arch <<< "$host"
    model=(env PATH="$tmp/bin:$PATH" MODEL_OS="$os" MODEL_ARCH="$arch" bash "$runner")
    result=$("${model[@]}" run-local blender-package selection 2>&1)
    if [[ $host == 'Linux x86_64' ]]; then
        grep -Fxq blender-package-fixture <<< "$result"
        [[ $result != *Deferred* ]]
    else
        grep -Fxq 'Deferred blender-package: runs in Linux x64 hosted CI (test and release).' <<< "$result"
        [[ $result != *blender-package-fixture* ]]
    fi
    grep -Fxq selector-fixture <<< "$result"
    # Explicit requests and hosted CI use run, never the local filter.
    [[ $("${model[@]}" run blender-package) == $'\n== blender-package ==\nblender-package-fixture' ]]
done
put scripts/build-native-cli.sh 'cargo build --locked --manifest-path src/authoring/rust/Cargo.toml --target-dir src/authoring/rust/target --release --features cli --bin kexedit'
put tests/native-launcher.sh 'echo launcher-control'
for tool in bun cargo bunx; do
    printf '#!/usr/bin/env bash\nprintf "%%s %%s\\n" "${0##*/}" "$*"\n' > "bin/$tool"
    printf 'if [[ ${0##*/} == bunx && $1 == playwright ]]; then echo "browser prebuilt: ${KEXEDIT_BROWSER_PREBUILT:-}"; fi\n' >> "bin/$tool"
    chmod +x "bin/$tool"
done
commands=$(PATH="$tmp/bin:$PATH" bash "$runner" run kernel-local authoring-unit static)
expected=$'\n== kernel-local ==\ncargo test --locked --manifest-path src/trajectory/kernel/Cargo.toml --features policy-test --lib\nbun test --timeout 10000 ./tests/resolved-march/targets.check.ts ./oracle/rust-core/policy-targets.check.ts ./oracle/rust-core/publication-targets.check.ts\n\n== authoring-unit ==\ncargo test --locked --manifest-path src/authoring/rust/Cargo.toml --features cli --lib --bins\n\n== static ==\nbun check\nbun run typecheck'
if [[ $commands != "$expected" ]]; then
    printf 'Unexpected routine commands:\n%s\n' "$commands" >&2
    exit 1
fi
plan=$(bash "$runner" plan "$docs" "$kernel")
commands=$(PATH="$tmp/bin:$PATH" bash "$runner" run $plan)
for required in \
    'cargo test --locked --manifest-path src/trajectory/kernel/Cargo.toml --features policy-test --lib --tests' \
    'bun test --timeout 10000 ./tests/resolved-march/targets.check.ts ./oracle/rust-core/execution-targets.check.ts' \
    'bun test --path-ignore-patterns **/*.gpu.test.ts src/trajectory src/path oracle/rust-core tests/driven-policy tests/resolved-march'; do
    if ! grep -Fxq "$required" <<< "$commands"; then
        printf 'Resolved-motion route omitted: %s\n' "$required" >&2
        exit 1
    fi
done
if grep -Eq 'native-cli|authoring/rust/Cargo|/edit-targets\.check\.ts|bun check|typecheck|== gpu ==' <<< "$commands"; then
    printf 'Resolved-motion route ran an unrelated check:\n%s\n' "$commands" >&2
    exit 1
fi
for route in "$(bash "$runner" plan "$rename" "$deletion")" \
    "$(bash "$runner" plan "$deletion" "$saved")" \
    "$(bash "$runner" plan "$saved" "$native")" "$(bash "$runner" plan)"; do
    commands=$(PATH="$tmp/bin:$PATH" bash "$runner" run $route)
    count=$(awk '{ for (i = 1; i <= NF; i++) if ($i == "./oracle/rust-core/saved-ride.check.ts") n++ } END { print n+0 }' <<< "$commands")
    if [[ $count != 1 ]]; then
        printf 'Expected one shared saved-ride check for [%s], got %s\n' "$route" "$count" >&2
        exit 1
    fi
done
for route in "$(bash "$runner" plan "$unknown_kernel" "$cli_only")" "$(bash "$runner" plan)"; do
    commands=$(PATH="$tmp/bin:$PATH" bash "$runner" run $route)
    cargo_args='--locked --manifest-path src/authoring/rust/Cargo.toml'
    for required in \
        "cargo test $cargo_args --features cli --bin kexedit --test live_socket" \
        "cargo build $cargo_args --target-dir src/authoring/rust/target --release --features cli --bin kexedit" \
        'launcher-control' \
        "bun tests/cli-contract.ts native -- $tmp/bin/kexedit"; do
        if [[ $(grep -Fxc "$required" <<< "$commands") != 1 ]]; then
            printf 'Native CLI route [%s] must run once: %s\n' "$route" "$required" >&2
            exit 1
        fi
    done
done
for route in "$(bash "$runner" plan "$view_base" "$view_rust")" \
    "$(bash "$runner" plan "$view_rust" "$view_binding")" \
    "$(bash "$runner" plan "$view_oracle" "$view_scene_input")" \
    "$(bash "$runner" plan "$view_build_driver" "$view_build_wrapper")" "$(bash "$runner" plan)"; do
    commands=$(PATH="$tmp/bin:$PATH" bash "$runner" run $route)
    check='bun test ./oracle/rust-core/view-wasm.check.ts ./src/view-scene.check.ts'
    if [[ $(grep -Fxc "$check" <<< "$commands") != 1 ]]; then
        printf 'View WASM route [%s] must run once: %s\n' "$route" "$check" >&2
        exit 1
    fi
done
commands=$(PATH="$tmp/bin:$PATH" bash "$runner" run native-cli)
if grep -Eq 'build:view|native-host-view|playwright|\.gpu\.test' <<< "$commands"; then
    printf 'Ordinary native CLI route requires presentation:\n%s\n' "$commands" >&2
    exit 1
fi
for route in "$(bash "$runner" plan "$file_edit_presentation^" "$file_edit_presentation")" \
    "$(bash "$runner" plan "$presentation_only^" "$presentation_only")" "$(bash "$runner" plan)"; do
    commands=$(PATH="$tmp/bin:$PATH" bash "$runner" run $route)
    if [[ " $route " == *' gpu '* ]]; then
        capture='bun test .gpu.test.ts'
        browser='bunx playwright test --workers=1'
    else
        capture='bun test src/authoring/capture.gpu.test.ts'
        browser='bunx playwright test --workers=1 tests/host-view.e2e.ts'
    fi
    for required in 'bun run build:view' 'bunx --no-install vite build' \
        "bun tests/native-host-view.ts $tmp/src/authoring/rust/target/release/kexedit" "$capture" "$browser" \
        'browser prebuilt: 1'; do
        if [[ $(grep -Fxc "$required" <<< "$commands") != 1 ]]; then
            printf 'Native presentation route [%s] must run once: %s\n' "$route" "$required" >&2
            exit 1
        fi
    done
    [[ $(grep -c '^cargo build .*--bin kexedit$' <<< "$commands") == 1 ]]
    [[ $(grep -Fxc "$capture" <<< "$commands") == 1 ]]
    [[ $(grep -c '^bunx playwright test' <<< "$commands") == 1 ]]
done
printf 'Check selection passed\n'
