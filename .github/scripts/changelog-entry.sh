#!/bin/sh
# Writes one release's section into CHANGELOG.md, from the labelled pull
# requests in the range being released.
#
# Lives in a file rather than inline in the workflow for the reason
# raise-version.sh does: a filter decides what a user is told about a release,
# and a filter nothing drives is a wish. The test feeds it fixed records and
# reads back the section, so the rules below are checkable without a release.
#
# Records arrive on stdin, newest first, one per commit or per `Release-note:`
# line, as three tab-separated fields:
#
#   who     `#<n>` for the pull request the commit merged, or the short SHA
#           when none was found
#   labels  the pull request's labels, comma-separated, or empty
#   text    the commit subject, or one `Release-note: <text>` line from its
#           body in the subject's place, or one `Description-note: <text>`
#           line, a note from the description beside the commit's own
#
# Intent lives on the label and on the trailer, never in the wording of the
# subject. Per record:
#
#   Release-note: none      skipped. `release` on the PR contradicts it: fail,
#                           unless the PR also carries a real note, as a squash
#                           of a release PR with follow-up commits does.
#   Release-note: <text>    written as it stands. The PR must carry `release`.
#                           Written once when the PR repeats it. Skipped when
#                           an older `release` PR in the range has the same one,
#                           as the squash of a stacked PR does, whatever this
#                           PR's label.
#   Description-note: <text>
#                           written when every note in the commit was skipped
#                           that way. A `release` PR left with no line and no
#                           such note fails. Beside a note of its own that says
#                           something else, a warning.
#   subject, `release`      written, minus the tracker's trailing `(#n)`.
#   subject, `internal`     skipped.
#   subject, neither        fail, naming the PR. Unlabelled is an error, not a
#                           guess: the old subject list let factory work
#                           through whenever its wording was ordinary.
#   both labels             fail.
#   Release-note-replaces: #<n>
#                           drops pull request #<n>'s entries from the section,
#                           for a later change that makes its note wrong. A
#                           number with no record in the range fails.
#
# A range that keeps nothing exits 1, so the bump stops before a version is
# cut. Every failure in the range is named before the exit, so one run shows
# every PR that needs a label.
#
# Usage: changelog-entry.sh <version> <date> [changelog] [summary]
#   version   the version being released, three numeric components
#   date      ISO date for the heading
#   changelog the file to write into (default: ./CHANGELOG.md)
#   summary   prose to open the section with, when the file exists
#             (default: ./.github/release-summary.md). The release commit
#             removes it. Present and empty fails.
set -eu

[ "$#" -ge 2 ] || { echo "::error::usage: changelog-entry.sh <version> <date> [changelog] [summary]"; exit 1; }
version="$1"
date="$2"
changelog="${3:-CHANGELOG.md}"
summary="${4:-.github/release-summary.md}"

case "$version" in
    [0-9]*.[0-9]*.[0-9]*) ;;
    *) echo "::error::${version} is not three numeric components"; exit 1 ;;
esac

[ -f "$changelog" ] || { echo "::error::${changelog} does not exist"; exit 1; }

if [ -f "$summary" ] && ! grep -q '[^[:space:]]' "$summary"; then
    echo "::error::${summary} is empty; write the summary or remove the file"
    exit 1
fi

# A section for this version already existing means the release is being
# re-run, or that somebody wrote it by hand. Either way, overwriting it would
# discard the better text, so this stops instead.
if grep -qF "## [${version}]" "$changelog"; then
    echo "::error::${changelog} already carries a section for ${version}"
    exit 1
fi

# Read once, because the records are walked more than once.
records=$(cat)

# The pull requests that carry a real note somewhere in the range.
noted=$(printf '%s\n' "$records" | awk -F '\t' '
    NF == 3 && $3 ~ /^Release-note:/ {
        note = $3
        sub(/^Release-note:[ \t]*/, "", note)
        sub(/[ \t]+$/, "", note)
        if (note != "" && tolower(note) != "none") printf ",%s", $1
    }
')

# The pull requests a later one's `Release-note-replaces:` drops, each as
# `#<n>=<who replaced it>`.
replaced=$(printf '%s\n' "$records" | awk -F '\t' '
    NF == 3 && $3 ~ /^Release-note-replaces:/ {
        list = $3
        sub(/^Release-note-replaces:[ \t]*/, "", list)
        n = split(list, numbers, /[ \t,]+/)
        for (i = 1; i <= n; i++) if (numbers[i] != "") printf ",%s=%s", numbers[i], $1
    }
')
# Every pull request the range names.
named=$(printf '%s\n' "$records" | awk -F '\t' 'NF == 3 { printf ",%s", $1 }')

unknown=0
# Split on spaces, and never expand a token against the working tree.
set -f
for pair in $(printf '%s' "$replaced" | tr ',' ' '); do
    gone=${pair%%=*}
    by=${pair#*=}
    case "$gone" in
        \#[0-9]*) ;;
        *) echo "::error::${by} replaces ${gone}, which is not a pull request number"; unknown=1; continue ;;
    esac
    if [ "$gone" = "$by" ]; then
        echo "::error::${by} replaces itself"
        unknown=1
        continue
    fi
    case "${named}," in
        *",${gone},"*) ;;
        *) echo "::error::${by} replaces ${gone}, which has no record in this range"; unknown=1 ;;
    esac
done
set +f

# One pass decides every record. Kept lines go to stdout prefixed `keep:`, and
# everything else is a workflow annotation. The trailing `(#n)` references are
# peeled here, one at a time, because a merge subject carries the issue's
# number and the pull request's, and sometimes two issues'.
#
# The records are fed twice. The first pass finds the oldest `release` pull
# request with each note, which is the last one read.
count=$(printf '%s\n' "$records" | wc -l | tr -d ' ')
decided=$(printf '%s\n%s\n' "$records" "$records" | awk -v count="$count" -v noted="$noted," -v replaced="$replaced," '
    BEGIN { FS = "\t"; bad = 0 }
    function note_in(text) {
        sub(/^[A-Z][a-z]+-note:[ \t]*/, "", text)
        return strip(text)
    }
    function strip(s) {
        while (match(s, /[ \t]*\(#[0-9]+(,[ \t]*#[0-9]+)*\)[ \t]*$/)) s = substr(s, 1, RSTART - 1)
        sub(/[ \t]+$/, "", s)
        return s
    }
    NR <= count {
        if (NF != 3 || index(replaced, "," $1 "=")) next
        note = note_in($3)
        if (note == "" || tolower(note) == "none") next
        if ($3 ~ /^Release-note:/) {
            said[$1, note] = 1
            if (index("," $2 ",", ",release,")) owner[note] = $1
        }
        next
    }
    NF == 0 { next }
    NF != 3 {
        print "::error::malformed record, expected who<TAB>labels<TAB>text: " $0
        bad = 1
        next
    }
    $3 ~ /^Release-note-replaces:/ { next }
    {
        who = $1; labels = "," $2 ","; text = $3
        at = index(replaced, "," who "=")
        if (at) {
            by = substr(replaced, at + length(who) + 2)
            sub(/,.*/, "", by)
            print "::notice::replaced by " by ": " who
            next
        }
        release = index(labels, ",release,") > 0
        internal = index(labels, ",internal,") > 0
        if (release && internal) {
            print "::error::" who " is labelled both release and internal"
            bad = 1
            next
        }
        if (text ~ /^Description-note:/) {
            note = note_in(text)
            if (release && note != "" && tolower(note) != "none" && !((who, note) in said)) {
                described[who] = described[who] "\n" note
            }
            next
        }
        if (text ~ /^Release-note:/) {
            note = text
            sub(/^Release-note:[ \t]*/, "", note)
            sub(/[ \t]+$/, "", note)
            if (tolower(note) == "none") {
                if (release && index(noted, "," who ",")) {
                    print "::notice::skipped, Release-note: none beside a note: " who
                } else if (release) {
                    print "::error::" who " says Release-note: none and is labelled release"
                    bad = 1
                } else {
                    print "::notice::skipped, Release-note: none: " who
                }
                next
            }
            if (note == "") {
                print "::error::" who " carries an empty Release-note"
                bad = 1
                next
            }
            kept = strip(note)
            if ((release || internal) && (kept in owner) && owner[kept] != who) {
                print "::notice::skipped, the note of " owner[kept] ": " who
                if (release && !(who in borrowed)) { borrowed[who] = 1; order[++borrowers] = who }
                next
            }
            if (internal) {
                print "::error::" who " is labelled internal and carries Release-note: " note
                bad = 1
                next
            }
            if (!release) {
                print "::error::" who " carries Release-note: " note " and no release label"
                bad = 1
                next
            }
            # A squash keeps the body of every commit, so a note that two
            # commits of one pull request carry arrives twice.
            own[who] = 1
            if ((who, kept) in written) {
                print "::notice::skipped, repeated note: " who
                next
            }
            written[who, kept] = 1
            print "keep:" kept
            next
        }
        if (internal) {
            print "::notice::skipped as internal: " who " " text
            next
        }
        if (!release) {
            print "::error::" who " is labelled neither release nor internal: " text
            bad = 1
            next
        }
        kept = strip(text)
        if (kept != "") print "keep:" kept
    }
    END {
        for (i = 1; i <= borrowers; i++) {
            who = order[i]
            if (who in own) continue
            if (!(who in described)) {
                print "::error::" who " carries only notes of other pull requests: put its own Release-note line in its description"
                bad = 1
                continue
            }
            n = split(substr(described[who], 2), lines, "\n")
            for (j = 1; j <= n; j++) print "keep:" lines[j]
            print "::notice::written from the description: " who
            delete described[who]
        }
        for (who in described) {
            n = split(substr(described[who], 2), lines, "\n")
            for (j = 1; j <= n; j++) print "::warning::" who " has a note in its description that its commit lacks: " lines[j]
        }
        exit bad
    }
') || failed=1
: "${failed:=0}"

printf '%s\n' "$decided" | grep -v '^keep:' | grep -v '^$' || true

if [ "$unknown" -ne 0 ]; then
    echo "::error::fix each Release-note-replaces line named above"
    exit 1
fi
if [ "$failed" -ne 0 ]; then
    echo "::error::label every pull request in the range release or internal, and put Release-note: none only on internal ones"
    exit 1
fi

kept=$(printf '%s\n' "$decided" | sed -n 's/^keep://p')

if [ -z "$kept" ]; then
    printf '%s\n' "$records" | awk -F'\t' 'NF == 3 { print "::notice::process only: " $1 " " $3 }'
    echo "::error::nothing user-facing since the last release, so ${version} is not released"
    exit 1
fi

# A kept line in contract phrasing reaches the notes as written. CI rejects
# those on the pull request; this only names any that got through.
printf '%s\n' "$kept" \
    | sh "$(dirname "$0")/title-check.sh" --match \
    | sed 's/^/::warning::contract phrasing in the release notes: /'

entries=$(printf '%s\n' "$kept" | sed -E 's/^/- /')

# Written above the newest existing section, so the file stays newest first.
# `awk` rather than `sed`, because the insertion is a block and the anchor is
# the first line of many that match.
#
# The entries reach awk through a file rather than through `-v`, which
# interprets backslash escapes in the value it is given: a commit subject
# carrying one would arrive mangled, and a subject ending in one would eat the
# line after it.
lines="${changelog}.entries"
printf '%s\n' "$entries" > "$lines"

inserted="${changelog}.inserted"
[ -f "$summary" ] || summary=""
awk -v heading="## [${version}] - ${date}" -v lines="$lines" -v summary="$summary" '
    function emit() {
        print heading
        print ""
        if (summary != "") {
            # Its own trailing blank lines dropped, so one blank line follows.
            blanks = 0
            while ((getline line < summary) > 0) {
                if (line ~ /^[ \t]*$/) { blanks++; continue }
                for (; blanks > 0; blanks--) print ""
                print line
            }
            close(summary)
            print ""
        }
        while ((getline entry < lines) > 0) print entry
        close(lines)
    }
    !written && /^## \[/ {
        emit()
        print ""
        written = 1
    }
    { print }
    END { if (!written) emit() }
' "$changelog" > "$inserted"
mv "$inserted" "$changelog"
rm -f "$lines"

# Verify the write rather than trusting it, on raise-version.sh's rule: an awk
# that matched nothing exits 0 and leaves the file as it was.
if ! grep -qF "## [${version}] - ${date}" "$changelog"; then
    echo "::error::the section for ${version} was not written to ${changelog}"
    exit 1
fi

echo "::notice::wrote $(printf '%s\n' "$entries" | wc -l | tr -d ' ') entry line(s) for ${version}"
