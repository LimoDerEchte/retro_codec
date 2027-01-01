#!/usr/bin/env bash
# Runs what CI checks, as far as this computer can. "quick" leaves out packages and sizes.
set -u
cd "$(dirname "$0")/.."
log=$(mktemp)
trap 'rm -f "$log"' EXIT
failed=0

step() {
    local name=$1 start=$SECONDS
    shift
    if "$@" > "$log" 2>&1; then
        echo "ok      $name ($((SECONDS - start)) s)"
    else
        echo "FAILED  $name ($((SECONDS - start)) s)"
        tail -n 60 "$log"
        failed=1
    fi
}

measure=research/measure/Cargo.toml

step "format" cargo fmt --all --check
step "format of the measuring program" cargo fmt --manifest-path $measure --check
step "lints" cargo clippy --workspace --all-targets -- -D warnings
step "lints, all features" cargo clippy --workspace --all-targets --all-features -- -D warnings
step "lints of the measuring program" cargo clippy --release --manifest-path $measure -- -D warnings
step "documentation" env RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --all-features
step "tests, debug" cargo test
step "tests" cargo test --release
step "tests, all features" cargo test --release --all-features
step "examples in the documentation" cargo test --release --all-features --doc -- --include-ignored
step "tests of the tool" env RETRO_CODEC_REQUIRE_FFMPEG=1 cargo test --release -p retro_codec_cli
if [ "${1:-}" != quick ]; then
    step "packages" cargo package --workspace --allow-dirty
    step "sizes" cargo run --release --manifest-path $measure -- --check research/sizes.txt recordings/*.mkv
fi
exit $failed
