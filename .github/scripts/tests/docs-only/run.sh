#!/usr/bin/env bash
# Auto-test de check-docs-only.sh (`make docs-only-selftest`, dans `make ci`), hors réseau :
# dépôt git temporaire avec commits factices (docs purs, accents/espaces, docs lus par les tests,
# code, renommages `git mv`, diff vide, référence absente).
set -euo pipefail

scripts="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
check="$scripts/check-docs-only.sh"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

cases=0
failures=0

# expect_out <code attendu> <stdout exact attendu> <base> <head>
expect_out() {
  local want_code=$1 want_out=$2 base=$3 head=$4 got_out got_err code=0
  cases=$((cases + 1))
  got_err="$(mktemp)"
  got_out="$(cd "$work/repo" && "$check" "$base" "$head" 2>"$got_err")" || code=$?
  if [ "$code" != "$want_code" ] || { [ -n "$want_out" ] && [ "$got_out" != "$want_out" ]; }; then
    failures=$((failures + 1))
    printf 'FAIL case %d (%s..%s): want exit %s stdout=%q, got exit %s stdout=%q stderr=%s\n' \
      "$cases" "$base" "$head" "$want_code" "$want_out" "$code" "$got_out" "$(cat "$got_err")"
  fi
  rm -f "$got_err"
}

git init -q -b main "$work/repo"
git -C "$work/repo" config user.email "selftest@example.invalid"
git -C "$work/repo" config user.name "selftest"

mkdir -p "$work/repo/docs/adr" "$work/repo/docs/plan/annexes/donnees" "$work/repo/crates/demo/src"
printf '# ADR\n' >"$work/repo/docs/adr/README.md"
printf '# Plan\n' >"$work/repo/docs/plan/00-decisions.md"
printf '# Qualité\n' >"$work/repo/docs/plan/06-qualite.md"
printf '# Parité\n' >"$work/repo/docs/plan/annexes/A-parite.md"
printf '{}\n' >"$work/repo/docs/plan/annexes/donnees/parite-golden.json"
printf 'pub fn a() {}\n' >"$work/repo/crates/demo/src/lib.rs"
printf '# README\n' >"$work/repo/README.md"
git -C "$work/repo" add -A
git -C "$work/repo" commit -q -m "base"
git -C "$work/repo" tag base

# 1. Docs purs (ADR + décisions) -> code=false
git -C "$work/repo" checkout -q -b pr-docs-only base
printf '# ADR 0041\n' >"$work/repo/docs/adr/0041.md"
printf 'maj\n' >>"$work/repo/docs/plan/00-decisions.md"
git -C "$work/repo" add -A
git -C "$work/repo" commit -q -m "docs only"
expect_out 0 'code=false' base HEAD

# 2. Docs avec accents UTF-8 et espaces -> code=false
git -C "$work/repo" checkout -q -b pr-docs-utf8 base
printf 'accent\n' >"$work/repo/docs/plan/été-éà notes.md"
git -C "$work/repo" add -A
git -C "$work/repo" commit -q -m "docs utf8"
expect_out 0 'code=false' base HEAD

# 3. Document lu par les tests Rust (06-qualite.md) -> code=true
git -C "$work/repo" checkout -q -b pr-qualite base
printf 'ligne\n' >>"$work/repo/docs/plan/06-qualite.md"
git -C "$work/repo" add -A
git -C "$work/repo" commit -q -m "qualite"
expect_out 0 'code=true' base HEAD

# 4. Document lu par golden.rs (A-parite.md) -> code=true
git -C "$work/repo" checkout -q -b pr-parite base
printf 'ligne\n' >>"$work/repo/docs/plan/annexes/A-parite.md"
git -C "$work/repo" add -A
git -C "$work/repo" commit -q -m "parite"
expect_out 0 'code=true' base HEAD

# 5. Données lues par surface et citations_corpus -> code=true
git -C "$work/repo" checkout -q -b pr-donnees base
printf '{"a":1}\n' >"$work/repo/docs/plan/annexes/donnees/parite-golden.json"
git -C "$work/repo" add -A
git -C "$work/repo" commit -q -m "donnees"
expect_out 0 'code=true' base HEAD

# 6. README.md hors docs/ -> code=true
git -C "$work/repo" checkout -q -b pr-readme base
printf 'maj\n' >>"$work/repo/README.md"
git -C "$work/repo" add -A
git -C "$work/repo" commit -q -m "readme"
expect_out 0 'code=true' base HEAD

# 7. Mélange docs/ + code Rust -> code=true
git -C "$work/repo" checkout -q -b pr-mix base
printf '# ADR\n' >"$work/repo/docs/adr/0042.md"
printf 'pub fn b() {}\n' >>"$work/repo/crates/demo/src/lib.rs"
git -C "$work/repo" add -A
git -C "$work/repo" commit -q -m "mix"
expect_out 0 'code=true' base HEAD

# 8. Renommage depuis crates/ vers docs/ (détecté grâce à --no-renames) -> code=true
git -C "$work/repo" checkout -q -b pr-mv-code base
git -C "$work/repo" mv crates/demo/src/lib.rs docs/lib.rs
git -C "$work/repo" commit -q -m "mv code into docs"
expect_out 0 'code=true' base HEAD

# 9. Renommage de 06-qualite.md vers un autre nom sous docs/ -> code=true
git -C "$work/repo" checkout -q -b pr-mv-qualite base
git -C "$work/repo" mv docs/plan/06-qualite.md docs/plan/autre.md
git -C "$work/repo" commit -q -m "mv qualite"
expect_out 0 'code=true' base HEAD

# 10. Diff vide (base == head) -> fail-closed code=true
git -C "$work/repo" checkout -q base
expect_out 0 'code=true' base HEAD

# 11. Référence de base inconnue -> échec non nul (fail-closed)
expect_out 128 '' ref-inexistante HEAD

# 12. Base avancée avec un commit de code, PR docs uniquement -> sémantique `...` -> code=false
git -C "$work/repo" checkout -q main
printf 'pub fn c() {}\n' >>"$work/repo/crates/demo/src/lib.rs"
git -C "$work/repo" add -A
git -C "$work/repo" commit -q -m "main advances with rust"
git -C "$work/repo" checkout -q pr-docs-only
expect_out 0 'code=false' main HEAD

echo "docs-only-selftest : $cases cas, $failures échec(s)"
[ "$failures" -eq 0 ]
