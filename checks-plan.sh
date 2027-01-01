# Sourced by checks.sh; reads NUL-separated changed paths from Git.
# Local routes name blocking checks, not the consumers that qualify a change.
select_local_checks() {
    local path core= workers= cli= view= static= selection=
    while IFS= read -r -d '' path; do
        case "$path" in
            checks-plan.sh|tests/check-selection.sh) ;;
            README.md|CONTRIBUTING.md|AGENTS.md|docs/*.md|*/README.md) ;;
            src/authoring/kexedit/*.blood) cli=native-cli ;;
            src/authoring/view-wasm.ts|src/view-scene.check.ts) view=view-wasm; static=static ;;
            src/authoring/viewer/*.blood) view=view-wasm ;;
            src/authoring/solver/*.blood|src/authoring/native/*.blood|tests/solve-streams.py|src/authoring/shuttle.kex) workers=blood-workers ;;
            src/*.blood|src/package.lock|src/authoring/flat-turn.kex|tests/resolved-march/*|tests/driven-policy/*) core=blood-core ;;
            docs/driven-preview.kex|src/authoring/pullout.kex|scripts/build-native-cli.sh|bin/kexedit|tests/file-edit.py|tests/live-session.py) cli=native-cli ;;
            scripts/build-view-wasm.sh|tests/blood-view.check.ts|oracle/rust-core/view-wasm.check.ts|oracle/rust-core/*motion-reference.jsonl|oracle/rust-core/saved-ride-release-reference.jsonl) view=view-wasm ;;
            oracle/rust-core/canonical/*) cli=native-cli ;;
            oracle/rust-core/compare.ts) core=blood-core; cli=native-cli ;;
            oracle/rust-core/*) core=blood-core ;;
            src/*.ts|src/*.svelte|src/*.css|tests/*.ts|oracle/*.ts|\
            vite.config.ts|playwright.config.ts|index.html|package.json|bun.lock|bunfig.toml|tsconfig.json) static=static ;;
            *) selection=selection; static=static ;;
        esac
    done
    printf '%s\n' "$selection $core $workers $cli $view $static"
}

select_checks() {
    local path core= workers= native_cli= native_presentation= view_wasm= focus= application= gpu= browser= blender_package= runtime_package=
    local windows= windows_presentation= blender_viewport=
    while IFS= read -r -d '' path; do
        case "$path" in
            src/track/kexedit-blitz.ts|src/track/assets/*-LICENSE.md|\
            scripts/package-runtime.sh|scripts/package-runtime.py|scripts/smoke-runtime.py|scripts/runtime-notices/*)
                runtime_package=runtime-package; continue ;;
            scripts/generate-runtime-notices.py)
                blender_package=blender-package; runtime_package=runtime-package; continue ;;
            scripts/package-release.sh|.github/workflows/release.yml|.github/actions/check-packages/action.yml)
                blender_package=blender-package; runtime_package=runtime-package
                if [[ $hosted == true ]]; then blender_viewport=blender-viewport; fi
                continue ;;
        esac
        if [[ $hosted == true ]]; then
            case "$path" in
                blender/extension/*|blender/native.py|blender/build.sh|blender/check.py|\
                blender/check-viewport.py|blender/check-installed.sh|src/authoring/first-drop.kex)
                    blender_viewport=blender-viewport ;;
            esac
            case "$path" in
                src/timeline/*.test.ts|src/track/*.test.ts|src/authoring/view-module-headless.ts) ;; # Not browser inputs
                index.html|vite.config.ts|package.json|bun.lock|.bun-version|playwright.config.ts|\
                tests/editor.e2e.ts|tests/ride-fixture.ts|tests/headless-device.ts|tests/check-host-browser.ts|\
                scripts/build-view-wasm.sh|src/authoring/view-*.ts|\
                src/authoring/first-drop.kex|src/*.svelte|src/*.css|\
                src/main.ts|src/page-subject.ts|src/capability.ts|src/world.ts|src/ride.ts|\
                src/ride-selection.ts|src/playback.ts|src/transport.ts|src/presentation.ts|src/rider-view.ts|\
                src/path/path.ts|src/path/segments.ts|src/path/view.ts|src/timeline/*.ts|\
                src/track/blitz.ts|src/track/mesh.ts|src/track/view.ts|src/track/wall-frames.ts|src/track/wall-gpu.ts|src/track/assets/*.json|\
                src/trajectory/trajectory.ts|src/trajectory/transport.ts|src/authoring/prescriptions.ts)
                    windows_presentation=presentation-windows ;;
            esac
            case "$path" in
                docs/driven-preview.kex|src/authoring/pullout.kex|\
                docs/cli-contract.md|tests/cli-contract.ts|tests/cli-contract-results.json|tests/native-documents.check.ts|\
                oracle/rust-core/compare.ts|oracle/rust-core/canonical/*.kex|\
                tests/native-cli.ts|scripts/native-inspection.ts|\
                src/authoring/first-drop.kex|src/authoring/geometric-handoff.kex|\
                scripts/build-native-cli.sh|scripts/windows_blood.py|tests/native-windows.ps1|tests/file-edit.py) windows=native-windows ;;
            esac
        fi
        # Only shared Blood sources feed every consumer. Keep leaf checks separate.
        case "$path" in
            src/trajectory/traces/*.blood|src/*_tests.blood|src/authoring/flat-turn.kex) core=blood-core; continue ;;
            src/authoring/kexedit/*.blood)
                core=blood-core; native_cli=native-cli; native_presentation=native-presentation
                workers=blood-workers; browser=browser; blender_package=blender-package
                if [[ $hosted == true ]]; then windows=native-windows; blender_viewport=blender-viewport; fi
                continue ;;
            src/authoring/viewer/*.blood)
                core=blood-core; view_wasm=view-wasm; application=application; gpu=gpu; browser=browser
                if [[ $hosted == true ]]; then windows_presentation=presentation-windows; fi
                continue ;;
            src/authoring/solver/*.blood) core=blood-core; workers=blood-workers; runtime_package=runtime-package; continue ;;
            src/authoring/native/*.blood) core=blood-core; workers=blood-workers; blender_package=blender-package; continue ;;
            src/*.blood|src/package.lock)
                core=blood-core; workers=blood-workers; native_cli=native-cli; view_wasm=view-wasm
                application=application; native_presentation=native-presentation; gpu=gpu; browser=browser
                blender_package=blender-package; runtime_package=runtime-package
                if [[ $hosted == true ]]; then windows=native-windows; windows_presentation=presentation-windows; blender_viewport=blender-viewport; fi
                continue ;;
            tests/solve-streams.py|src/authoring/shuttle.kex) workers=blood-workers; continue ;;
        esac
        # Inputs of the binding oracle and the world/transport publication check.
        case "$path" in
            src/authoring/view-*.ts|scripts/build-view-wasm.sh|\
            src/authoring/first-drop.kex|src/authoring/geometric-handoff.kex|\
            src/authoring/prescriptions.ts|\
            src/trajectory/motion-types.ts|src/trajectory/observation.fixture.ts|\
            src/trajectory/trajectory.ts|src/trajectory/transport.ts|\
            src/path/path.ts|src/path/segments.ts|src/path/view.ts|\
            src/timeline/lanes.ts|src/timeline/observations.ts|src/playback.ts|src/presentation.ts|src/ride.ts|\
            src/rider-view.ts|src/transport.ts|src/view-scene.check.ts|src/world.ts|tests/preload.ts) view_wasm=view-wasm ;;
        esac
        # Capture shares edit state and staging; the viewer shares Get serialization.
        case "$path" in
            scripts/build-native-cli.sh|bin/kexedit|scripts/native-inspection.ts|tests/native-host-view.ts|\
            src/authoring/presentation-companion.ts|src/authoring/capture.ts|src/authoring/host-view*.ts)
                native_presentation=native-presentation ;;
        esac
        case "$path" in
            src/authoring/first-drop.kex|\
            oracle/rust-core/compare.ts|oracle/rust-core/canonical/*.kex|\
            tests/native-cli.ts) native_cli=native-cli ;;
        esac
        case "$path" in
            src/authoring/first-drop.kex|src/authoring/stalled.kex|oracle/rust-core/canonical/*.kex|\
            blender/extension/*|blender/build.sh|blender/native.py|blender/check.py|blender/check-native.py|\
            blender/native-expectations.json.gz) workers=blood-workers; blender_package=blender-package ;;
        esac
        # Archive inputs overlap the editor and Path; keep those consumers' routes too.
        case "$path" in
            src/track/blitz.ts|src/track/paint-arc.kex|src/track/assets/*.json|\
            src/path/path.ts|src/trajectory/trajectory.ts) runtime_package=runtime-package ;;
        esac
        case "$path" in
            blender/README.md|blender/check-viewport.py|blender/check-installed.sh|blender/extension/*|blender/build.sh|\
            blender/native.py|blender/check.py|blender/check-native.py|blender/native-expectations.json.gz) ;;
            src/track/fixture.ts) application=application; gpu=gpu ;;
            src/track/blitz.ts|src/track/mesh.ts|src/track/view.ts|src/track/wall-frames.ts|src/track/wall-gpu.ts|\
            src/track/assets/*.json) application=application; gpu=gpu; browser=browser ;;
            src/track/paint-arc.kex) gpu=gpu; browser=browser ;;
            src/authoring/pullout.kex|tests/file-edit.py|tests/live-session.py|docs/driven-preview.kex|\
            docs/cli-contract.md|tests/cli-contract.ts|tests/cli-contract-results.json|\
            tests/native-documents.check.ts|tests/native-launcher.sh) native_cli=native-cli ;;
            scripts/build-native-cli.sh|bin/kexedit|scripts/native-inspection.ts)
                native_cli=native-cli; application=application; browser=browser ;;
            tests/native-host-view.ts|src/authoring/presentation-companion.ts|tests/native-windows.ps1|scripts/windows_blood.py) ;;
            checks-plan.sh|tests/check-selection.sh) ;; # contracts are scheduled by checks.sh
            README.md|docs/*.md|CONTRIBUTING.md|AGENTS.md|\
            oracle/rust-core/*.md|tests/driven-policy/README.md|tests/resolved-march/README.md) ;;
            benchmarks/*) ;; # benchmark data and manual tools do not qualify production code
            oracle/rust-core/view-wasm.check.ts|src/view-scene.check.ts|tests/blood-view.check.ts|\
            oracle/rust-core/*motion-reference.jsonl|oracle/rust-core/saved-ride-release-reference.jsonl) view_wasm=view-wasm ;;
            src/authoring/view-module-headless.ts) application=application; gpu=gpu ;;
            src/authoring/view-*.ts|scripts/build-view-wasm.sh) application=application; gpu=gpu; browser=browser ;;
            src/testing/legacy-ride.ts|src/testing/sampled-ride.ts|src/testing/*-scene.ts) application=application; gpu=gpu ;;
            src/authoring/saved-input.ts|src/timeline/*.test.ts) application=application ;;
            src/authoring/*.gpu.test.ts) application=application; gpu=gpu ;;
            tests/preload.ts) core=blood-core; application=application; gpu=gpu ;;
            src/authoring/preload.ts) printf '%s\n' "$all"; return ;;
            tests/driven-policy/*|tests/resolved-march/*) core=blood-core; focus=focus ;;
            oracle/rust-core/canonical/straight.kex) application=application; gpu=gpu ;;
            oracle/rust-core/canonical/manual.kex) browser=browser ;;
            oracle/rust-core/canonical/*) ;;
            oracle/rust-core/*) core=blood-core; focus=focus ;;
            src/*.gpu.test.ts) application=application; gpu=gpu ;;
            src/trajectory/*.test.ts|src/path/*.test.ts) focus=focus ;;
            src/*.test.ts) application=application ;;
            src/path/*.fixture.ts) focus=focus ;;
            src/trajectory/*.ts|src/path/path.ts)
                core=blood-core; application=application; gpu=gpu; browser=browser ;;
            tests/native-cli.ts) application=application; gpu=gpu; browser=browser ;;
            tests/headless-device.test.ts) application=application ;;
            tests/headless-device.ts) application=application; gpu=gpu; browser=browser ;;
            tests/capture-device-companion.ts) gpu=gpu ;;
            tests/check-host-browser.ts) ;; # Hosted browser entry point only
            tests/*.e2e.ts|tests/ride-fixture.ts|playwright.config.ts) browser=browser ;;
            src/authoring/geometric-handoff.kex)
                native_cli=native-cli; application=application; gpu=gpu; browser=browser ;;
            src/authoring/*.ts)
                core=blood-core; application=application; gpu=gpu; browser=browser ;;
            src/*.svelte|src/*.css|src/path/*.ts|src/timeline/*.ts|src/authoring/*.kex|\
            src/main.ts|src/page-subject.ts|src/ride.ts|src/world.ts|src/playback.ts|src/transport.ts|\
            src/presentation.ts|src/rider-view.ts|src/capability.ts|src/ride-selection.ts)
                application=application; gpu=gpu; browser=browser ;;
            *) printf '%s\n' "$all"; return ;;
        esac
    done
    printf '%s\n' "$core $workers $native_cli $view_wasm ${application:-$focus} $native_presentation $gpu $browser $blender_package $runtime_package $windows $windows_presentation $blender_viewport"
}
