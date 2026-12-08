#!/usr/bin/env bash
# Détermine si une PR ne touche que des documents hors fichiers lus par les tests ou `make surface`.
#
# Usage : .github/scripts/check-docs-only.sh [base_ref [head_ref]]
#   base_ref : référence de base (défaut : origin/main)
#   head_ref : référence de tête (défaut : HEAD)
#
# Sortie standard : `code=false` si le diff est non vide et ne touche que des fichiers sous `docs/`
# qui ne sont lus par aucun test Rust ni par `make surface` ; `code=true` dans tous les autres cas
# (y compris diff vide, renommage depuis hors `docs/`, ou modification de `docs/plan/06-qualite.md`,
# `docs/plan/annexes/A-parite.md` ou `docs/plan/annexes/donnees/*`).
# Sortie non nulle si une référence ou `git diff` échoue (fail-closed : la CI lance les jobs).
# Auto-test : `make docs-only-selftest`.
set -euo pipefail

base_ref="${1:-origin/main}"
head_ref="${2:-HEAD}"

base_sha="$(git rev-parse --verify --end-of-options "${base_ref}^{commit}")"
head_sha="$(git rev-parse --verify --end-of-options "${head_ref}^{commit}")"

tmp="$(mktemp)"
trap 'rm -f "$tmp"' EXIT

# `--no-renames` : un `git mv` depuis hors `docs/` (ou d'un document lu par les tests) vers `docs/`
# apparaît aussi sous son ancien chemin, jamais masqué par la détection de renommage.
# `-z` : séparation par NUL, sans échappement des caractères accentués ou espaces.
git diff --no-renames -z --name-only "${base_sha}...${head_sha}" -- >"$tmp"

count=0
code=false
while IFS= read -r -d '' path; do
  count=$((count + 1))
  case "$path" in
    docs/plan/06-qualite.md | docs/plan/annexes/A-parite.md | docs/plan/annexes/donnees/*)
      printf 'check-docs-only: document lu par les tests ou surface (%s) -> code=true\n' "$path" >&2
      code=true
      break
      ;;
    docs/*)
      ;;
    *)
      printf 'check-docs-only: fichier hors docs/ (%s) -> code=true\n' "$path" >&2
      code=true
      break
      ;;
  esac
done <"$tmp"

if [ "$count" -eq 0 ]; then
  printf 'check-docs-only: diff vide entre %s et %s -> code=true\n' "$base_ref" "$head_ref" >&2
  code=true
elif [ "$code" = "false" ]; then
  printf 'check-docs-only: %d fichier(s) uniquement sous docs/ (hors tests) -> code=false\n' "$count" >&2
fi

printf 'code=%s\n' "$code"
