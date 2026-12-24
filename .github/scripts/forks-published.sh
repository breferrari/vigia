#!/bin/sh
# Fails unless every fork under `vendor/` that is published under its own name
# is on crates.io at the version vendored, since `cargo publish --workspace`
# cannot publish them and a release builds and ships before it reaches that.
#
# Usage: forks-published.sh [root]   REGISTRY overrides https://static.crates.io
set -eu

root=${1:-$(git rev-parse --show-toplevel)}
registry=${REGISTRY:-https://static.crates.io}
retry='--retry 3'
# With --retry, curl 8.14.1 on macOS exits 0 for a file that is not there.
case $registry in file://*) retry= ;; esac
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

field() { sed -n "s/^$1 = \"\(.*\)\"$/\1/p" "$2" | head -1; }

# Each fork, and an edge from each fork it depends on, so tsort lists a fork
# after what it needs.
for dir in "$root"/vendor/*/; do
  dir=${dir%/}
  [ -d "$dir/patches" ] || continue
  fork=$(field name "$dir/Cargo.toml")
  base=$(sed -n 's/^Base: `\([^`]*\)`.*/\1/p' "$dir/PATCHES.md")
  # A fork under upstream's own name is a [patch] and published by nobody.
  [ "$fork" != "$base" ] || continue
  echo "$fork $(basename "$dir")" >>"$work/forks"
  echo "$fork $fork" >>"$work/edges"
  for dep in $(sed -n 's/^package = "\(.*\)"$/\1/p' "$dir/Cargo.toml"); do
    echo "$dep $fork" >>"$work/edges"
  done
done

failed=0
[ -s "$work/edges" ] || exit 0
for fork in $(tsort "$work/edges"); do
  dir=$(sed -n "s/^$fork //p" "$work/forks")
  [ -n "$dir" ] || continue
  version=$(field version "$root/vendor/$dir/Cargo.toml")
  url="$registry/crates/$fork/$fork-$version.crate"
  rc=0
  # shellcheck disable=SC2086
  code=$(curl -sSL $retry -o /dev/null -w '%{http_code}' "$url" 2>/dev/null) || rc=$?
  # A `file://` registry, as in the test, answers no HTTP status.
  case $registry in file://*) [ "$rc $code" != "0 000" ] || code=200 ;; esac
  case "$rc $code" in
    "0 200") echo "$fork $version is on crates.io" ;;
    "37 "* | *" 403" | *" 404")
      echo "::error::publish $fork $version first: cargo publish --manifest-path vendor/$dir/Cargo.toml"
      failed=1
      ;;
    *)
      echo "::error::could not ask crates.io for $fork $version: curl exit $rc, HTTP $code"
      failed=1
      ;;
  esac
done
exit "$failed"
