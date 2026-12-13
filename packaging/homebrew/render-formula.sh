#!/usr/bin/env bash
# Génère la formule Homebrew `Formula/mcp-legifrance.rb` à partir d'une version SemVer stable
# et du fichier `sha256.sum` d'une release GitHub (jalon MP). Aucun réseau.
#
# Usage : packaging/homebrew/render-formula.sh <version> <sha256.sum> <sortie.rb>
#
# Cibles retenues : macOS ARM64/Intel (`apple-darwin`) et Linux ARM64/x86_64 statique (`musl`,
# indépendant de la glibc de l'hôte). Si `ruby` est présent, la syntaxe du fichier généré est
# contrôlée par `ruby -c`.
set -euo pipefail

usage() {
  echo "usage: $0 <version> <sha256.sum> <output.rb>" >&2
  exit 2
}

[[ "$#" -eq 3 ]] || usage
version="$1"
checksums="$2"
output="$3"

# SemVer stable X.Y.Z strict : la version entre dans des URL et du code Ruby.
if ! printf '%s' "$version" | grep -Eqx '[0-9]+[.][0-9]+[.][0-9]+'; then
  echo "render-formula: version must be stable X.Y.Z (got '$version')" >&2
  exit 1
fi

if [[ ! -f "$checksums" || ! -r "$checksums" ]]; then
  echo "render-formula: checksum file not readable: $checksums" >&2
  exit 1
fi

extract_sha() { # fichier_sommes nom_archive
  local file="$1" asset="$2" matches count sha
  # Accepte `<sha>  <nom>`, `<sha> *<nom>` (format de cargo-dist) et `<sha> <nom>`.
  matches="$(awk -v target="$asset" '
    {
      sub(/\r$/, "")
      if (NF == 2) {
        name = $2
        sub(/^\*/, "", name)
        if (name == target) print tolower($1)
      }
    }
  ' "$file")"
  if [[ -z "$matches" ]]; then
    echo "render-formula: missing checksum for $asset in $file" >&2
    return 1
  fi
  count="$(printf '%s\n' "$matches" | wc -l | tr -d ' ')"
  if [[ "$count" != "1" ]]; then
    echo "render-formula: duplicate checksum entries ($count) for $asset in $file" >&2
    return 1
  fi
  sha="$matches"
  if ! printf '%s' "$sha" | grep -Eqx '[0-9a-f]{64}'; then
    echo "render-formula: invalid sha256 for $asset: '$sha'" >&2
    return 1
  fi
  printf '%s' "$sha"
}

sha_macos_arm="$(extract_sha "$checksums" "mcp-legifrance-aarch64-apple-darwin.tar.xz")"
sha_macos_intel="$(extract_sha "$checksums" "mcp-legifrance-x86_64-apple-darwin.tar.xz")"
sha_linux_arm="$(extract_sha "$checksums" "mcp-legifrance-aarch64-unknown-linux-musl.tar.xz")"
sha_linux_intel="$(extract_sha "$checksums" "mcp-legifrance-x86_64-unknown-linux-musl.tar.xz")"

base_url="https://github.com/muchiny/mcp-legifrance/releases/download/v${version}"

mkdir -p "$(dirname -- "$output")"
cat >"$output" <<EOF
# typed: false
# frozen_string_literal: true

class McpLegifrance < Formula
  desc "Unofficial MCP server for French (Legifrance, BOFiP, Judilibre) and EU law"
  homepage "https://github.com/muchiny/mcp-legifrance"
  version "${version}"
  license "Apache-2.0"

  on_macos do
    on_arm do
      url "${base_url}/mcp-legifrance-aarch64-apple-darwin.tar.xz"
      sha256 "${sha_macos_arm}"
    end
    on_intel do
      url "${base_url}/mcp-legifrance-x86_64-apple-darwin.tar.xz"
      sha256 "${sha_macos_intel}"
    end
  end

  on_linux do
    on_arm do
      url "${base_url}/mcp-legifrance-aarch64-unknown-linux-musl.tar.xz"
      sha256 "${sha_linux_arm}"
    end
    on_intel do
      url "${base_url}/mcp-legifrance-x86_64-unknown-linux-musl.tar.xz"
      sha256 "${sha_linux_intel}"
    end
  end

  def install
    bin.install "mcp-legifrance"
    doc.install "README.md", "CHANGELOG.md", "NOTICE", "THIRD_PARTY_LICENSES.md"
  end

  def caveats
    <<~EOS
      Binaires non signes ni notarises : sous macOS, Gatekeeper peut demander
      une confirmation au premier lancement.

      Verifier l'installation (sans appel reseau) :
        mcp-legifrance --version
        mcp-legifrance check-config

      Legifrance et Judilibre exigent vos propres identifiants PISTE
      (LF_PISTE_CLIENT_ID et LF_PISTE_CLIENT_SECRET). BOFiP, Service-Public,
      droit europeen et calcul des delais fonctionnent sans compte.
    EOS
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/mcp-legifrance --version")
  end
end
EOF

if command -v ruby >/dev/null 2>&1; then
  ruby -c "$output" >/dev/null
fi

echo "render-formula: ok ($output, v$version)"
