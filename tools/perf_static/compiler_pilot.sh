#!/usr/bin/env bash
# PERF-STATIC-14: isolated compiler feasibility/evidence, never a release gate.
set -euo pipefail

tool="$1"
work="$2"
case "$tool" in clippy|rapx) ;; *) exit 2 ;; esac
: "${AUDIT_SHA:?exact checked-out SHA required}"
root="$(pwd)"
mkdir -p "$work/report" "$work/src" "$work/cargo"
report="$work/report"
script="$root/tools/perf_static/compiler_report.py"
printf 'status=INCOMPLETE\ntool=%s\nsha=%s\n' "$tool" "$AUDIT_SHA" > "$report/status.txt"
start=$SECONDS
trap 'rc=$?; printf "exit=%s\nwall_seconds=%s\n" "$rc" "$((SECONDS-start))" >> "$report/status.txt"' EXIT
[[ "$AUDIT_SHA" =~ ^[0-9a-f]{40}$ ]]
test "$(git rev-parse HEAD)" = "$AUDIT_SHA"

# Private, disposable runner directories; never analyze a moving ref.
git archive "$AUDIT_SHA" | tar -xf - -C "$work/src"
export CARGO_HOME="$work/cargo"
export CARGO_TERM_COLOR=never SQLX_OFFLINE=true
export CARGO_BUILD_JOBS=2 CARGO_INCREMENTAL=0
unset RUSTFLAGS CARGO_ENCODED_RUSTFLAGS RUSTC_WRAPPER RUSTC_WORKSPACE_WRAPPER
cd "$work/src"
sha256sum Cargo.lock > "$report/lock.sha256"
packages=(tor-storage tor-imports tor-ingest tor-recommendations)

if [[ "$tool" == clippy ]]; then
    channel="$(python3 -c 'import tomllib; print(tomllib.load(open("rust-toolchain.toml", "rb"))["toolchain"]["channel"])')"
    rustup toolchain install "$channel" --profile minimal --component clippy
    rustc +"$channel" -Vv > "$report/rustc.txt"
    cargo +"$channel" clippy --version > "$report/version.txt"
    clippy-driver +"$channel" -W help > "$report/lint-catalog.txt"
    python3 "$script" lints > "$report/selected-lints.txt"
    mapfile -t lints < "$report/selected-lints.txt"
    test "${#lints[@]}" -eq 8
    flags=()
    for lint in "${lints[@]}"; do
        # Unknown or renamed selected lints must not silently look like zero findings.
        grep -Eq "^[[:space:]]*clippy::${lint//_/-}[[:space:]]" "$report/lint-catalog.txt"
        flags+=("-Wclippy::$lint")
    done

    mkdir -p "$work/control/src"
    cat > "$work/control/Cargo.toml" <<'EOF'
[package]
name = "compiler-pilot-control"
version = "0.1.0"
edition = "2024"
[workspace]
EOF
    cat > "$work/control/src/lib.rs" <<'EOF'
use std::fmt::Write;
pub fn positive(out: &mut String, number: u64) {
    out.push_str(&format!("{number}"));
}
pub fn negative(out: &mut String, number: u64) {
    write!(out, "{number}").unwrap();
}
EOF
    (
        cd "$work/control"
        export CARGO_TARGET_DIR="$work/control-target"
        cargo +"$channel" generate-lockfile --offline
        cargo +"$channel" metadata --locked --offline --no-deps --format-version 1 > "$report/control-metadata.json"
        cargo +"$channel" clippy --locked --offline --lib --message-format=json \
            -- "${flags[@]}" --cap-lints warn > "$report/control.jsonl" 2> "$report/control.stderr"
        python3 "$script" clippy "$report/control.jsonl" "$report/control-metadata.json" \
            "$report/control.json" compiler-pilot-control --control
    )

    export CARGO_TARGET_DIR="$work/tor-target"
    cargo +"$channel" fetch --locked
    cargo +"$channel" metadata --locked --offline --no-deps --format-version 1 > "$report/metadata.json"
    args=()
    for package in "${packages[@]}"; do args+=(-p "$package"); done
    cargo +"$channel" clippy --locked --offline --lib --all-features \
        "${args[@]}" --message-format=json \
        -- "${flags[@]}" --cap-lints warn > "$report/clippy.jsonl" 2> "$report/clippy.stderr"
    python3 "$script" clippy "$report/clippy.jsonl" "$report/metadata.json" \
        "$report/clippy.json" "${packages[@]}"
else
    # Match the upstream v0.10.0 pinned verification job, without overriding
    # TOR's repository toolchain or weakening Cargo's rust-version checks.
    channel=nightly-2026-11-23
    rapx_sha=2980d967097f8ad7d8652186c0825476ab207afe
    z3_dist=z3-5.5.0-x64-glibc-2.43
    z3_sha=fad139a681b8cbf5bb3a26e910238235b4a7a6e4dff592e76dc15321f128740e
    printf 'rapx_commit=%s\nnightly=%s\nz3_sha256=%s\n' "$rapx_sha" "$channel" "$z3_sha" > "$report/tool-pin.txt"
    rustup toolchain install "$channel" --profile minimal --component rustc-dev,rust-src,llvm-tools-preview
    export RUSTUP_TOOLCHAIN="$channel"
    rustc -Vv > "$report/rustc.txt"
    curl --fail --silent --show-error --location --proto '=https' --retry 2 \
        "https://github.com/Z3Prover/z3/releases/download/z3-5.5.0/$z3_dist.zip" \
        -o "$work/$z3_dist.zip"
    printf '%s  %s\n' "$z3_sha" "$work/$z3_dist.zip" | sha256sum --check
    unzip -q "$work/$z3_dist.zip" -d "$work"
    export PKG_CONFIG_PATH="$work/$z3_dist/lib/pkgconfig"
    export RAPX_SYSROOT="$(rustc --print sysroot)"
    export LD_LIBRARY_PATH="$RAPX_SYSROOT/lib:$work/$z3_dist/bin:$work/$z3_dist/lib"
    "$work/$z3_dist/bin/z3" --version > "$report/z3.txt"
    git init -q "$work/upstream"
    git -C "$work/upstream" fetch --depth 1 https://github.com/safer-rust/RAPx.git "$rapx_sha"
    git -C "$work/upstream" checkout --detach FETCH_HEAD
    test "$(git -C "$work/upstream" rev-parse HEAD)" = "$rapx_sha"
    (
        cd "$work/upstream"
        export CARGO_TARGET_DIR="$work/rapx-tool-target"
        cargo fetch --locked
        cargo build --locked --offline --release -p rapx --bins \
            > "$report/rapx-build.stdout" 2> "$report/rapx-build.stderr"
    )
    export PATH="$work/rapx-tool-target/release:$PATH"
    cargo rapx --version > "$report/version.txt"
    grep -F '0.10.0' "$report/version.txt"
    cargo rapx perf --help > "$report/perf-help.txt"
    export RAPX_CLEAN=false RAPX_LOG=INFO

    # Exact upstream control fixture, not a synthetic zero-findings success.
    (
        cd "$work/upstream/rapx/tests/perf/bounds_len"
        export CARGO_TARGET_DIR="$work/control-target"
        export RAPX_REPORT_STATS_DIR="$report/control-stats"
        mkdir -p "$RAPX_REPORT_STATS_DIR"
        cargo generate-lockfile --offline
        cargo rapx perf -- --locked --offline --lib --jobs 2 > "$report/control.log" 2>&1
        python3 "$script" rapx "$RAPX_REPORT_STATS_DIR" "$report/control.log" "$report/control.json" --control
    )

    # Single package per invocation makes primary-library stats attributable.
    # The four packages do not depend on one another. Keep a separate target
    # from the tool/control, sharing only this run's product dependency builds.
    export CARGO_TARGET_DIR="$work/tor-target"
    cargo fetch --locked
    for package in "${packages[@]}"; do
        export RAPX_REPORT_STATS_DIR="$report/$package-stats"
        mkdir -p "$RAPX_REPORT_STATS_DIR"
        cargo rapx perf -- --locked --offline --lib --jobs 2 -p "$package" \
            > "$report/$package.log" 2>&1
        python3 "$script" rapx "$RAPX_REPORT_STATS_DIR" "$report/$package.log" "$report/$package.json"
    done
fi
sha256sum --check "$report/lock.sha256"
# Source and production lock are never rewritten to make an analyzer pass.
test "$(git -C "$root" rev-parse HEAD)" = "$AUDIT_SHA"
printf 'status=MEASURED\ntool=%s\nsha=%s\n' "$tool" "$AUDIT_SHA" > "$report/status.txt"
