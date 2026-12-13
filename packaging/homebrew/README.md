# Canal Homebrew (`muchiny/homebrew-tap`)

Ce dossier contient le générateur de formule Homebrew pour `mcp-legifrance` (jalon MP).

## Principe

- La formule installe les archives précompilées publiées dans la release GitHub (`aarch64-apple-darwin`, `x86_64-apple-darwin`, `aarch64-unknown-linux-musl`, `x86_64-unknown-linux-musl`) avec leurs sommes SHA-256 vérifiées contre `sha256.sum`.
- Le dépôt du tap (`muchiny/homebrew-tap`) est **séparé** de `muchiny/mcp-legifrance` et créé par le mainteneur. Tant que ce dépôt n'existe pas, la publication Homebrew ne bloque aucune release : le workflow `.github/workflows/publish-homebrew.yml` se déclenche manuellement (`workflow_dispatch`) et peut tourner en mode `dry_run` pour produire et inspecter la formule en artefact.
- **Binaires non signés ni notarisés (Q5).** Sous macOS (en particulier Apple Silicon, voir `V-257`), Gatekeeper peut demander une confirmation au premier lancement.

## Mise en place initiale du tap (une seule fois)

1. Créer un dépôt public `muchiny/homebrew-tap` sur GitHub (initialisé avec un `README.md` et un dossier `Formula/`).
2. Créer un jeton fin (*fine-grained PAT*) limité au seul dépôt `muchiny/homebrew-tap` avec le droit `Contents: Read and write`.
3. Ajouter ce jeton en secret `HOMEBREW_TAP_TOKEN` dans les réglages (ou l'environnement `release`) de `muchiny/mcp-legifrance`.

## Génération locale

```sh
gh release download v1.11.0 --repo muchiny/mcp-legifrance --pattern sha256.sum --dir /var/tmp/lf-brew --clobber
packaging/homebrew/render-formula.sh 1.11.0 /var/tmp/lf-brew/sha256.sum /var/tmp/lf-brew/Formula/mcp-legifrance.rb
```

## Publication par workflow GitHub

Depuis l'onglet **Actions** → **Publish Homebrew formula** → **Run workflow** :

- `tag` : étiquette de la release stable (ex. `v1.11.0`) ;
- `dry_run` : `true` pour générer et contrôler la formule en artefact sans pousser vers le tap, `false` pour mettre à jour `Formula/mcp-legifrance.rb` dans `muchiny/homebrew-tap`.

## Installation côté utilisateur (une fois le tap publié)

```sh
brew tap muchiny/tap
brew install mcp-legifrance
mcp-legifrance --version
```
