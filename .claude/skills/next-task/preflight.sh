#!/bin/sh
# next-task pre-flight: does the spec still agree with the backlog, and is the
# task free.
#
# Everything reads from an explicit git ref (default origin/main), never the
# working tree. A task's fields are read from its file's front matter, so only
# the last check needs Node.
#
# Exit: 0 clean, 1 any mechanical finding. Checks 0 and 4 are printed for
# reading and never counted.
#
# Test seams, never set in a real run: PREFLIGHT_SPEC_FILE and
# PREFLIGHT_BACKLOG_DIR substitute local files for the ref's copies,
# PREFLIGHT_REFS_FILE the worktrees and branches, PREFLIGHT_STATUS the status
# Backlog.md reports for the task across branches, and PREFLIGHT_BEFORE the
# invariants that predate the backlog.
#
# Usage: preflight.sh [task number]. Check 5 runs only when given the task.
set -u
TAKEN="${1:-}"
case "$TAKEN" in *[!0-9]*) echo "usage: preflight.sh [task number]" >&2; exit 2 ;; esac
REF="${PREFLIGHT_REF:-origin/main}"
findings=0
say() { printf '%s\n' "$1"; }
hit() { printf '  DRIFT %s\n' "$1"; findings=$((findings + 1)); }
ok() { printf '  ok    %s\n' "$1"; }
# report FILE MESSAGE: the findings a check wrote, or the message when none.
report() {
  if [ -s "$1" ]; then cat "$1"; findings=$((findings + $(wc -l < "$1"))); else ok "$2"; fi
}

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

if [ -z "${PREFLIGHT_SPEC_FILE:-}${PREFLIGHT_BACKLOG_DIR:-}" ]; then
  git fetch -q origin 2>/dev/null || true
fi
if [ -n "${PREFLIGHT_SPEC_FILE:-}" ]; then cp "$PREFLIGHT_SPEC_FILE" "$tmp/spec.md"
else
  # Section order, so the slice of §10 below ends where §11 starts.
  for part in .specify/memory/constitution.md backlog/docs/Open-questions.md specs/011-behaviour/spec.md; do
    git show "$REF:$part" || exit 2
  done > "$tmp/spec.md" || exit 2
fi
if [ -n "${PREFLIGHT_BACKLOG_DIR:-}" ]; then BACKLOG="$PREFLIGHT_BACKLOG_DIR"
else
  git cat-file -e "$REF:backlog" || exit 2
  git archive "$REF" backlog | tar -x -C "$tmp" || exit 2
  BACKLOG="$tmp/backlog"
fi

# One line per task: id, status, milestone, title. Only the front matter is
# read, so a body that quotes a field changes nothing.
# One awk for every file: a process per task is most of the run. Backlog.md
# folds a long title onto the lines after `title: >-`.
: > "$tmp/tasks.tsv"
set -- "$BACKLOG"/tasks/*.md "$BACKLOG"/completed/*.md
for f; do [ -f "$f" ] && set -- "$@" "$f"; shift; done
[ $# -gt 0 ] && awk '
  function row() { if (id != "") printf "%s\t%s\t%s\t%s\n", id, status, (ms == "" ? "NONE" : ms), title }
  { sub(/\r$/, "") }
  FNR == 1 { row(); id = status = ms = title = ""; on = ($0 == "---"); next }
  on && $0 == "---" { on = 0 }
  on && /^id: / { id = toupper(substr($0, 5)) }
  on && /^status: / { status = substr($0, 9) }
  on && /^milestone: / { ms = substr($0, 12) }
  on && fold && /^[ \t]/ { sub(/^[ \t]+/, ""); title = title (title == "" ? "" : " ") $0; next }
  on { fold = 0 }
  on && /^title: / { title = substr($0, 8); if (title ~ /^[>|][-+]?$/) { fold = 1; title = "" } }
  END { row() }' "$@" > "$tmp/tasks.tsv"

grep -oE '^\| \*\*I[0-9]+[a-z]?\*\*' "$tmp/spec.md" | grep -oE 'I[0-9]+[a-z]?' | sort -u > "$tmp/spec-invariants.txt"
B='(^|[^A-Za-z0-9])'; A='([^A-Za-z0-9]|$)'

# 0. Machine state. A measurement window in flight on this machine means two
# instruments would measure each other — the soak workflow's own concurrency
# rule, applied locally. A soak log touched in the last ten minutes is the
# cheapest evidence of one; this fires rarely and loudly, and it is advisory
# because it is not tracker drift: the pass decides what to defer (release-tier
# timing runs, above all), the check only makes the claim visible. It exists
# because a 24-hour window was once recorded only in a commit message, and a
# parallel session ruled the same run unauthorised while it was in flight.
# Every worktree's target/ is swept, not this one's: sessions run in per-task
# worktrees, a soak runs in whichever one launched it, and a check that only
# looked beside itself would miss the one machine-level fact it exists to see.
# The signal is the PROCESS, not a log's mtime. The first version watched for a
# soak log touched in the last ten minutes, and the real soak falsified it
# within the hour: libtest prints its over-60-seconds notice once and then the
# log sits silent for the whole window, so a 24-hour run in flight showed a
# 69-minute-old file while its test process had 1,336 CPU-seconds on the clock.
# A check that can say "ok" while the window runs is worse than none. The test
# binary is named soak-<hash>, which is what both probes match.
say "0. machine state:"
soak_proc=""
if command -v tasklist >/dev/null 2>&1; then
  tasklist 2>/dev/null | grep -qiE '^soak-' && soak_proc="yes"
elif command -v pgrep >/dev/null 2>&1; then
  pgrep -f '[/\\]soak-[0-9a-f]' >/dev/null 2>&1 && soak_proc="yes"
fi
if [ -n "$soak_proc" ]; then
  say "  CLAIMED a soak test process is running on this machine."
  say "          Defer release-tier timing runs; check the window's task for when it ends."
else
  say "  ok    no measurement window in flight"
fi

# The invariants in the default landed before the backlog existed. Closed
# issues name them, and no task ever will.
say "1. untracked: spec invariants no task title names:"
{ cut -f4 "$tmp/tasks.tsv"; printf '%s\n' "${PREFLIGHT_BEFORE-I1 I2a I2b I3 I4 I5 I6 I7 I8 I9 I10}"; } > "$tmp/named.txt"
while IFS= read -r inv; do
  grep -qE "${B}${inv}${A}" "$tmp/named.txt" || printf '  DRIFT %s is declared by the spec and no task title names it\n' "$inv"
done < "$tmp/spec-invariants.txt" > "$tmp/untracked.out"
report "$tmp/untracked.out" "every declared invariant is named"

say "2. orphan: open task titles naming an invariant the spec no longer declares:"
awk -F'\t' '$2 != "Done"' "$tmp/tasks.tsv" | cut -f4 | tr -c 'A-Za-z0-9\n' '\n' | grep -xE 'I[0-9]+[a-z]?' | sort -u > "$tmp/task-invariants.txt"
while IFS= read -r inv; do
  grep -qxF "$inv" "$tmp/spec-invariants.txt" || printf '  DRIFT an open task names %s and the spec no longer declares it\n' "$inv"
done < "$tmp/task-invariants.txt" > "$tmp/orphan.out"
report "$tmp/orphan.out" "no open task names a retired invariant"

say "3. unfiled: open tasks with no milestone:"
awk -F'\t' '$2 != "Done" && $3 == "NONE" { printf "  DRIFT %s has no milestone: %s\n", $1, $4 }' "$tmp/tasks.tsv" > "$tmp/unfiled.out"
report "$tmp/unfiled.out" "every open task has a milestone"

say "4. judgment: open spec §10 bullets (read these; ordering language means a blocker):"
sed -n '/^## 10\./,/^## 11\./p' "$tmp/spec.md" | grep -E '^- \[ \]' | cut -c1-160 | sed 's/^/  /'

# A session holds a task on its branch before main says so: the claim is a
# commit on `task-<n>-<slug>`, and main changes only at the merge.
if [ -n "$TAKEN" ]; then
  say "5. in flight: another session's work on VIGIA-$TAKEN:"
  if [ -n "${PREFLIGHT_REFS_FILE:-}" ]; then cp "$PREFLIGHT_REFS_FILE" "$tmp/refs.txt"
  else
    { git worktree list --porcelain | awk '/^worktree / { w = substr($0, 10) } /^branch refs\/heads\// { print "worktree " w " on " substr($0, 19) }'
      git branch -a --format='branch %(refname:short)'; } > "$tmp/refs.txt"
  fi
  grep -E "(^|[^a-z])task-${TAKEN}([^0-9]|\$)" "$tmp/refs.txt" | sed 's/^/  DRIFT /' > "$tmp/flight.out"
  if [ -n "${PREFLIGHT_STATUS+x}" ]; then status="$PREFLIGHT_STATUS"
  else status=$(cd "$(git rev-parse --show-toplevel)" && sh tools/backlog task view "VIGIA-$TAKEN" --json 2>/dev/null | jq -r '.task.status // empty' 2>/dev/null | tr -d '\r'); fi
  case "$status" in
    "To Do") ;;
    "") printf '  DRIFT the status of VIGIA-%s could not be read (needs Node and jq)\n' "$TAKEN" >> "$tmp/flight.out" ;;
    *) printf '  DRIFT VIGIA-%s is %s on some branch\n' "$TAKEN" "$status" >> "$tmp/flight.out" ;;
  esac
  report "$tmp/flight.out" "no worktree or branch names task $TAKEN, and it is To Do"
fi

if [ "$findings" -eq 0 ]; then say "pre-flight clean"; else say "$findings finding(s): fix in this pass, not a note"; exit 1; fi
