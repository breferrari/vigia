#!/usr/bin/env sh
# Self-test for the pre-flight's checks.
#
# The checks are shell and awk, so no cargo test reaches them. Every case is a
# fixture: no network, no `gh`, no Node and no particular state of the backlog.
# Each check is shown reporting drift and reporting none. Run it after any edit
# to preflight.sh or the rules beside it in SKILL.md.
#
#   sh .claude/skills/next-task/selftest.sh

set -u
FAIL=0
HERE="$(dirname "$0")"
SKILL="$HERE/SKILL.md"
PRE="$HERE/preflight.sh"
FIX="$(mktemp -d)"
trap 'rm -rf "$FIX"' EXIT

ok() { printf '  ok   %s\n' "$1"; }
no() { printf '  FAIL %s\n    expected: %s\n    actual:   %s\n' "$1" "$2" "$3"; FAIL=$((FAIL + 1)); }

cat > "$FIX/spec.md" <<'EOF'
| **I1** | A thing holds | a budget | a gate |
| **I2a** | Another holds | a budget | a gate |
## 10. Open
- [ ] An open bullet to read
## 11. Rulings
EOF

# task FILE ID STATUS MILESTONE TITLE: one task file. An empty milestone leaves the field out.
task() {
  mkdir -p "$FIX/backlog/tasks"
  { printf -- '---\nid: %s\ntitle: %s\nstatus: %s\n' "$2" "$5" "$3"
    [ -n "$4" ] && printf 'milestone: %s\n' "$4"
    printf -- '---\n\n## Description\n\nstatus: Done\nmilestone: m-9\nid: VIGIA-1\n'; } > "$FIX/backlog/tasks/$1.md"
}
fresh() { rm -rf "$FIX/backlog"; task a VIGIA-1 "To Do" m-0 "I2a: the second"; task b vigia-2 Done m-0 "A done one"; }

# One run over the fixtures, filtered to one check's lines, space-normalised.
run() { # [task] -> the whole run
  PREFLIGHT_SPEC_FILE="$FIX/spec.md" PREFLIGHT_BACKLOG_DIR="$FIX/backlog" PREFLIGHT_BEFORE="${BEFORE-I1}" \
  PREFLIGHT_REFS_FILE="$FIX/refs.txt" PREFLIGHT_STATUS="${STATUS-To Do}" \
    sh "$PRE" "$@" 2>&1
}
pre() { # check number, [task] -> that check's lines
  n="$1"; shift
  run "$@" | awk -v n="$n" '/^[0-9]+\./ { on = index($0, n ".") == 1; next } on && /^ / { $1 = $1; print }'
}
is() { # name, expected, actual
  [ "$3" = "$2" ] && ok "$1" || no "$1" "$2" "$3"
}
: > "$FIX/refs.txt"

echo "preflight:"

fresh
is "a named invariant reads clean" "ok every declared invariant is named" "$(pre 1)"
task a VIGIA-1 "To Do" m-0 "Names no invariant"
is "an invariant from before the backlog needs no task" "ok every declared invariant is named" "$(BEFORE='I1 I2a' pre 1)"
fresh
is "an invariant nothing names is reported" "DRIFT I1 is declared by the spec and no task title names it" "$(BEFORE= pre 1)"
printf -- '---\nid: VIGIA-1\ntitle: >-\n  A long title that names\n  I2a on its second line\nstatus: To Do\nmilestone: m-0\n---\n' > "$FIX/backlog/tasks/a.md"
is "a folded title is read whole" "ok every declared invariant is named" "$(pre 1)"
task a VIGIA-1 "To Do" m-0 "I2: a prefix is not the id"
is "a prefix of an id does not name it" "DRIFT I2a is declared by the spec and no task title names it" "$(pre 1)"

fresh
is "no retired invariant reads clean" "ok no open task names a retired invariant" "$(pre 2)"
task c VIGIA-3 "To Do" m-0 "I9: gone from the spec"
is "an open task naming a retired invariant is reported" "DRIFT an open task names I9 and the spec no longer declares it" "$(pre 2)"
task c VIGIA-3 "To Do" m-0 "Two ids, I2a I9, side by side"
is "the second of two ids is read" "DRIFT an open task names I9 and the spec no longer declares it" "$(pre 2)"
printf 'No front matter\n' > "$FIX/backlog/tasks/README.md"
is "a file with no front matter is no task" "ok every open task has a milestone" "$(pre 3)"
task c VIGIA-3 Done m-0 "I9: gone from the spec"
is "a done task may name a retired invariant" "ok no open task names a retired invariant" "$(pre 2)"

fresh
is "a milestone on every open task reads clean" "ok every open task has a milestone" "$(pre 3)"
task c VIGIA-3 "To Do" "" "No phase"
is "an open task with no milestone is reported" "DRIFT VIGIA-3 has no milestone: No phase" "$(pre 3)"
task c VIGIA-3 Done "" "No phase"
is "a done task needs none" "ok every open task has a milestone" "$(pre 3)"

fresh
is "the open bullets are printed" "- [ ] An open bullet to read" "$(pre 4)"

# A sibling worktree on `task-297-x`, with `task-2970-x`, `task-1297-y` and an
# old `issue-297-z` beside it, none of which is task 297.
printf 'worktree /w/vigia on main\nworktree /w/vigia.b on task-297-x\nbranch task-297-x\nbranch origin/task-2970-x\nbranch task-1297-y\nbranch issue-297-z\nbranch subtask-297-q\n' > "$FIX/refs.txt"
want='DRIFT worktree /w/vigia.b on task-297-x
DRIFT branch task-297-x'
is "a task in flight is reported" "$want" "$(pre 5 297)"
is "a free task reads clean" "ok no worktree or branch names task 29, and it is To Do" "$(pre 5 29)"
is "a task claimed on some branch is reported" "DRIFT VIGIA-29 is In Progress on some branch" "$(STATUS='In Progress' pre 5 29)"
is "a status that cannot be read is reported" "DRIFT the status of VIGIA-29 could not be read (needs Node and jq)" "$(STATUS= pre 5 29)"
is "no task, no check 5" "" "$(pre 5)"

fresh; : > "$FIX/refs.txt"
run >/dev/null
is "a clean board exits 0" 0 $?
task c VIGIA-3 "To Do" "" "No phase"
run >/dev/null
is "a finding exits 1" 1 $?

echo "drift:"

present() { # needle, file, name
  grep -qF -- "$1" "$2" 2>/dev/null && ok "$3" || no "$3" "$1" "absent"
}
present 'tools/backlog task list --ready' "$SKILL" "SKILL.md takes the next task from the backlog"
present 'sh .claude/skills/next-task/preflight.sh' "$SKILL" "SKILL.md sends a session to preflight.sh"
present 'backlog.md@' "$HERE/../../../tools/backlog" "tools/backlog pins a version"

echo
if [ "$FAIL" -eq 0 ]; then
  echo "all checks passed"
else
  echo "$FAIL check(s) failed"
fi
exit "$FAIL"
