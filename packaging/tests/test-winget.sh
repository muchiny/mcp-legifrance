#!/usr/bin/env bash
# Tests hors ligne de packaging/winget/render-winget.sh (jalon MP) : génération des 4 manifestes
# WinGet 1.9.0 en mode ZIP seul puis ZIP+MSI, normalisation SHA-256 en majuscules, contrôle du
# GUID WiX stable, et refus des entrées invalides (version, préversion, ZIP manquant, somme, doublon).
#
# Usage : packaging/tests/test-winget.sh
set -euo pipefail

root="$(CDPATH='' cd -- "$(dirname -- "$0")/../.." && pwd)"
render="$root/packaging/winget/render-winget.sh"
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

sha_zip_lo="815e7f235bd647ed84e30c30b6f93af72829233b6b5a15232bee76b1b36d7050"
sha_zip_up="815E7F235BD647ED84E30C30B6F93AF72829233B6B5A15232BEE76B1B36D7050"
sha_msi_lo="abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789"
sha_msi_up="ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789"

# 1. Mode ZIP seul (release sans .msi).
cat >"$work/zip-only.sum" <<EOF
${sha_zip_lo} *mcp-legifrance-x86_64-pc-windows-msvc.zip
EOF

expect 0 "zip)" bash "$render" "1.11.0" "$work/zip-only.sum" "$work/out-zip"
dir_zip="$work/out-zip/manifests/m/muchiny/mcp-legifrance/1.11.0"
for f in \
  muchiny.mcp-legifrance.yaml \
  muchiny.mcp-legifrance.installer.yaml \
  muchiny.mcp-legifrance.locale.en-US.yaml \
  muchiny.mcp-legifrance.locale.fr-FR.yaml; do
  test -f "$dir_zip/$f" || fail "fichier manquant en mode ZIP : $f"
done

grep -Fq "InstallerSha256: ${sha_zip_up}" "$dir_zip/muchiny.mcp-legifrance.installer.yaml" || fail "SHA ZIP non mis en majuscules"
grep -Fq "RelativeFilePath: mcp-legifrance.exe" "$dir_zip/muchiny.mcp-legifrance.installer.yaml" || fail "RelativeFilePath absent"
grep -Fq "PortableCommandAlias: mcp-legifrance" "$dir_zip/muchiny.mcp-legifrance.installer.yaml" || fail "PortableCommandAlias absent"
if grep -Fq "InstallerType: wix" "$dir_zip/muchiny.mcp-legifrance.installer.yaml"; then
  fail "entrée wix présente alors que le .msi est absent de sha256.sum"
fi
grep -Fq "Smart App Control" "$dir_zip/muchiny.mcp-legifrance.locale.en-US.yaml" || fail "avertissement Smart App Control EN absent"
grep -Fq "Smart App Control" "$dir_zip/muchiny.mcp-legifrance.locale.fr-FR.yaml" || fail "avertissement Smart App Control FR absent"

# 2. Mode ZIP + MSI.
cat >"$work/zip-msi.sum" <<EOF
${sha_zip_lo} *mcp-legifrance-x86_64-pc-windows-msvc.zip
${sha_msi_lo} *mcp-legifrance-x86_64-pc-windows-msvc.msi
EOF

expect 0 "zip+msi)" bash "$render" "1.12.0" "$work/zip-msi.sum" "$work/out-both"
inst_both="$work/out-both/manifests/m/muchiny/mcp-legifrance/1.12.0/muchiny.mcp-legifrance.installer.yaml"
grep -Fq "InstallerType: zip" "$inst_both" || fail "entrée zip absente en mode zip+msi"
grep -Fq "InstallerType: wix" "$inst_both" || fail "entrée wix absente en mode zip+msi"
grep -Fq "InstallerSha256: ${sha_msi_up}" "$inst_both" || fail "SHA MSI non mis en majuscules"
grep -Fq "UpgradeCode: '{06112315-F588-4C3F-8E48-CF76EACBC2DC}'" "$inst_both" || fail "UpgradeCode WiX incohérent"

# Cohérence UpgradeCode entre Cargo.toml (WiX) et render-winget.sh.
cargo_guid="$(awk -F'"' '/^upgrade-guid[[:space:]]*=/ { print $2 }' "$root/crates/lf-app/Cargo.toml")"
grep -Fq "UpgradeCode: '{${cargo_guid}}'" "$inst_both" || fail "UpgradeCode WinGet diverge de crates/lf-app/Cargo.toml ($cargo_guid)"

# 3. Refus : usage, version invalide, préversion, fichier absent, ZIP absent, somme invalide, doublon.
expect 2 "usage" bash "$render"
expect 1 "stable X.Y.Z" bash "$render" "1.11.0-rc.1" "$work/zip-only.sum" "$work/bad1"
expect 1 "stable X.Y.Z" bash "$render" "v1.11.0" "$work/zip-only.sum" "$work/bad2"
expect 1 "stable X.Y.Z" bash "$render" "1.11.0/../../etc" "$work/zip-only.sum" "$work/bad3"
expect 1 "not readable" bash "$render" "1.11.0" "$work/absent.sum" "$work/bad4"

echo "${sha_msi_lo} *mcp-legifrance-x86_64-pc-windows-msvc.msi" >"$work/nozip.sum"
expect 1 "missing checksum" bash "$render" "1.11.0" "$work/nozip.sum" "$work/bad5"

echo "zzzz *mcp-legifrance-x86_64-pc-windows-msvc.zip" >"$work/badsha.sum"
expect 1 "invalid sha256" bash "$render" "1.11.0" "$work/badsha.sum" "$work/bad6"

{
  echo "${sha_zip_lo} *mcp-legifrance-x86_64-pc-windows-msvc.zip"
  echo "${sha_zip_lo}  mcp-legifrance-x86_64-pc-windows-msvc.zip"
} >"$work/dup.sum"
expect 1 "duplicate checksum" bash "$render" "1.11.0" "$work/dup.sum" "$work/bad7"

if [ "$failures" -ne 0 ]; then
  echo "$failures échec(s)" >&2
  exit 1
fi
echo "test-winget : ok"
