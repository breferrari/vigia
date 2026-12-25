#!/bin/sh
# Runs the fuzz targets side by side, or replays one input.
#
# Usage: fuzz.sh <target|all> <seconds>
#        fuzz.sh <target> <file>
set -eu

toolchain=nightly-2026-12-15

[ $# -eq 2 ] || { echo "usage: fuzz.sh <target|all> <seconds|file>" >&2; exit 2; }
case "$2" in
    *[!0-9]*) input=$(realpath "$2") seconds='' ;;
    *) input='' seconds=$2 ;;
esac

# The most MiB one allocation and the whole process may take, and the most
# seconds for one input, which takes about 100 times what it does in a release.
limits() {
    case "$1" in
        raster | svg) echo "-malloc_limit_mb=520 -rss_limit_mb=3072 -timeout=30" ;;
        pdf) echo "-malloc_limit_mb=320 -rss_limit_mb=3072 -timeout=120" ;;
        *) echo "-malloc_limit_mb=64 -rss_limit_mb=1024 -timeout=30" ;;
    esac
}

# The prebuilt cargo-fuzz for Linux defaults to musl, which has no sanitizer.
host=$(rustc "+$toolchain" -vV | sed -n 's/^host: //p')

fuzz() {
    target=$1
    shift
    # shellcheck disable=SC2046
    cargo "+$toolchain" fuzz run --target "$host" "$target" "$@" -- \
        -print_final_stats=1 $(limits "$target") ${seconds:+"-max_total_time=$seconds"}
}

cd "$(dirname "$0")/../.."
# The versions the binary ships, plus what libfuzzer-sys adds.
cp Cargo.lock fuzz/Cargo.lock
if [ -n "$input" ]; then
    fuzz "$1" "$input"
    exit
fi

if [ "$1" = all ]; then
    targets=$(cargo "+$toolchain" fuzz list)
    cargo "+$toolchain" fuzz build --target "$host"
else
    targets=$1
    cargo "+$toolchain" fuzz build --target "$host" "$1"
fi
cargo run --quiet -p xtask --bin seeds -- fuzz/corpus

logs=$(mktemp -d)
trap 'rm -rf "$logs"' EXIT
for target in $targets; do
    fuzz "$target" > "$logs/$target" 2>&1 &
    eval "pid_$target=$!"
done

failed=
for target in $targets; do
    echo "== $target"
    if eval "wait \"\$pid_$target\""; then
        tail -n 12 "$logs/$target"
    else
        failed="$failed $target"
        cat "$logs/$target"
    fi
done
[ -z "$failed" ] || { echo "stopped by a finding:$failed" >&2; exit 1; }
