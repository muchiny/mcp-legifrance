#!/usr/bin/env bash
# Tests hors ligne de packaging/homebrew/render-formula.sh (jalon MP) : génération de la formule,
# syntaxe Ruby (`ruby -c` si disponible), formats `sha256.sum` (avec ou sans `*`), refus d'une
# version invalide / préversion / injection, cible manquante, doublon et somme invalide.
#
# Usage : packaging/tests/test-homebrew.sh
set -euo pipefail

root="$(CDPATH='' cd -- "$(dirname -- "$0")/../.." && pwd)"
render="$root/packaging/homebrew/render-formula.sh"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

failures=0
fail() {
  echo "ECHEC : $*" >&2
  failures=$((failures + 1))
}

run() {
  local rc=0
  "$@" >"$work/cmd.out" 2>&1 || rc=$?
  out="$(cat "$work/cmd.out")"
  code=$rc
}

expect() { # code attendu, extrait, commande...
  local want="$1" needle="$2"
  shift 2
  run "$@"
  if [ "$code" != "$want" ]; then fail "$*: code attendu $want, obtenu $code ($out)"; fi
  case "$out" in
    *"$needle"*) ;;
    *) fail "$*: extrait attendu '$needle', obtenu '$out'" ;;
  esac
}

sha1="1111111111111111111111111111111111111111111111111111111111111111"
sha2="2222222222222222222222222222222222222222222222222222222222222222"
sha3="3333333333333333333333333333333333333333333333333333333333333333"
sha4="4444444444444444444444444444444444444444444444444444444444444444"

# Format réel de cargo-dist (`<sha> *<nom>`) + casse mixte normalisée en minuscules.
cat >"$work/sha256.sum" <<EOF
${sha1} *mcp-legifrance-aarch64-apple-darwin.tar.xz
${sha2} *mcp-legifrance-x86_64-apple-darwin.tar.xz
${sha3} *mcp-legifrance-aarch64-unknown-linux-musl.tar.xz
ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789  mcp-legifrance-x86_64-unknown-linux-musl.tar.xz
${sha4} *mcp-legifrance-x86_64-pc-windows-msvc.zip
EOF

formula="$work/out/Formula/mcp-legifrance.rb"
expect 0 "ok" bash "$render" "1.11.0" "$work/sha256.sum" "$formula"

grep -Fq 'class McpLegifrance < Formula' "$formula" || fail "classe Homebrew absente"
grep -Fq 'version "1.11.0"' "$formula" || fail "version absente"
grep -Fq 'license "Apache-2.0"' "$formula" || fail "licence absente"
grep -Fq "url \"https://github.com/muchiny/mcp-legifrance/releases/download/v1.11.0/mcp-legifrance-aarch64-apple-darwin.tar.xz\"" "$formula" || fail "url macOS arm64 absente"
grep -Fq "sha256 \"${sha1}\"" "$formula" || fail "sha macOS arm64 absent"
grep -Fq "sha256 \"${sha2}\"" "$formula" || fail "sha macOS intel absent"
grep -Fq "sha256 \"${sha3}\"" "$formula" || fail "sha Linux arm64 absent"
grep -Fq "sha256 \"abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789\"" "$formula" || fail "sha Linux x86_64 non normalisé en minuscules"
grep -Fq 'bin.install "mcp-legifrance"' "$formula" || fail "installation binaire absente"
grep -Fq 'Gatekeeper' "$formula" || fail "avertissement Gatekeeper absent"

if command -v ruby >/dev/null 2>&1; then
  ruby -c "$formula" >/dev/null || fail "ruby -c a refusé la formule"
fi

# Refus : mauvais nombre d'arguments, préversion, version avec v, injection, fichier absent.
expect 2 "usage" bash "$render"
expect 1 "stable X.Y.Z" bash "$render" "1.11.0-rc.1" "$work/sha256.sum" "$work/bad1.rb"
expect 1 "stable X.Y.Z" bash "$render" "v1.11.0" "$work/sha256.sum" "$work/bad2.rb"
expect 1 "stable X.Y.Z" bash "$render" '1.11.0"; system("id"); "' "$work/sha256.sum" "$work/bad3.rb"
expect 1 "not readable" bash "$render" "1.11.0" "$work/absent.sum" "$work/bad4.rb"

# Cible manquante.
grep -v 'aarch64-apple-darwin' "$work/sha256.sum" >"$work/missing.sum"
expect 1 "missing checksum" bash "$render" "1.11.0" "$work/missing.sum" "$work/bad5.rb"

# Somme mal formée.
sed "s/${sha1}/not-a-sha/" "$work/sha256.sum" >"$work/badsha.sum"
expect 1 "invalid sha256" bash "$render" "1.11.0" "$work/badsha.sum" "$work/bad6.rb"

# Doublon pour une même cible.
{
  cat "$work/sha256.sum"
  echo "${sha1} *mcp-legifrance-aarch64-apple-darwin.tar.xz"
} >"$work/dup.sum"
expect 1 "duplicate checksum" bash "$render" "1.11.0" "$work/dup.sum" "$work/bad7.rb"

if [ "$failures" -ne 0 ]; then
  echo "$failures échec(s)" >&2
  exit 1
fi
echo "test-homebrew : ok"
