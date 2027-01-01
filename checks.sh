#!/usr/bin/env bash
set -euo pipefail

all='selection release-benchmark kernel authoring-rust native-cli view-wasm application native-presentation gpu browser blender-package'
hosted_tiers='runtime-package native-windows presentation-windows blender-viewport'
authoring_targets=(./oracle/rust-core/{edit,envelope,legacy-document,v5,v6}-targets.check.ts)
saved_ride_targets=(./oracle/rust-core/saved-ride.check.ts)

case "${1:-}" in
    plan|plan-local)
        hosted=false
        selector=select_checks
        local_plan=false
        if [[ $1 == plan-local ]]; then
            local_plan=true
            selector=select_local_checks
            all='selection kernel-local authoring-unit static'
        elif [[ ${2:-} == --hosted ]]; then
            hosted=true
            all+=" $hosted_tiers"
            shift
        fi
        if ! { [[ -n ${2:-} && -n ${3:-} ]] &&
            base=$(git rev-parse --verify -q "${2}^{commit}") &&
            head=$(git rev-parse --verify -q "${3}^{commit}"); }; then
            if [[ $local_plan == true ]]; then
                echo 'No usable comparison; running all routine checks.' >&2
            fi
            printf '%s\n' "$all"
            exit
        fi
        unreadable_plan() {
            if [[ $local_plan == true ]]; then
                echo "Cannot plan routine checks: $1." >&2
                exit 1
            fi
            printf '%s\n' "$all"
            exit
        }
        # Both endpoints of a rename count.
        source "$(dirname "${BASH_SOURCE[0]}")/checks-plan.sh" &&
            plan=$(git diff --name-only --no-renames -z "$base" "$head" -- | "$selector" && printf '.') ||
            unreadable_plan 'could not read the changed paths or run the selector'
        # Keep extra line breaks visible to the CI plan reader.
        plan=${plan%.}
        plan=${plan%$'\n'}
        # A selector regression must not be able to skip its own contracts.
        status=0
        git diff --quiet --no-renames "$base" "$head" -- \
            ':(top)checks-plan.sh' ':(top)tests/check-selection.sh' || status=$?
        if (( status > 1 )); then
            unreadable_plan 'could not check for selector changes'
        elif (( status == 1 )) && [[ " $plan " != *' selection '* ]]; then
            printf 'selection %s\n' "$plan"
        else
            printf '%s\n' "$plan"
        fi
        ;;
    ci-outputs)
        invalid_plan() { echo 'Invalid hosted check plan' >&2; exit 1; }
        # Accept one newline-terminated line, including an empty plan, but no NULs.
        if IFS= read -r -d '' plan; then invalid_plan; fi
        [[ $plan == *$'\n' ]] || invalid_plan
        plan=${plan%$'\n'}
        [[ $plan =~ ^[a-z0-9\ -]*$ ]] || invalid_plan
        read -ra tiers <<< "$plan"
        known=" $all focus $hosted_tiers "
        output='|'
        needs_bun=false
        for tier in "${tiers[@]}"; do
            if [[ $known != *" $tier "* || $output == *"|$tier|"* ]]; then
                echo "Invalid hosted check tier: $tier" >&2
                exit 1
            fi
            output+="$tier|"
            case "$tier" in
                selection|blender-package|runtime-package|blender-viewport|native-windows|presentation-windows) ;;
                *) needs_bun=true ;;
            esac
        done
        printf 'plan=%s\nneeds-bun=%s\n' "$output" "$needs_bun"
        ;;
    blood)
        [[ $(uname -s):$(uname -m) == Linux:x86_64 ]] || { echo 'Blood Blender checks require Linux x64' >&2; exit 2; }
        export KEXEDIT_CORE=blood
        exec bash "$0" run blood-core native-cli view-wasm blood-workers native-presentation ;;
    run|run-local)
        mode=$1
        shift
        saved_ride_pending=1
        native_built=0
        view_built=0
        browser_built=0
        manifest=src/authoring/rust/Cargo.toml
        native=$PWD/bin/kexedit
        binary=$PWD/src/authoring/rust/target/release/kexedit
        view=src/authoring/rust/target/wasm32-unknown-unknown/release/kexedit_view.wasm
        if [[ ${KEXEDIT_CORE:-rust} == blood ]]; then
            unset KEX_VIEW_WASM_MUTATION KEX_VIEW_WASM_STAGE2
            stage=$PWD/.artifacts/blood
            binary=$stage/kexedit
            view=src/authoring/viewer/target/kexedit_view.wasm
        fi
        build_native() {
            if (( !native_built )); then
                bash scripts/build-native-cli.sh
                native_built=1
            fi
        }
        build_view() {
            if (( !view_built )); then
                bun run build:view
                view_built=1
            fi
        }
        capture_checks() {
            build_native
            build_view
            bun test "$@"
        }
        browser_checks() {
            if (( !browser_built )); then
                build_view
                bunx --no-install vite build
                if [[ ${KEXEDIT_CORE:-rust} == blood ]]; then
                    cmp "$view" "$stage"/dist/assets/kexedit_view-*.wasm
                fi
                browser_built=1
            fi
            KEXEDIT_BROWSER_PREBUILT=1 bunx playwright test --workers=1 "$@"
        }
        static_checks() {
            bun check
            bun run typecheck
        }
        tiers=" $* "
        for tier in "$@"; do
            if [[ $mode == run-local && $tier == blender-package && $(uname -s):$(uname -m) != Linux:x86_64 ]]; then
                echo 'Deferred blender-package: runs in Linux x64 hosted CI (test and release).' >&2
                continue
            fi
            printf '\n== %s ==\n' "$tier"
            case "$tier" in
                selection) bash tests/check-selection.sh ;;
                release-benchmark) bash benchmarks/rust-core/check-release.sh ;;
                kernel-local)
                    cargo test --locked --manifest-path src/trajectory/kernel/Cargo.toml --features policy-test --lib
                    KEXEDIT_BATCH_PUBLICATION=1 bun test --timeout 10000 \
                        ./tests/resolved-march/targets.check.ts \
                        ./oracle/rust-core/policy-targets.check.ts \
                        ./oracle/rust-core/publication-targets.check.ts ;;
                kernel)
                    cargo test --locked --manifest-path src/trajectory/kernel/Cargo.toml --features policy-test --lib --tests
                    targets=(./tests/resolved-march/targets.check.ts)
                    for path in ./oracle/rust-core/*.check.ts; do
                        case " ${authoring_targets[*]} ${saved_ride_targets[*]} ./oracle/rust-core/view-wasm.check.ts " in
                            *" $path "*) ;; # selected separately
                            *) targets+=("$path") ;;
                        esac
                    done
                    KEXEDIT_BATCH_PUBLICATION=1 bun test --timeout 10000 "${targets[@]}" ;;
                authoring-unit)
                    cargo test --locked --manifest-path "$manifest" --features cli --lib --bins ;;
                authoring-rust)
                    cargo test --locked --manifest-path src/authoring/rust/Cargo.toml
                    bun test --timeout 10000 "${authoring_targets[@]}" ;;
                native-cli)
                    if [[ ${KEXEDIT_CORE:-rust} == blood ]]; then
                        build_native
                        python3 -B tests/file-edit.py "$binary"
                        python3 -B tests/live-session.py "$binary"
                    else
                        cargo test --locked --manifest-path "$manifest" --features cli --bin kexedit --test live_socket
                        build_native
                    fi
                    bash tests/native-launcher.sh
                    bun tests/cli-contract.ts native -- "$native"
                    bun test ./tests/native-documents.check.ts ;;
                native-presentation)
                    build_native
                    bun tests/native-host-view.ts "$binary"
                    if [[ $tiers != *' gpu '* ]]; then capture_checks src/authoring/capture.gpu.test.ts; fi
                    if [[ $tiers != *' browser '* ]]; then
                        if [[ -n ${KEXEDIT_BROWSER_ADAPTER:-} ]]; then
                            browser_checks tests/editor.e2e.ts --grep 'built first drop renders on the granted device and accepts input @host-editor$'
                        fi
                        browser_checks tests/host-view.e2e.ts
                    fi ;;
                focus) bun test --path-ignore-patterns '**/*.gpu.test.ts' src/trajectory src/path oracle/rust-core tests/driven-policy tests/resolved-march ;;
                static) static_checks ;;
                application)
                    static_checks
                    build_native
                    build_view
                    bun test --path-ignore-patterns '**/*.gpu.test.ts' ;;
                view-wasm)
                    build_view
                    KEXEDIT_VIEW_ARTIFACT=$view bun test ./oracle/rust-core/view-wasm.check.ts ./src/view-scene.check.ts
                    if [[ ${KEXEDIT_CORE:-rust} == blood ]]; then KEXEDIT_VIEW_ARTIFACT=$view bun test ./tests/blood-view.check.ts; fi ;;
                blood-core)
                    (cd src && blood test --release --engine native)
                    # Rust mutation controls can replace the producer or narrow the corpus.
                    unset KEXEDIT_OBSERVATION_MUTANT KEXEDIT_OBSERVATION_NATIVE_BINARY
                    KEXEDIT_BLOOD=1 bun test ./tests/resolved-march/{targets,path,ride}.check.ts \
                        ./oracle/rust-core/{policy-targets,publication-targets,publication-validation,observation-native,observation-displaced}.check.ts ;;
                blood-workers)
                    [[ ${KEXEDIT_CORE:-rust} == blood ]] || { echo 'Use bash checks.sh blood' >&2; exit 2; }
                    build_native
                    (cd src && blood build solver.main --release -o "$stage/kexedit-solve")
                    python -B tests/solve-streams.py "$stage/kexedit-solve"
                    (cd src && blood build native --emit cdylib --release -o "$stage/libkexedit_authoring.so")
                    python -B blender/check-native.py "$stage/libkexedit_authoring.so"
                    cp blender/native.py blender/extension/*.py "$stage/"
                    python -B blender/check.py "$stage" ;;
                gpu) capture_checks .gpu.test.ts ;;
                browser) build_native; browser_checks ;;
                blender-package) (
                    work=$(mktemp -d)
                    trap 'rm -rf "$work"' EXIT
                    bash scripts/package-release.sh "$work/release"
                ) ;;
                runtime-package) (
                    work=$(mktemp -d)
                    trap 'rm -rf "$work"' EXIT
                    bash scripts/package-runtime.sh "$work/runtime"
                ) ;;
                *) echo "Unknown check tier: $tier" >&2; exit 2 ;;
            esac
            if [[ $saved_ride_pending == 1 && ( $tier == kernel || $tier == authoring-rust ) ]]; then
                bun test "${saved_ride_targets[@]}"
                saved_ride_pending=0
            fi
        done
        ;;
    *) echo 'Usage: bash checks.sh blood | plan [--hosted] [BASE HEAD] | plan-local [BASE HEAD] | {run|run-local} [TIER ...]' >&2; exit 2 ;;
esac
