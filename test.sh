#!/usr/bin/env zsh
# Correctness gate for the mlr arity/alias table generator. Runs the offline
# parsing self-check, asserts the stored consumes-arg bit against an independent
# live mlr probe for known-tricky flags, and verifies the committed table
# reproduces exactly (drift / version-bump guard).
set -euo pipefail
cd ${0:A:h}

fail=0
check() {  # check <label> <actual> <expected>
    if [[ $2 == "$3" ]]; then
        print "ok: $1"
    else
        print -u2 "FAIL: $1\n  expected: $3\n  actual:   $2"
        fail=1
    fi
}

# Independent oracle: 1 if `mlr [verb] <flag>` (flag last, empty stdin) fails to
# read the value -- either the clean missing-argument error or a bounds-check
# panic (exit 2, index out of range, e.g. head -n) -- else 0. Hand-written to
# cross-check the generator's probe rather than reuse it.
probe() {  # probe <flag> [verb]
    local flag=$1 verb=${2:-} err rc
    err=$(mlr ${verb:+$verb} $flag </dev/null 2>&1) && rc=0 || rc=$?
    if [[ $err == *"option \"$flag\" missing argument(s)"* ]] \
        || { (( rc == 2 )) && [[ $err == *"index out of range"* ]]; }; then
        print 1
    else
        print 0
    fi
}

stored() {  # stored <flag> [verb] -> bit recorded in the committed table
    FLAG=$1 VERB=${2:-} python3 -c '
import json, os
t = json.load(open("mlr-table.json"))
verb = os.environ["VERB"]
tbl = t["verb_flags"][verb] if verb else t["global_flags"]
print(tbl[os.environ["FLAG"]])'
}

./mlr-table.json.py test

# Tricky flags: prose-bracket consuming globals the {…}-heuristic gets wrong,
# separator-name collisions, and a verb whose required flag could mask the probe.
# Columns: label  flag  verb(- for global)  expected-bit
while read -r label flag verb want; do
    check "live $label"   "$(probe $flag ${verb:#-})"  $want
    check "stored $label" "$(stored $flag ${verb:#-})" $want
done <<'CASES'
gen-start        --gen-start       -    1
gen-field-name   --gen-field-name  -    1
ofmt             --ofmt            -    1
tsv-boolean      -t                -    0
cut-f            -f                cut  1
cut-x            -x                cut  0
sort-f           -f                sort 1
sort-b           -b                sort 0
nest-evar        --evar            nest 1
sec2gmt-1        -1                sec2gmt 0
join-j-masked    -j                join 1
join-f           -f                join 1
head-n-panic     -n                head 1
tail-n-panic     -n                tail 1
top-n-panic      -n                top  1
CASES

# Version stamp matches live mlr (regenerate on bump).
check version "$(python3 -c 'import json; print(json.load(open("mlr-table.json"))["mlr_version"])')" \
    "$(mlr --version)"

# Full table reproduces byte-for-byte. Regenerates in place; a reproducible run
# leaves the committed file unchanged, a drifted one updates it (commit the new).
before=$(mktemp)
cp mlr-table.json "$before"
./mlr-table.json.py >/dev/null
check reproducible "$(diff "$before" mlr-table.json >/dev/null && print same || print differs)" same
rm "$before"

# Formatter end-to-end tests (needs the vendored grammar + the current table).
[[ -f grammar/parser.c ]] || ./grammar/fetch.sh
if cargo test --quiet; then print "ok: cargo test"; else fail=1; fi

exit $fail
