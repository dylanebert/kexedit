# Sourced by checks.sh; reads NUL-separated changed paths from Git.
# Local routes name blocking checks, not the consumers that qualify a change.
select_local_checks() {
    local path kernel= authoring= static= selection=
    while IFS= read -r -d '' path; do
        case "$path" in
            checks-plan.sh|tests/check-selection.sh) ;;
            README.md|CONTRIBUTING.md|AGENTS.md|docs/*.md|*/README.md) ;;
            src/trajectory/kernel/*.rs|src/trajectory/kernel/Cargo.*|\
            tests/resolved-march/*|tests/driven-policy/*|oracle/rust-core/policy-targets.check.ts|\
            oracle/rust-core/publication-targets.check.ts) kernel=kernel-local ;;
            docs/driven-preview.kex|src/authoring/rust/*|scripts/build-native-cli.sh|bin/kexedit|\
            scripts/build-view-wasm.sh|scripts/view-rustc.sh) authoring=authoring-unit ;;
            src/authoring/legacy_keys.rs|src/authoring/legacy_regions.rs)
                kernel=kernel-local; authoring=authoring-unit ;;
            src/*.ts|src/*.svelte|src/*.css|tests/*.ts|oracle/*.ts|\
            vite.config.ts|playwright.config.ts|index.html|package.json|bun.lock|bunfig.toml|tsconfig.json) static=static ;;
            *) selection=selection; static=static ;;
        esac
    done
    printf '%s\n' "$selection $kernel $authoring $static"
}

select_checks() {
    local path release_benchmark= kernel= authoring= native_cli= native_presentation= view_wasm= focus= application= gpu= browser= blender_package= runtime_package=
    local windows= windows_presentation= blender_viewport=
    while IFS= read -r -d '' path; do
        case "$path" in
            src/authoring/rust/src/bin/kexedit-solve.rs|src/track/kexedit-blitz.ts|src/track/assets/*-LICENSE.md|\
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
                src/authoring/rust/Cargo.*|src/authoring/rust/src/bin/kexedit_view.rs|\
                src/authoring/first-drop.kex|src/*.svelte|src/*.css|\
                src/main.ts|src/page-subject.ts|src/capability.ts|src/world.ts|src/ride.ts|\
                src/ride-selection.ts|src/playback.ts|src/transport.ts|src/presentation.ts|src/rider-view.ts|\
                src/path/path.ts|src/path/segments.ts|src/path/view.ts|src/timeline/*.ts|\
                src/track/blitz.ts|src/track/mesh.ts|src/track/view.ts|src/track/wall-frames.ts|src/track/wall-gpu.ts|src/track/assets/*.json|\
                src/trajectory/trajectory.ts|src/trajectory/transport.ts|src/authoring/prescriptions.ts)
                    windows_presentation=presentation-windows ;;
            esac
            case "$path" in
                docs/driven-preview.kex|src/authoring/rust/examples/pullout.kex|\
                docs/cli-contract.md|tests/cli-contract.ts|tests/cli-contract-results.json|tests/native-documents.check.ts|\
                oracle/rust-core/compare.ts|oracle/rust-core/canonical/*.kex|\
                tests/native-cli.ts|scripts/native-inspection.ts|\
                src/authoring/first-drop.kex|src/authoring/geometric-handoff.kex|\
                src/authoring/rust/Cargo.*|src/trajectory/kernel/Cargo.*|scripts/test-named.sh|\
                src/authoring/rust/src/edit.rs|src/authoring/rust/src/save.rs|\
                src/authoring/rust/src/lane_document.rs|src/authoring/rust/src/state.rs|\
                src/authoring/rust/src/json.rs|src/authoring/rust/src/envelope.rs|\
                src/authoring/rust/src/saved_ride.rs|src/authoring/rust/src/lib.rs|\
                src/authoring/rust/src/bin/kexedit/file_edit.rs|src/authoring/rust/src/bin/kexedit/help.rs|\
                src/authoring/rust/src/bin/kexedit/inspect.rs|src/authoring/rust/src/bin/kexedit/main.rs|\
                src/authoring/rust/src/bin/kexedit/offset.rs|\
                src/authoring/rust/tests/windows_file.rs) windows=native-windows ;;
            esac
        fi
        # The short workload fixture also keeps its usual routes below.
        case "$path" in
            src/authoring/first-drop.kex) release_benchmark=release-benchmark ;;
        esac
        # Inputs of the binding oracle and the world/transport publication check.
        case "$path" in
            src/authoring/rust/src/bin/kexedit/*) ;;
            src/authoring/rust/src/*|src/authoring/rust/Cargo.*|src/authoring/legacy_keys.rs|\
            src/authoring/legacy_regions.rs|src/trajectory/kernel/*.rs|src/trajectory/kernel/Cargo.*|\
            src/authoring/view-*.ts|oracle/rust-core/view-wasm.check.ts|scripts/build-view-wasm.sh|scripts/view-rustc.sh|\
            oracle/rust-core/saved-ride-release-reference.jsonl|oracle/rust-core/v[56]-motion-reference.jsonl|\
            oracle/rust-core/v1-v4-motion-reference.jsonl|src/authoring/first-drop.kex|src/authoring/geometric-handoff.kex|\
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
            src/authoring/presentation-companion.ts|src/authoring/capture.ts|src/authoring/host-view*.ts|\
            src/authoring/rust/src/bin/kexedit/main.rs|src/authoring/rust/src/bin/kexedit/live.rs|\
            src/authoring/rust/src/bin/kexedit/capture.rs|src/authoring/rust/src/bin/kexedit/viewer.rs|\
            src/authoring/rust/src/bin/kexedit/presentation.rs|src/authoring/rust/src/bin/kexedit/offset.rs|\
            src/authoring/rust/src/bin/kexedit/directory.rs|src/authoring/rust/src/bin/kexedit/file_edit.rs|\
            src/authoring/rust/src/bin/kexedit/inspect.rs)
                native_presentation=native-presentation ;;
        esac
        # The native CLI links authoring and the motion kernel, not the view ABI.
        case "$path" in
            src/authoring/rust/src/bin/kexedit_view.rs) ;;
            src/authoring/rust/src/*|src/authoring/rust/Cargo.*|src/authoring/legacy_keys.rs|\
            src/authoring/legacy_regions.rs|src/trajectory/kernel/*.rs|src/trajectory/kernel/Cargo.*|\
            src/authoring/first-drop.kex|\
            oracle/rust-core/compare.ts|oracle/rust-core/canonical/*.kex|\
            tests/native-cli.ts) native_cli=native-cli ;;
        esac
        case "$path" in
            src/authoring/rust/src/bin/kexedit/file_edit.rs) blender_package=blender-package ;;
            src/authoring/rust/src/bin/*) ;;
            src/authoring/rust/src/*|src/authoring/rust/Cargo.*|src/authoring/legacy_keys.rs|\
            src/authoring/legacy_regions.rs|src/trajectory/kernel/*.rs|src/trajectory/kernel/Cargo.*|\
            src/authoring/first-drop.kex|src/authoring/stalled.kex|oracle/rust-core/canonical/*.kex|\
            blender/extension/*|blender/build.sh|blender/native.py|blender/check.py|blender/check-native.py|\
            blender/native-expectations.json.gz) blender_package=blender-package ;;
        esac
        # Archive inputs overlap the editor and Path; keep those consumers' routes too.
        case "$path" in
            src/authoring/rust/src/bin/*|src/authoring/rust/src/ffi.rs) ;;
            src/authoring/rust/src/*|src/authoring/rust/Cargo.*|src/authoring/legacy_keys.rs|\
            src/authoring/legacy_regions.rs|src/trajectory/kernel/*.rs|src/trajectory/kernel/Cargo.*|\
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
            src/authoring/rust/src/bin/kexedit/*|src/authoring/rust/tests/live_socket.rs|docs/driven-preview.kex|\
            docs/cli-contract.md|tests/cli-contract.ts|tests/cli-contract-results.json|\
            tests/native-documents.check.ts|tests/native-launcher.sh) native_cli=native-cli ;;
            scripts/build-native-cli.sh|bin/kexedit|scripts/native-inspection.ts)
                native_cli=native-cli; application=application; browser=browser ;;
            tests/native-host-view.ts|src/authoring/presentation-companion.ts|\
            src/authoring/rust/tests/windows_file.rs|scripts/test-named.sh) ;;
            checks-plan.sh|tests/check-selection.sh) ;; # contracts are scheduled by checks.sh
            README.md|docs/*.md|CONTRIBUTING.md|AGENTS.md|\
            oracle/rust-core/*.md|tests/driven-policy/README.md|tests/resolved-march/README.md) ;;
            benchmarks/rust-core/check-release.sh|benchmarks/rust-core/generate.ts|benchmarks/rust-core/release.ts|\
            benchmarks/rust-core/workloads.ts|\
            benchmarks/rust-core/release/.gitignore|benchmarks/rust-core/release/Cargo.*|\
            benchmarks/rust-core/release/src/*) release_benchmark=release-benchmark ;;
            benchmarks/*) ;; # benchmark data and manual tools do not qualify production code
            oracle/rust-core/view-wasm.check.ts|src/view-scene.check.ts) ;;
            src/authoring/view-module-headless.ts) application=application; gpu=gpu ;;
            src/authoring/view-*.ts|scripts/build-view-wasm.sh|scripts/view-rustc.sh) application=application; gpu=gpu; browser=browser ;;
            src/testing/legacy-ride.ts|src/testing/sampled-ride.ts|src/testing/*-scene.ts) application=application; gpu=gpu ;;
            src/authoring/saved-input.ts|src/timeline/*.test.ts) application=application ;;
            src/authoring/*.gpu.test.ts) application=application; gpu=gpu ;;
            tests/preload.ts) kernel=kernel; authoring=authoring-rust; application=application; gpu=gpu ;;
            src/authoring/preload.ts) printf '%s\n' "$all"; return ;;
            src/authoring/rust/examples/pullout.kex) authoring=authoring-rust; native_cli=native-cli ;;
            src/authoring/rust/*|oracle/rust-core/saved-ride.check.ts|oracle/rust-core/v1-v4-motion-reference.jsonl|\
            oracle/rust-core/v[56]-motion-reference.jsonl|oracle/rust-core/legacy-key-*.tsv) authoring=authoring-rust ;;
            src/authoring/legacy_keys.rs|src/authoring/legacy_regions.rs)
                kernel=kernel; authoring=authoring-rust; focus=focus ;;
            # Rust changes qualify both release targets.
            src/trajectory/kernel/*.rs|src/trajectory/kernel/Cargo.toml|src/trajectory/kernel/Cargo.lock) kernel=kernel ;;
            src/authoring/*.rs|\
            tests/driven-policy/*|tests/resolved-march/*|oracle/rust-core/execution*|\
            oracle/rust-core/check-execution-*|oracle/rust-core/*spatial-*) kernel=kernel; focus=focus ;;
            oracle/rust-core/canonical/straight.kex)
                kernel=kernel; authoring=authoring-rust; application=application; gpu=gpu ;;
            oracle/rust-core/*)
                kernel=kernel; authoring=authoring-rust; focus=focus ;;
            src/*.gpu.test.ts) application=application; gpu=gpu ;;
            src/trajectory/*.test.ts|src/path/*.test.ts) focus=focus ;;
            src/*.test.ts) application=application ;;
            src/path/*.fixture.ts) focus=focus ;;
            src/trajectory/*.ts|src/path/path.ts)
                kernel=kernel; application=application; gpu=gpu; browser=browser ;;
            tests/native-cli.ts) application=application; gpu=gpu; browser=browser ;;
            tests/headless-device.test.ts) application=application ;;
            tests/headless-device.ts) application=application; gpu=gpu; browser=browser ;;
            tests/capture-device-companion.ts) gpu=gpu ;;
            tests/check-host-browser.ts) ;; # Hosted browser entry point only
            tests/*.e2e.ts|tests/ride-fixture.ts|playwright.config.ts) browser=browser ;;
            src/authoring/geometric-handoff.kex)
                authoring=authoring-rust; native_cli=native-cli; application=application; gpu=gpu; browser=browser ;;
            src/authoring/*.ts)
                kernel=kernel; application=application; gpu=gpu; browser=browser ;;
            src/*.svelte|src/*.css|src/path/*.ts|src/timeline/*.ts|src/authoring/*.kex|\
            src/main.ts|src/page-subject.ts|src/ride.ts|src/world.ts|src/playback.ts|src/transport.ts|\
            src/presentation.ts|src/rider-view.ts|src/capability.ts|src/ride-selection.ts)
                application=application; gpu=gpu; browser=browser ;;
            *) printf '%s\n' "$all"; return ;;
        esac
    done
    printf '%s\n' "$release_benchmark $kernel $authoring $native_cli $view_wasm ${application:-$focus} $native_presentation $gpu $browser $blender_package $runtime_package $windows $windows_presentation $blender_viewport"
}
