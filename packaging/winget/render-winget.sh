#!/usr/bin/env bash
# Génère les manifestes WinGet (schéma 1.9.0, multi-fichiers) pour `muchiny.mcp-legifrance`
# à partir d'une version SemVer stable et du fichier `sha256.sum` d'une release GitHub (jalon MP).
# Aucun réseau. Aucun jeton CI : la soumission à `microsoft/winget-pkgs` reste locale/manuelle
# via `winget validate` puis `wingetcreate submit` (V-256).
#
# Usage : packaging/winget/render-winget.sh <version> <sha256.sum> <repertoire_sortie>
#
# Produit sous `<repertoire_sortie>/manifests/m/muchiny/mcp-legifrance/<version>/` :
#   - muchiny.mcp-legifrance.yaml
#   - muchiny.mcp-legifrance.installer.yaml  (ZIP portable + MSI WiX si présent dans sha256.sum)
#   - muchiny.mcp-legifrance.locale.en-US.yaml
#   - muchiny.mcp-legifrance.locale.fr-FR.yaml
set -euo pipefail

usage() {
  echo "usage: $0 <version> <sha256.sum> <output_dir>" >&2
  exit 2
}

[[ "$#" -eq 3 ]] || usage
version="$1"
checksums="$2"
output_dir="$3"

# SemVer stable X.Y.Z strict : la version entre dans des chemins, des URL et du YAML.
if ! printf '%s' "$version" | grep -Eqx '[0-9]+[.][0-9]+[.][0-9]+'; then
  echo "render-winget: version must be stable X.Y.Z (got '$version')" >&2
  exit 1
fi

if [[ ! -f "$checksums" || ! -r "$checksums" ]]; then
  echo "render-winget: checksum file not readable: $checksums" >&2
  exit 1
fi

# Extrait la somme SHA-256 en MAJUSCULES (exigence du schéma WinGet).
# Si optional=1 et l'asset est absent, imprime une chaîne vide et retourne 0.
extract_sha_upper() { # fichier_sommes nom_archive optional(0|1)
  local file="$1" asset="$2" optional="$3" matches count sha
  matches="$(awk -v target="$asset" '
    {
      sub(/\r$/, "")
      if (NF == 2) {
        name = $2
        sub(/^\*/, "", name)
        if (name == target) print toupper($1)
      }
    }
  ' "$file")"
  if [[ -z "$matches" ]]; then
    if [[ "$optional" = "1" ]]; then
      return 0
    fi
    echo "render-winget: missing checksum for $asset in $file" >&2
    return 1
  fi
  count="$(printf '%s\n' "$matches" | wc -l | tr -d ' ')"
  if [[ "$count" != "1" ]]; then
    echo "render-winget: duplicate checksum entries ($count) for $asset in $file" >&2
    return 1
  fi
  sha="$matches"
  if ! printf '%s' "$sha" | grep -Eqx '[0-9A-F]{64}'; then
    echo "render-winget: invalid sha256 for $asset: '$sha'" >&2
    return 1
  fi
  printf '%s' "$sha"
}

sha_zip="$(extract_sha_upper "$checksums" "mcp-legifrance-x86_64-pc-windows-msvc.zip" 0)"
sha_msi="$(extract_sha_upper "$checksums" "mcp-legifrance-x86_64-pc-windows-msvc.msi" 1)"

pkg_id="muchiny.mcp-legifrance"
base_url="https://github.com/muchiny/mcp-legifrance/releases/download/v${version}"
manifest_dir="${output_dir}/manifests/m/muchiny/mcp-legifrance/${version}"
mkdir -p "$manifest_dir"

# 1. Manifeste de version
cat >"${manifest_dir}/${pkg_id}.yaml" <<EOF
# yaml-language-server: \$schema=https://aka.ms/winget-manifest.version.1.9.0.schema.json
PackageIdentifier: ${pkg_id}
PackageVersion: ${version}
DefaultLocale: en-US
ManifestType: version
ManifestVersion: 1.9.0
EOF

# 2. Manifeste d'installation (ZIP portable + MSI WiX quand l'asset .msi est présent)
{
  cat <<EOF
# yaml-language-server: \$schema=https://aka.ms/winget-manifest.installer.1.9.0.schema.json
PackageIdentifier: ${pkg_id}
PackageVersion: ${version}
Platform:
  - Windows.Desktop
Installers:
  - Architecture: x64
    InstallerType: zip
    Scope: user
    NestedInstallerType: portable
    NestedInstallerFiles:
      - RelativeFilePath: mcp-legifrance.exe
        PortableCommandAlias: mcp-legifrance
    InstallerUrl: ${base_url}/mcp-legifrance-x86_64-pc-windows-msvc.zip
    InstallerSha256: ${sha_zip}
EOF
  if [[ -n "$sha_msi" ]]; then
    cat <<EOF
  - Architecture: x64
    InstallerType: wix
    Scope: machine
    InstallerUrl: ${base_url}/mcp-legifrance-x86_64-pc-windows-msvc.msi
    InstallerSha256: ${sha_msi}
    AppsAndFeaturesEntries:
      - DisplayName: mcp-legifrance
        Publisher: Loïc Wernert
        DisplayVersion: ${version}
        UpgradeCode: '{06112315-F588-4C3F-8E48-CF76EACBC2DC}'
        InstallerType: wix
EOF
  fi
  cat <<EOF
ManifestType: installer
ManifestVersion: 1.9.0
EOF
} >"${manifest_dir}/${pkg_id}.installer.yaml"

# 3. Manifeste de langue par défaut (en-US)
cat >"${manifest_dir}/${pkg_id}.locale.en-US.yaml" <<EOF
# yaml-language-server: \$schema=https://aka.ms/winget-manifest.defaultLocale.1.9.0.schema.json
PackageIdentifier: ${pkg_id}
PackageVersion: ${version}
PackageLocale: en-US
Publisher: Loïc Wernert
PublisherUrl: https://github.com/muchiny
PublisherSupportUrl: https://github.com/muchiny/mcp-legifrance/issues
PackageName: mcp-legifrance
PackageUrl: https://github.com/muchiny/mcp-legifrance
License: Apache-2.0
LicenseUrl: https://github.com/muchiny/mcp-legifrance/blob/main/LICENSE
Copyright: Copyright 2026 Loïc Wernert
ShortDescription: Unofficial MCP server for French law (Legifrance, BOFiP, Judilibre) and EU law
Description: >-
  Unofficial read-only Model Context Protocol (MCP) server written in Rust for French official law
  (Legifrance via PISTE, BOFiP tax doctrine, Service-Public practical sheets, Judilibre court
  decisions, offline legal deadlines) and European Union / ECHR law (CELLAR / EUR-Lex, HUDOC).
  Not affiliated with or endorsed by DILA. Binaries are currently unsigned: on Windows 11 with
  Smart App Control enabled, use the Docker image or WSL instead of disabling Smart App Control.
Moniker: mcp-legifrance
Tags:
  - mcp
  - legifrance
  - law
  - france
  - legal
  - bofip
  - judilibre
  - eur-lex
ReleaseNotesUrl: https://github.com/muchiny/mcp-legifrance/releases/tag/v${version}
Documentations:
  - DocumentLabel: README
    DocumentUrl: https://github.com/muchiny/mcp-legifrance/blob/v${version}/README.md
ManifestType: defaultLocale
ManifestVersion: 1.9.0
EOF

# 4. Manifeste de langue française (fr-FR)
cat >"${manifest_dir}/${pkg_id}.locale.fr-FR.yaml" <<EOF
# yaml-language-server: \$schema=https://aka.ms/winget-manifest.locale.1.9.0.schema.json
PackageIdentifier: ${pkg_id}
PackageVersion: ${version}
PackageLocale: fr-FR
Publisher: Loïc Wernert
PublisherUrl: https://github.com/muchiny
PublisherSupportUrl: https://github.com/muchiny/mcp-legifrance/issues
PackageName: mcp-legifrance
PackageUrl: https://github.com/muchiny/mcp-legifrance
License: Apache-2.0
LicenseUrl: https://github.com/muchiny/mcp-legifrance/blob/main/LICENSE
Copyright: Copyright 2026 Loïc Wernert
ShortDescription: Serveur MCP non officiel pour le droit français (Légifrance, BOFiP, Judilibre) et européen
Description: >-
  Serveur MCP (Model Context Protocol) en Rust, en lecture seule et non officiel, pour interroger
  le droit français officiel (Légifrance via PISTE, doctrine fiscale BOFiP, fiches Service-Public,
  jurisprudence Judilibre, calcul hors ligne des délais légaux) et le droit européen (EUR-Lex,
  CJUE, CEDH). Sans lien avec la DILA. Binaires actuellement non signés : sous Windows 11 avec
  Smart App Control activé, préférez l'image Docker ou WSL sans désactiver Smart App Control.
ReleaseNotesUrl: https://github.com/muchiny/mcp-legifrance/releases/tag/v${version}
Documentations:
  - DocumentLabel: Guide et documentation
    DocumentUrl: https://github.com/muchiny/mcp-legifrance/blob/v${version}/README.md
ManifestType: locale
ManifestVersion: 1.9.0
EOF

mode="zip"
if [[ -n "$sha_msi" ]]; then
  mode="zip+msi"
fi
echo "render-winget: ok ($manifest_dir, v$version, $mode)"
