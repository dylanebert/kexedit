#!/usr/bin/env bash
set -euo pipefail

all='selection blood-core blood-workers native-cli view-wasm application native-presentation gpu browser'
hosted_tiers='runtime-package native-windows presentation-windows'

case "${1:-}" in
    plan|plan-local)
        hosted=false
        selector=select_checks
        local_plan=false
        if [[ $1 == plan-local ]]; then
            local_plan=true
            selector=select_local_checks
            all='selection blood-core blood-workers native-cli view-wasm static'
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
                selection|runtime-package|native-windows|presentation-windows) ;;
                *) needs_bun=true ;;
            esac
        done
        printf 'plan=%s\nneeds-bun=%s\n' "$output" "$needs_bun"
        ;;
    blood)
        exec bash "$0" run blood-core native-cli view-wasm blood-workers native-presentation ;;
    run)
        shift
        native_built=0
        view_built=0
        browser_built=0
        native=$PWD/bin/kexedit
        stage=$PWD/.artifacts/blood
        binary=$stage/kexedit
        view=pkg/viewer/target/kexedit_view.wasm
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
                cmp "$view" dist/assets/kexedit_view-*.wasm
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
            printf '\n== %s ==\n' "$tier"
            case "$tier" in
                selection) bash tests/check-selection.sh ;;
                native-cli)
                    build_native
                    python3 -B tests/file-edit.py "$binary"
                    python3 -B tests/live-session.py "$binary"
                    bash tests/native-launcher.sh
                    bun tests/cli-contract.ts native -- "$native"
                    bun test ./tests/native-documents.check.ts ;;
                native-presentation)
                    build_native
                    bun tests/native-host-view.ts "$binary"
                    if [[ $tiers != *' gpu '* ]]; then capture_checks src/capture/capture.gpu.test.ts; fi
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
                    bun test ./oracle/rust-core/view-wasm.check.ts ./src/view-scene.check.ts ./tests/blood-view.check.ts ;;
                blood-core)
                    blood test --release --engine native
                    mkdir -p "$stage"
                    blood build traces --release --emit cdylib --target wasm32-unknown-unknown -o "$stage/checks.wasm"
                    bun -e '
                        const { instance: { exports: e } } = await WebAssembly.instantiate(await Bun.file(process.argv[1]).arrayBuffer());
                        e.__wasm_call_ctors();
                        const bytes = await Bun.file("src/authoring/first-drop.kex").bytes();
                        const ptr = e.blood_alloc(bytes.length, 16) >>> 0;
                        if (!ptr) throw new Error("WASM fixture allocation failed");
                        new Uint8Array(e.memory.buffer, ptr, bytes.length).set(bytes);
                        const drop = e.checkDrop(ptr, bytes.length);
                        e.blood_free(ptr, bytes.length);
                        if (drop) throw new Error(`checkDrop failed: ${drop}`);
                        const checks = Object.keys(e).filter(name => name.startsWith("check") && name !== "checkDrop");
                        if (!checks.length) throw new Error("No Blood WASM checks exported");
                        for (const name of checks) {
                            const failure = e[name]();
                            if (failure) throw new Error(`${name} failed: ${failure}`);
                        }
                        console.log(`WASM: ${checks.length + 1} Blood checks passed`);
                    ' "$stage/checks.wasm"
                    bun test ./tests/resolved-march/{targets,path,ride}.check.ts \
                        ./oracle/rust-core/{policy-targets,publication-targets,publication-validation,observation-native,observation-displaced}.check.ts ;;
                blood-workers)
                    mkdir -p "$stage"
                    blood build solver.main --release -o "$stage/kexedit-solve"
                    python3 -B tests/solve-streams.py "$stage/kexedit-solve" ;;
                gpu) capture_checks .gpu.test.ts ;;
                browser) build_native; browser_checks ;;
                runtime-package) (
                    work=$(mktemp -d)
                    trap 'rm -rf "$work"' EXIT
                    bash scripts/package-runtime.sh "$work/runtime"
                ) ;;
                *) echo "Unknown check tier: $tier" >&2; exit 2 ;;
            esac
        done
        ;;
    *) echo 'Usage: bash checks.sh blood | plan [--hosted] [BASE HEAD] | plan-local [BASE HEAD] | run [TIER ...]' >&2; exit 2 ;;
esac
