#!/usr/bin/env bash
set -euo pipefail

all='selection release-benchmark kernel authoring-rust native-cli view-wasm application native-presentation gpu browser blender-package'
hosts='native-macos native-windows presentation-macos presentation-windows'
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
            all+=" $hosts"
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
        known=" $all focus browser-smoke $hosts "
        output='|'
        needs_bun=false
        for tier in "${tiers[@]}"; do
            if [[ $known != *" $tier "* || $output == *"|$tier|"* ]]; then
                echo "Invalid hosted check tier: $tier" >&2
                exit 1
            fi
            output+="$tier|"
            case "$tier" in
                selection|blender-package|native-macos|native-windows|presentation-macos|presentation-windows) ;;
                *) needs_bun=true ;;
            esac
        done
        printf 'plan=%s\nneeds-bun=%s\n' "$output" "$needs_bun"
        ;;
    run|run-local)
        mode=$1
        shift
        saved_ride_pending=1
        native_built=0
        view_built=0
        browser_built=0
        manifest=src/authoring/rust/Cargo.toml
        native=$PWD/scripts/kexedit-native.sh
        binary=$PWD/src/authoring/rust/target/release/kexedit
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
                browser_built=1
            fi
            KEXEDIT_BROWSER_PREBUILT=1 bunx playwright test --workers=1 "$@"
        }
        verify_shipped_kernel() {
            # Compare to the shipped bytes; do not repair them during verification.
            bun src/trajectory/kernel/build.ts --check
            git diff --exit-code HEAD -- src/trajectory/kernel.wasm.ts src/trajectory/kernel/Cargo.lock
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
                    verify_shipped_kernel
                    cargo test --locked --manifest-path src/trajectory/kernel/Cargo.toml --features policy-test --lib
                    KEXEDIT_BATCH_PUBLICATION=1 bun test --timeout 10000 \
                        ./tests/resolved-march/targets.check.ts \
                        ./oracle/rust-core/policy-targets.check.ts \
                        ./oracle/rust-core/publication-targets.check.ts ;;
                kernel)
                    verify_shipped_kernel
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
                    cargo test --locked --manifest-path "$manifest" --features cli --bin kexedit --test live_socket
                    build_native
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
                    KEXEDIT_VIEW_ARTIFACT=src/authoring/rust/target/wasm32-unknown-unknown/release/kexedit_view.wasm \
                        bun test ./oracle/rust-core/view-wasm.check.ts ./src/view-scene.check.ts ;;
                gpu) capture_checks .gpu.test.ts ;;
                browser-smoke) if [[ $tiers != *' browser '* ]]; then browser_checks --grep @shipped-kernel; fi ;;
                browser) build_native; browser_checks ;;
                blender-package) (
                    work=$(mktemp -d)
                    trap 'rm -rf "$work"' EXIT
                    bash scripts/package-release.sh "$work/release"
                ) ;;
                *) echo "Unknown check tier: $tier" >&2; exit 2 ;;
            esac
            if [[ $saved_ride_pending == 1 && ( $tier == kernel || $tier == authoring-rust ) ]]; then
                bun test "${saved_ride_targets[@]}"
                saved_ride_pending=0
            fi
        done
        ;;
    *) echo 'Usage: bash checks.sh plan [--hosted] [BASE HEAD] | plan-local [BASE HEAD] | {run|run-local} [TIER ...]' >&2; exit 2 ;;
esac
