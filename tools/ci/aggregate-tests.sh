#!/usr/bin/env bash
# Run independent validation groups to completion and print all failures together.
# Deliberately avoid set -e: a failed command must not skip later checks.
set -uo pipefail

LOG_DIR="${RUNNER_TEMP:-${TMPDIR:-/tmp}}/honeydew-aggregate"
mkdir -p "$LOG_DIR"

declare -a LABELS=()
declare -a STATUSES=()
declare -a LOGS=()

run_check() {
    local label="$1"
    local id="$2"
    shift 2
    local log="$LOG_DIR/$id.log"
    local status=0

    echo "::group::$label"
    echo "Running: $*"
    if timeout --kill-after=30s 1800s "$@" >"$log" 2>&1; then
        status=0
        echo "PASS: $label"
    else
        status=$?
        echo "FAIL ($status): $label"
    fi
    echo "::endgroup::"

    LABELS+=("$label")
    STATUSES+=("$status")
    LOGS+=("$log")
}

run_check "Aggregate script shell syntax" "shell-syntax" bash -n tools/ci/aggregate-tests.sh
run_check "Rust formatting" "format" cargo fmt --check
run_check "Workspace compile (all targets)" "workspace-check" cargo check --workspace --all-targets --locked
run_check "Openverse API adapter tests" "openverse-adapter" cargo test --no-fail-fast -p honeydew --lib content::openverse --locked -- --test-threads=1 --nocapture
run_check "Wikimedia Commons adapter tests" "wikimedia-adapter" cargo test --no-fail-fast -p honeydew --lib content::wikimedia --locked -- --test-threads=1 --nocapture
run_check "Internet Archive adapter tests" "archive-adapter" cargo test --no-fail-fast -p honeydew --lib content::internet_archive --locked -- --test-threads=1 --nocapture
run_check "ccMixter adapter tests" "ccmixter-adapter" cargo test --no-fail-fast -p honeydew --lib content::ccmixter --locked -- --test-threads=1 --nocapture
run_check "Shared sound metadata and licence tests" "sound-metadata" cargo test --no-fail-fast -p honeydew --lib content::sounds --locked -- --test-threads=1 --nocapture
run_check "Downloaded sample import and provenance tests" "sample-import" cargo test --no-fail-fast -p honeydew --lib project_files::samples --locked -- --test-threads=1 --nocapture
run_check "Honeydew Sounds multi-provider UI and worker tests" "sounds-ui" cargo test --no-fail-fast -p honeydew --lib honeydew_sounds --locked -- --test-threads=1 --nocapture
# Keep this feature's algorithmic regressions separate in the final all-checks report.
run_check "Analyzer pitch-to-MIDI conversion regressions" "analyzer-pitch-midi" cargo test --no-fail-fast -p honeydew --lib panels::fx::analyzer::pitch_midi_tests --locked -- --test-threads=1 --nocapture
run_check "Audio crate unit tests" "audio-unit" cargo test --no-fail-fast -p honeydew-audio --lib --locked -- --test-threads=1
run_check "Audio crate integration tests" "audio-integration" cargo test --no-fail-fast -p honeydew-audio --tests --locked -- --test-threads=1
run_check "Application crate unit tests" "app-unit" cargo test --no-fail-fast -p honeydew --lib --locked -- --test-threads=1
run_check "Application crate integration tests" "app-integration" cargo test --no-fail-fast -p honeydew --tests --locked -- --test-threads=1
run_check "Workspace documentation tests" "doc-tests" cargo test --no-fail-fast --workspace --doc --locked -- --test-threads=1
run_check "Workspace Clippy (all targets)" "clippy" cargo clippy --workspace --all-targets --locked -- -D warnings
run_check "Honeydew content-tool tests" "content-tool" cargo test --no-fail-fast --manifest-path tools/content-build/Cargo.toml --locked -- --test-threads=1

failed=0
{
    echo "## Aggregate validation report"
    echo
    echo "| Validation group | Result | Exit code |"
    echo "|---|---:|---:|"
    for i in "${!LABELS[@]}"; do
        if [[ "${STATUSES[$i]}" -eq 0 ]]; then
            result="PASS"
        else
            result="FAIL"
            failed=$((failed + 1))
        fi
        echo "| ${LABELS[$i]} | $result | ${STATUSES[$i]} |"
    done
    echo
    echo "**Failed groups: $failed / ${#LABELS[@]}**"
    echo "Full logs are attached as the aggregate-validation-logs artifact."
} >> "${GITHUB_STEP_SUMMARY:-/dev/null}"

if [[ "$failed" -gt 0 ]]; then
    echo
    echo "================ ALL VALIDATION FAILURES ================"
    for i in "${!LABELS[@]}"; do
        if [[ "${STATUSES[$i]}" -ne 0 ]]; then
            echo
            echo "===== ${LABELS[$i]} (exit ${STATUSES[$i]}) ====="
            grep -nE '(^error:|error\[|FAILED|failures:|test result:|could not compile|warning:)' "${LOGS[$i]}" || {
                echo "No standard diagnostic marker found; final log output:"
                tail -n 100 "${LOGS[$i]}"
            }
            echo "Complete log: ${LOGS[$i]}"
        fi
    done
    echo "========================================================="
    exit 1
fi

echo "All ${#LABELS[@]} aggregate validation groups passed."
