# Canal Windows Package Manager (`winget`)

Ce dossier génère les quatre manifestes WinGet (schéma 1.9.0) pour `muchiny.mcp-legifrance` à partir d'une release GitHub publiée (jalon MP).

## Choix de sécurité (sans PAT classique CI)

Conformément à la discipline supply-chain du dépôt (`V-256`), **aucun workflow CI** ne soumet automatiquement vers `microsoft/winget-pkgs` : une soumission automatisée exigerait un PAT classique `public_repo` donnant un accès en écriture à tous les dépôts publics du mainteneur. Les manifestes sont générés localement depuis `sha256.sum`, validés sur Windows avec `winget validate`, puis soumis à la main par `wingetcreate submit`.

> **Binaires non signés (Q5, `V-255`).** L'archive `.zip` et l'installeur `.msi` ne sont pas signés Authenticode. Sous Windows 11 avec **Smart App Control** activé, l'exécutable peut être bloqué : **ne désactivez pas Smart App Control**, utilisez l'image Docker ou WSL.

## Génération des manifestes

```sh
gh release download v1.11.0 --repo muchiny/mcp-legifrance --pattern sha256.sum --dir /var/tmp/lf-winget --clobber
packaging/winget/render-winget.sh 1.11.0 /var/tmp/lf-winget/sha256.sum /var/tmp/lf-winget/out
```

Si `sha256.sum` contient `mcp-legifrance-x86_64-pc-windows-msvc.msi`, le manifeste d'installation inclut les deux entrées :

- `zip` (`NestedInstallerType: portable`, `Scope: user`, alias `mcp-legifrance`) ;
- `wix` (`.msi`, `Scope: machine`, `UpgradeCode` stable `{06112315-F588-4C3F-8E48-CF76EACBC2DC}`).

Si la release ne publie pas encore de `.msi`, seule l'entrée `zip` portable est émise.

## Validation et soumission (poste Windows)

```powershell
# 1. Valider la structure et le schéma 1.9.0 localement
winget validate --manifest out\manifests\m\muchiny\mcp-legifrance\1.11.0

# 2. Essai d'installation locale (recommandé avant soumission)
winget install --manifest out\manifests\m\muchiny\mcp-legifrance\1.11.0

# 3. Soumettre la PR vers microsoft/winget-pkgs (authentification interactive GitHub)
wingetcreate submit out\manifests\m\muchiny\mcp-legifrance\1.11.0
```

## Installation côté utilisateur (une fois la PR acceptée dans `microsoft/winget-pkgs`)

```powershell
winget install muchiny.mcp-legifrance
mcp-legifrance --version
```
