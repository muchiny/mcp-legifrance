# Guide d'installation pas à pas

Projet non officiel, sans lien avec la DILA, l'AIFE (PISTE), la DGFiP ni la Cour de cassation. *Not affiliated with or endorsed by DILA, AIFE or any French public body.*

Ce guide vous accompagne de zéro jusqu'à votre première question vérifiée sur les quatre sources du droit français accessibles via **mcp-legifrance** : **Légifrance** (codes, lois, décrets, jurisprudence, conventions collectives, CNIL), **Judilibre** (décisions de la justice judiciaire en données ouvertes), **BOFiP** (doctrine fiscale en vigueur) et **Service-Public** (fiches pratiques droits et démarches). Aucune connaissance avancée en développement n'est nécessaire.

> **Version et signature.** Les commandes de cette page citent la version **`1.7.0`** (`v1.7.0`, version courante du dépôt). Elles s'appliquent dès que la release `v1.7.0` figure sur la [page des releases](https://github.com/muchiny/mcp-legifrance/releases) ; pour une autre version publiée (par exemple `1.6.2`), remplacez simplement le numéro (les méthodes de lecture servies directement par le serveur arrivent en `1.7.0` ; le plugin Claude Code fonctionne dès la `1.6.2`). Les binaires et le bundle MCPB ne sont signés par aucun certificat : en cas d'alerte Windows ou macOS, consultez la rubrique [Alertes Windows et macOS](#alertes-windows-et-macos) sans jamais désactiver les protections de votre système.

## Sommaire

1. [Choisir votre parcours](#choisir-votre-parcours)
2. [Essai en 2 minutes sans compte PISTE](#essai-en-2-minutes-sans-compte-piste)
3. [Créer vos clés gratuites sur piste.gouv.fr](#créer-vos-clés-gratuites-sur-pistegouvfr)
4. [Ranger vos clés en sécurité et éviter les fuites](#ranger-vos-clés-en-sécurité-et-éviter-les-fuites)
5. [Installer et configurer votre client](#installer-et-configurer-votre-client)
   - [Parcours 1 — Claude Desktop (bundle MCPB)](#parcours-1--claude-desktop-bundle-mcpb)
   - [Parcours 2 — Claude Code (et plugin legifrance)](#parcours-2--claude-code-et-plugin-legifrance)
   - [Parcours 3 — VS Code, Cursor et replis Docker ou WSL](#parcours-3--vs-code-cursor-et-replis-docker-ou-wsl)
6. [Premier test complet des quatre sources](#premier-test-complet-des-quatre-sources)
7. [Si ça ne marche pas](#si-ça-ne-marche-pas)
8. [Mentions légales, confidentialité et limites](#mentions-légales-confidentialité-et-limites)

---

## Choisir votre parcours

1. **Vous utilisez Claude Desktop (macOS ou Windows sans blocage Smart App Control)** → installez le bundle en un double-clic au [Parcours 1 — Claude Desktop](#parcours-1--claude-desktop-bundle-mcpb) *(note : non encore éprouvé sur une installation réelle de Claude Desktop, `V-197` / `V-277`)*.
2. **Vous utilisez Claude Code ou un terminal (Linux, macOS ou WSL)** → installez le binaire en une commande et activez les six méthodes de lecture (**skills**) au [Parcours 2 — Claude Code](#parcours-2--claude-code-et-plugin-legifrance).
3. **Vous êtes sous Windows 11 avec Smart App Control actif, ou vous utilisez VS Code / Cursor** → suivez le [Parcours 3 — VS Code, Cursor et replis Docker ou WSL](#parcours-3--vs-code-cursor-et-replis-docker-ou-wsl) (en passant par **Docker** ou **WSL** sous Windows 11, sans jamais désactiver Smart App Control).

Vous souhaitez d'abord essayer le serveur **sans créer de compte PISTE** ? Commencez par l'encadré ci-dessous.

---

## Essai en 2 minutes sans compte PISTE

> **Vous pouvez tester le serveur tout de suite, sans créer de compte sur `piste.gouv.fr`.**
>
> Sans identifiants PISTE, le serveur démarre en **mode dégradé** (les outils Légifrance et Judilibre répondent `[config_error]` sans envoyer de requête), mais les quatre éléments suivants fonctionnent immédiatement :
>
> - **Doctrine fiscale (BOFiP)** : `fr_search_bofip` et `fr_get_bofip` (portail ouvert `data.economie.gouv.fr`, sans compte).
> - **Fiches pratiques (Service-Public)** : `fr_search_service_public` et `fr_get_service_public` (archives publiques du jour de la DILA téléchargées en mémoire, sans compte et sans envoyer vos mots de recherche).
> - **État et couverture** : `fr_coverage` (sans réseau : renvoie le statut `degraded`, la date du jour et les mentions légales).
> - **Les six skills embarquées** (`doctrine-fiscale`, `droits-et-demarches`, `verifier-une-regle-de-droit`, `droit-a-une-date`, `verifier-des-citations`, `lire-la-jurisprudence`) : les deux premières interrogent directement le BOFiP et Service-Public (seule la vérification ultérieure des articles de loi sur Légifrance demandera un compte PISTE).
>
> **Comment faire cet essai en 2 minutes :**
> 1. Installez le binaire ([Parcours 2, étape 1](#étape-1--installer-le-binaire)) ou tirez l'image Docker (`docker pull ghcr.io/muchiny/mcp-legifrance:1.7.0`).
> 2. Déclarez le serveur dans votre client **sans** renseigner `LF_PISTE_CLIENT_ID` ni `LF_PISTE_CLIENT_SECRET` — par exemple, dans un fichier `.mcp.json` pour Claude Code (adaptez le chemin absolu du binaire) :
>    ```json
>    {
>      "mcpServers": {
>        "legifrance": {
>          "type": "stdio",
>          "command": "/home/alice/.mcp-legifrance/bin/mcp-legifrance",
>          "args": ["serve"]
>        }
>      }
>    }
>    ```
>    *(Sous Docker : lancez l'image sans `-e LF_PISTE_CLIENT_ID` ni `-e LF_PISTE_CLIENT_SECRET`.)*
> 3. Posez à votre assistant une question sur Service-Public ou le BOFiP, par exemple : *« Cherche dans Service-Public la fiche sur le délai de rétractation d'un achat en ligne »* ou *« Cherche dans le BOFiP la doctrine sur le crédit d'impôt services à la personne »*.
>
> **Deux limites actuelles à connaître :**
> - **`mcp-legifrance check-config` renvoie le code de sortie `2` (`Result: invalid`)** avec le message `PISTE credentials missing: set LF_PISTE_CLIENT_ID and LF_PISTE_CLIENT_SECRET`. C'est normal tant que vous n'avez pas encore saisi de clés PISTE : cela n'empêche pas le serveur de démarrer et de répondre pour le BOFiP, Service-Public, `fr_coverage` et les skills.
> - **Le bundle MCPB (Claude Desktop) et le registre MCP (`server.json`) exigent encore les deux clés PISTE** (`required: true` dans `packaging/mcpb/manifest.json` et `isRequired: true` dans `server.json`). Pour l'essai sans compte PISTE, passez donc par le binaire local (Claude Code, VS Code, configuration JSON manuelle) ou l'image Docker.

---

## Créer vos clés gratuites sur piste.gouv.fr

Pour accéder à **Légifrance** (codes, lois, décrets, jurisprudence, conventions collectives, CNIL) et à **Judilibre** (décisions de la Cour de cassation, des cours d'appel et des juridictions judiciaires de première instance), vous avez besoin d'une application sur le portail public **PISTE** (<https://piste.gouv.fr>).

- **Gratuit, mais strictement personnel** : le compte PISTE est **nominatif**. Le projet ne fournit aucune clé et les conditions générales d'utilisation (CGU) de PISTE interdisent de partager vos identifiants avec un tiers.
- **Note sur les libellés d'écrans (`V-276`)** : les intitulés exacts des menus du portail `piste.gouv.fr` cités ci-dessous sont *à confirmer lors de la relecture manuelle `V-276`* et peuvent varier légèrement selon la langue d'affichage (français ou anglais). Aucune capture d'écran d'un compte réel n'est reproduite ici.

### Bac à sable (`sandbox`) ou production (`production`) ?

| Environnement | Réglage `LF_PISTE_ENV` | Données servies | Usage conseillé |
|---|---|---|---|
| **Bac à sable** *(défaut du serveur)* | `sandbox` | Données de test, incomplètes, pouvant différer de la réalité ; aucun engagement de service | Essais techniques uniquement |
| **Production** *(recommandé)* | `production` | Bases officielles Légifrance et Judilibre en vigueur | **Tout usage juridique réel** |

**Point crucial :** les clés du bac à sable et celles de la production correspondent à **deux applications distinctes** sur PISTE. Des clés de production envoyées au serveur resté sur son réglage par défaut (`sandbox`) — ou l'inverse — sont systématiquement refusées (`invalid_client`).

### Étapes pas à pas (environ 10 minutes, une seule fois)

1. **Créer votre compte nominatif** sur <https://piste.gouv.fr>, valider votre adresse électronique et accepter les CGU du portail PISTE *(intitulés exacts d'écrans à confirmer lors de `V-276`)*.
2. **Accepter les CGU des deux API gratuites dans le catalogue** *(à faire pour l'environnement choisi, `production` recommandé)* :
   - Ouvrez l'API **Légifrance** (DILA) dans le catalogue des API et acceptez ses conditions d'utilisation ;
   - Ouvrez l'API **Judilibre** (Cour de cassation) dans le catalogue des API et acceptez ses conditions d'utilisation (données ouvertes de la Cour de cassation).
3. **Créer une application** dans l'environnement souhaité (`production` recommandé pour un usage réel, ou `sandbox` pour des essais) *(délai éventuel d'activation en production à confirmer lors de `V-276`)*.
4. **Abonner votre application aux deux API** : dans la page de votre application *(section des API sélectionnées — intitulé exact à confirmer lors de `V-276`)*, cochez **Légifrance** **et** **Judilibre**, puis enregistrez.
   > **Piège fréquent :** si vous oubliez de cocher une API, votre application obtient quand même un jeton OAuth valide, mais chaque appel vers l'API oubliée échoue en erreur HTTP `403`.
5. **Relever vos deux identifiants OAuth** : ouvrez la section **« Identifiants Oauth »** *(ou « OAuth Credentials » en anglais — libellé exact à confirmer lors de `V-276`)* et relevez :
   - votre **Client ID** (pour `LF_PISTE_CLIENT_ID`) ;
   - votre **Client Secret** (pour `LF_PISTE_CLIENT_SECRET`).
   > **Attention :** n'utilisez **pas** la rubrique **« API Keys »** — le serveur n'emploie que l'authentification OAuth2 (`client_credentials`).

---

## Ranger vos clés en sécurité et éviter les fuites

### Ce que le binaire lit (et ne lit pas)

Par conception (voir [`ADR-0005`](adr/0005-pas-de-configuration-distante.md)), le binaire `mcp-legifrance` :
- **ne lit aucun fichier `.env` ni aucun fichier de configuration**, ni sur votre machine ni sur Internet ;
- **n'envoie aucune télémétrie** et ne fait **aucune mise à jour automatique** ;
- **lit uniquement ses variables d'environnement une seule fois au démarrage** : après tout changement de variable, vous devez **redémarrer** votre client MCP.

### Où stocker vos clés (du plus sûr au moins sûr)

1. **Stockage sécurisé de votre client MCP (recommandé)** :
   - dans **Claude Desktop** : les champs secrets du bundle MCPB (`sensitive: true`) ;
   - dans **VS Code** : les invites masquées `promptString` avec `"password": true`.
2. **Fichier privé hors projet, chargé par votre terminal (recommandé pour Claude Code sous Linux, macOS ou WSL)** :
   Créez un dossier accessible uniquement par votre compte utilisateur :
   ```sh
   mkdir -p ~/.config/mcp-legifrance
   chmod 700 ~/.config/mcp-legifrance
   ```
   Créez ensuite le fichier `~/.config/mcp-legifrance/piste.env` avec un éditeur de texte, en y écrivant ces trois lignes (remplacez `production` par `sandbox` si votre application est en bac à sable) :
   ```sh
   LF_PISTE_ENV=production
   LF_PISTE_CLIENT_ID=votre-client-id
   LF_PISTE_CLIENT_SECRET=votre-client-secret
   ```
   Protégez immédiatement le fichier en lecture seule pour votre compte :
   ```sh
   chmod 600 ~/.config/mcp-legifrance/piste.env
   ```
   Avant de lancer `check-config` ou Claude Code, chargez ces variables dans votre terminal :
   ```sh
   set -a; . ~/.config/mcp-legifrance/piste.env; set +a
   ```
   *Précision importante : c'est votre terminal (votre shell) qui lit `piste.env` pour placer les valeurs dans l'environnement du processus — jamais le binaire `mcp-legifrance` lui-même.*
3. **En dernier recours : valeur en clair dans un fichier local de configuration** (par exemple `claude_desktop_config.json` en mode manuel ou `~/.cursor/mcp.json`) : limitez les permissions du fichier à votre seul utilisateur et ne le partagez jamais.

### Ce qu'il ne faut JAMAIS faire

- **Jamais `setx` sous Windows** (`setx LF_PISTE_CLIENT_SECRET …`) : cette commande écrit le secret en clair dans le registre Windows et le laisse dans l'historique PowerShell. Préférez le bundle MCPB, les invites de VS Code ou un gestionnaire de secrets.
- **Jamais passer le secret en argument sur la ligne de commande** (par exemple `claude mcp add --env LF_PISTE_CLIENT_SECRET=…`) : il reste enregistré dans l'historique de votre terminal et peut apparaître dans la liste des processus (`ps`). Le binaire `mcp-legifrance` lui-même n'accepte aucune option de ligne de commande pour un secret.
- **Jamais enregistrer un secret dans un dépôt Git** (ni dans `.mcp.json`, ni dans un fichier `.env` suivi par Git, ni dans un commit ou une pull request).
- **Jamais coller vos identifiants dans une conversation avec une IA**, une capture d'écran, un journal partagé ou une issue GitHub.

### Que faire en cas de fuite ? (Procédure de révocation)

Si votre secret client a été copié par erreur dans un chat, un journal, un fichier partagé ou un dépôt Git :

1. **Réinitialisez immédiatement** vos identifiants OAuth sur <https://piste.gouv.fr> dans les réglages de votre application *(intitulé exact du bouton de réinitialisation à confirmer lors de `V-276`)*.
2. **Signalez la compromission à la DILA et à l'AIFE**, conformément aux CGU de PISTE (contact données personnelles DILA : `rgpd@dila.gouv.fr`, et canaux de support PISTE).
3. **Mettez à jour** votre configuration locale avec les nouvelles clés, supprimez la copie exposée et **redémarrez** votre client MCP.

---

## Installer et configurer votre client

**Principes communs à tous les clients :**
- **Nom du serveur recommandé :** `legifrance`.
- **Commande :** le **chemin absolu** vers le binaire `mcp-legifrance`, suivi de l'argument `serve` (n'écrivez jamais `~` dans un fichier JSON : les clients ne le développent pas).
- **Redémarrage :** une application graphique déjà ouverte ne voit pas les nouvelles variables ni les changements du `PATH` ; fermez-la et rouvrez-la complètement après installation ou modification.

### Vérifier l'intégrité d'un téléchargement (recommandé)

Si vous préférez télécharger une archive ou le bundle `.mcpb` depuis la [page des releases](https://github.com/muchiny/mcp-legifrance/releases) plutôt que de lancer un script d'installation, contrôlez son empreinte SHA-256 contre le fichier `sha256.sum` de la release et sa provenance GitHub :

```sh
# Somme SHA-256 (macOS : shasum -a 256 <fichier> ; Windows PowerShell : Get-FileHash <fichier>)
sha256sum mcp-legifrance-x86_64-unknown-linux-gnu.tar.xz

# Provenance CI GitHub (avec GitHub CLI `gh`)
gh attestation verify mcp-legifrance-x86_64-unknown-linux-gnu.tar.xz \
  --repo muchiny/mcp-legifrance \
  --signer-workflow muchiny/mcp-legifrance/.github/workflows/release.yml \
  --source-ref refs/tags/v1.7.0
```

---

### Parcours 1 — Claude Desktop (bundle MCPB)

> **État de vérification (`V-197`, `V-277`, `V-51`).** Le bundle multi-plateforme `mcp-legifrance-1.7.0.mcpb` et ses six champs de configuration n'ont pas encore été éprouvés sur une installation réelle de Claude Desktop sous macOS ni Windows (`V-197`, `V-277`), et ce que Claude Desktop transmet exactement au modèle n'est pas encore vérifié (`V-51`).
>
> **Utilisateurs Windows 11 :** si Smart App Control est activé sur votre poste, il bloquera l'exécutable non signé contenu dans le bundle. Ne le désactivez pas : utilisez la [variante Docker](#repli-docker-oci--tous-les-clients-et-windows-smart-app-control) ou [WSL](#repli-wsl--windows-11).

#### Voie recommandée : installation par bundle `.mcpb` (sans JSON)

1. Téléchargez `mcp-legifrance-1.7.0.mcpb` sur la [page des releases](https://github.com/muchiny/mcp-legifrance/releases) (remplacez `1.7.0` par la dernière version publiée si besoin).
2. Double-cliquez sur le fichier `.mcpb` ou glissez-le dans les réglages d'extensions de Claude Desktop.
3. Remplissez les **six champs** proposés (le bundle unique choisit automatiquement le bon binaire pour votre machine) :

| Champ affiché | Réglage interne | Obligatoire ? | Valeur à saisir |
|---|---|---|---|
| **PISTE client ID** | `LF_PISTE_CLIENT_ID` | Oui (masqué) | Votre Client ID OAuth PISTE |
| **PISTE client secret** | `LF_PISTE_CLIENT_SECRET` | Oui (masqué) | Votre Client Secret OAuth PISTE |
| **PISTE environment** | `LF_PISTE_ENV` | Non (défaut : `sandbox`) | `production` (recommandé) ou `sandbox` |
| **Tax doctrine source (BOFiP)** | `LF_BOFIP` | Non (défaut : `on`) | `on` pour activer, `off` pour couper |
| **Practical sheets source (Service-Public)** | `LF_SERVICE_PUBLIC` | Non (défaut : `on`) | `on` pour activer, `off` pour couper |
| **Court decisions source (Judilibre)** | `LF_JUDILIBRE` | Non (défaut : `on`) | `on` pour activer, `off` pour couper |

4. **Fermez puis rouvrez Claude Desktop** pour activer le serveur, puis passez à la section [Premier test complet des quatre sources](#premier-test-complet-des-quatre-sources).

#### Alternative : configuration manuelle (`claude_desktop_config.json`)

Si vous préférez installer le binaire à part (ou faire l'essai de 2 minutes sans compte PISTE), installez d'abord le binaire ([Parcours 2, étape 1](#étape-1--installer-le-binaire)), puis éditez `claude_desktop_config.json` (emplacements habituels : `~/Library/Application Support/Claude/claude_desktop_config.json` sous macOS, `%APPDATA%\Claude\claude_desktop_config.json` sous Windows — *emplacements exacts non vérifiés, `V-212`*):

```json
{
  "mcpServers": {
    "legifrance": {
      "command": "/Users/alice/.mcp-legifrance/bin/mcp-legifrance",
      "args": ["serve"],
      "env": {
        "LF_PISTE_ENV": "production",
        "LF_PISTE_CLIENT_ID": "<votre client_id>",
        "LF_PISTE_CLIENT_SECRET": "<votre client_secret>"
      }
    }
  }
}
```

- **Attention :** dans ce fichier manuel, le secret est stocké **en clair sur votre disque**.
- **Sous Windows :** utilisez le chemin absolu avec barres obliques inverses doublées, par exemple `"C:\\Users\\alice\\.mcp-legifrance\\bin\\mcp-legifrance.exe"` (sans `cmd /c`).
- **Essai sans compte PISTE :** omettez simplement les lignes `LF_PISTE_CLIENT_ID` et `LF_PISTE_CLIENT_SECRET` (BOFiP, Service-Public et `fr_coverage` répondent tout de suite).
- Redémarrez complètement Claude Desktop après enregistrement.

---

### Parcours 2 — Claude Code (et plugin `legifrance`)

#### Étape 1 : installer le binaire

Ouvrez un terminal et lancez la commande correspondant à votre système :

```sh
# Linux, macOS et WSL
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/muchiny/mcp-legifrance/releases/download/v1.7.0/mcp-legifrance-installer.sh | sh
```

```powershell
# Windows (PowerShell, hors blocage Smart App Control)
powershell -c "irm https://github.com/muchiny/mcp-legifrance/releases/download/v1.7.0/mcp-legifrance-installer.ps1 | iex"
```

Le binaire est installé dans `~/.mcp-legifrance/bin/mcp-legifrance` (Windows : `%USERPROFILE%\.mcp-legifrance\bin\mcp-legifrance.exe`). Ouvrez un **nouveau terminal** et vérifiez l'installation :

```sh
mcp-legifrance --version
```

*Développeurs Rust uniquement :* vous pouvez aussi compiler depuis le dépôt avec `cargo install --git https://github.com/muchiny/mcp-legifrance --tag v1.7.0 --locked mcp-legifrance` (Rust ≥ 1.88 et compilateur C requis ; binaire non signé ; **n'exécutez jamais** `cargo install mcp-legifrance` sans `--git`, car le projet ne publie rien sur crates.io).

#### Étape 2 : déclarer le serveur dans Claude Code

Chargez d'abord vos variables dans le terminal qui lancera Claude Code (si vous avez suivi la [section 4](#où-stocker-vos-clés-du-plus-sûr-au-moins-sûr)) :

```sh
set -a; . ~/.config/mcp-legifrance/piste.env; set +a
```

*(Pour l'essai en 2 minutes sans compte PISTE, sautez cette ligne : BOFiP, Service-Public, `fr_coverage` et les skills fonctionneront tout de même.)*

Choisissez ensuite l'une des deux méthodes ci-dessous :

- **Méthode A — Fichier `.mcp.json` à la racine d'un projet** (recommandée pour un dossier de travail ; aucun secret en clair car Claude Code remplace `${…}` à l'exécution) :

```json
{
  "mcpServers": {
    "legifrance": {
      "type": "stdio",
      "command": "/home/alice/.mcp-legifrance/bin/mcp-legifrance",
      "args": ["serve"],
      "env": {
        "LF_PISTE_ENV": "production",
        "LF_PISTE_CLIENT_ID": "${LF_PISTE_CLIENT_ID}",
        "LF_PISTE_CLIENT_SECRET": "${LF_PISTE_CLIENT_SECRET}"
      }
    }
  }
}
```

*(Remplacez `/home/alice/` par votre chemin personnel absolu, sans `~` ; remplacez `production` par `sandbox` si votre application PISTE est en bac à sable.)*

- **Méthode B — Déclaration globale en ligne de commande (`--scope user`)** :

```sh
claude mcp add-json --scope user legifrance '{"type":"stdio","command":"/home/alice/.mcp-legifrance/bin/mcp-legifrance","args":["serve"],"env":{"LF_PISTE_ENV":"production","LF_PISTE_CLIENT_ID":"${LF_PISTE_CLIENT_ID}","LF_PISTE_CLIENT_SECRET":"${LF_PISTE_CLIENT_SECRET}"}}'
```

*(N'utilisez pas `claude mcp add --env LF_PISTE_CLIENT_SECRET=…` : le secret resterait dans l'historique du shell.)*

Vérifiez que le serveur est reconnu :

```sh
claude mcp list
```

Puis, dans une session Claude Code, tapez `/mcp` pour confirmer que `legifrance` est connecté.

#### Étape 3 : activer les six skills (méthodes de lecture du droit)

Le projet inclut **six skills** en français qui guident le modèle (ordre des outils, lecture complète avant de citer un montant ou un délai, vérification des citations) : `verifier-une-regle-de-droit`, `droit-a-une-date`, `verifier-des-citations`, `lire-la-jurisprudence`, `doctrine-fiscale` et `droits-et-demarches`.

Elles arrivent par deux chemins — **ne gardez qu'un seul jeu** :

1. **Servies automatiquement par le serveur (`1.7.0` ou plus)** : dans Claude Code en session interactive (version 2.1.332 ou plus, compte Pro, Max ou Ultra — vérifié le 2026-12-01 sur Claude Code 2.1.333), vous n'avez rien de plus à installer. Les six skills apparaissent dans le menu `/` sous `/legifrance:<nom>`.
2. **Par le plugin Claude Code `legifrance`** : indispensable si vous utilisez un binaire `1.6.2`, ou si vous lancez `claude -p`, l'Agent SDK, une session cloud ou un compte Team / Enterprise *(parcours d'installation et détection sur `1.7.0` à confirmer lors de `V-278`)*. Le plugin ne déclare pas le serveur et ne contient aucun identifiant : installez toujours le serveur d'abord.

Dans le terminal :

```sh
claude plugin marketplace add muchiny/mcp-legifrance
claude plugin install legifrance@mcp-legifrance
```

*(En session Claude Code : `/plugin marketplace add muchiny/mcp-legifrance`, puis `/plugin install legifrance@mcp-legifrance` et choisissez la portée proposée. À partir de la release `v1.7.0`, vous pouvez épingler les skills sur une release précise avec `muchiny/mcp-legifrance#v1.7.0` — n'épinglez pas `#v1.6.2` ni une étiquette antérieure, qui ne contiennent pas le plugin.)*

**Mettre à jour le plugin** (les mises à jour ne sont pas automatiques pour un marketplace tiers) :

```sh
claude plugin marketplace update mcp-legifrance
claude plugin update legifrance@mcp-legifrance
```

**Garder un seul jeu de skills :** si vous avez à la fois un binaire `1.7.0` (qui sert les skills) et le plugin installé, Claude Code peut afficher les deux jeux en double *(affichage combiné non encore vérifié)*. Pour n'en garder qu'un :
- soit désinstallez le plugin (`claude plugin uninstall legifrance@mcp-legifrance`) ;
- soit désactivez les skills du serveur dans Claude Code avec la règle de refus `Skill(mcp__legifrance__*)`.

---

### Parcours 3 — VS Code, Cursor et replis Docker ou WSL

> **État de vérification (`V-52`, `V-53`, `V-212`).** Les configurations VS Code et Cursor ci-dessous s'appuient sur la documentation officielle de ces éditeurs ; elles n'ont pas encore été éprouvées sur une installation réelle.

Installez d'abord le binaire ([Parcours 2, étape 1](#étape-1--installer-le-binaire)) — ou passez directement au [repli Docker](#repli-docker-oci--tous-les-clients-et-windows-smart-app-control) ci-dessous si vous êtes sous Windows 11 avec Smart App Control.

#### VS Code (`.vscode/mcp.json`)

Créez le fichier `.vscode/mcp.json` dans votre dossier de travail. Les invites `promptString` avec `"password": true` demandent vos identifiants PISTE au premier démarrage et les gardent en sécurité sans les écrire dans le fichier *(stockage exact des invites à confirmer, `V-212`)* :

```json
{
  "inputs": [
    { "type": "promptString", "id": "lf-client-id", "description": "PISTE client ID", "password": true },
    { "type": "promptString", "id": "lf-client-secret", "description": "PISTE client secret", "password": true }
  ],
  "servers": {
    "legifrance": {
      "type": "stdio",
      "command": "/home/alice/.mcp-legifrance/bin/mcp-legifrance",
      "args": ["serve"],
      "env": {
        "LF_PISTE_ENV": "production",
        "LF_PISTE_CLIENT_ID": "${input:lf-client-id}",
        "LF_PISTE_CLIENT_SECRET": "${input:lf-client-secret}"
      }
    }
  }
}
```

- **Attention :** dans `.vscode/mcp.json`, la clé racine est `"servers"` (et non `"mcpServers"`). VS Code lit aussi un `.mcp.json` à la racine, mais **sans** `inputs` ni substitution : n'y mettez jamais de secret.
- **Variante avec fichier d'environnement :** VS Code accepte `"envFile": "${workspaceFolder}/.env.legifrance"` (fichier ignoré par Git ; c'est VS Code qui lit ce fichier et injecte les variables au lancement, jamais le binaire `mcp-legifrance` ; `${workspaceFolder}` dans `envFile` reste `V-212`).
- **Confirmation des résultats (`V-53`) :** les outils interrogent des sources externes (`openWorldHint: true`) ; VS Code peut demander une confirmation avant de transmettre une réponse au modèle.
- **Galerie MCP de VS Code :** seul le paquet Docker (`oci`) est installable directement depuis la galerie.

#### Cursor (`~/.cursor/mcp.json` ou `.cursor/mcp.json`)

Format, ère de protocole et substitution de variables non encore vérifiés (`V-52`, `V-212`). Dans ce fichier, le secret est en clair : restreignez les droits du fichier et ne le versionnez jamais.

```json
{
  "mcpServers": {
    "legifrance": {
      "command": "/home/alice/.mcp-legifrance/bin/mcp-legifrance",
      "args": ["serve"],
      "env": {
        "LF_PISTE_ENV": "production",
        "LF_PISTE_CLIENT_ID": "<votre client_id>",
        "LF_PISTE_CLIENT_SECRET": "<votre client_secret>"
      }
    }
  }
}
```

#### Pièges JSON classiques à éviter

- **Pas de `~` dans le JSON** : écrivez toujours le chemin complet (`/home/alice/…`, `/Users/alice/…`, `C:\\Users\\alice\\…`).
- **Barres obliques inverses doublées sous Windows** : écrivez `"C:\\Users\\alice\\.mcp-legifrance\\bin\\mcp-legifrance.exe"`, jamais une barre simple (`\U` casse le JSON). Pas besoin de `cmd /c`.
- **Aucune virgule après le dernier élément** d'un bloc `{ … }` ou `[ … ]`.
- **Redémarrez complètement le client** après chaque modification du fichier.

#### Repli Docker (OCI) — tous les clients et Windows Smart App Control

Sous Windows 11, si **Smart App Control** bloque l'exécutable non signé `mcp-legifrance.exe`, **ne désactivez jamais Smart App Control** : passez par l'image Docker officielle via Docker Desktop (`docker.exe` est signé par son éditeur ; fonctionnement réel sous Smart App Control non encore vérifié sur poste physique, `V-173`).

1. Téléchargez l'image officielle :
   ```sh
   docker pull ghcr.io/muchiny/mcp-legifrance:1.7.0
   ```
2. Vérifiez votre configuration (remarquez `-e NOM` **sans** `=valeur`, afin qu'aucun secret n'apparaisse sur la ligne de commande) :
   ```sh
   docker run --rm \
     -e LF_PISTE_CLIENT_ID -e LF_PISTE_CLIENT_SECRET -e LF_PISTE_ENV \
     ghcr.io/muchiny/mcp-legifrance:1.7.0 check-config --online
   ```
3. Déclarez le serveur dans votre client MCP (exemple au format `mcpServers` ; adaptez en `"servers"` + `inputs` pour `.vscode/mcp.json`) :

```json
{
  "mcpServers": {
    "legifrance": {
      "command": "docker",
      "args": [
        "run", "-i", "--rm",
        "-e", "LF_PISTE_CLIENT_ID",
        "-e", "LF_PISTE_CLIENT_SECRET",
        "-e", "LF_PISTE_ENV",
        "-v", "mcp-legifrance-audit:/data/audit",
        "ghcr.io/muchiny/mcp-legifrance:1.7.0"
      ],
      "env": {
        "LF_PISTE_ENV": "production",
        "LF_PISTE_CLIENT_ID": "${LF_PISTE_CLIENT_ID}",
        "LF_PISTE_CLIENT_SECRET": "${LF_PISTE_CLIENT_SECRET}"
      }
    }
  }
}
```

- `-i` est indispensable (dialogue sur l'entrée et la sortie standard).
- `-v mcp-legifrance-audit:/data/audit` conserve le journal d'audit local dans un volume Docker.
- La syntaxe `${…}` fonctionne dans Claude Code ; dans un autre client, utilisez ses propres invites (VS Code) ou variables. Pour un essai sans compte PISTE, omettez simplement les lignes `LF_PISTE_CLIENT_ID` et `LF_PISTE_CLIENT_SECRET`.

#### Repli WSL — Windows 11

Si vous disposez de **WSL2** (Windows Subsystem for Linux) sous Windows 11, vous pouvez installer directement le binaire Linux dans votre distribution WSL avec l'installeur shell (`curl … | sh`, voir [Parcours 2](#parcours-2--claude-code-et-plugin-legifrance)) et y utiliser Claude Code ou VS Code (extension Remote - WSL). Le binaire Linux s'exécute dans WSL sans déclencher le blocage Smart App Control des exécutables Windows non signés *(à confirmer sur poste physique, `V-173`)*.

---

## Premier test complet des quatre sources

Une fois votre client configuré et **redémarré**, faites ces trois contrôles rapides dans l'ordre.

### 1. Contrôle en ligne du jeton OAuth (si vous utilisez le binaire ou Docker)

Dans le même terminal que votre client (après avoir chargé `piste.env` si besoin) :

```sh
mcp-legifrance check-config --online
```

Résultat attendu :
- `LF_PISTE_ENV` affiche `production` (ou `sandbox`), état `ok` ;
- `LF_PISTE_CLIENT_ID` n'affiche que les 4 premiers caractères suivis de `...` ;
- `LF_PISTE_CLIENT_SECRET` affiche `set (N characters)` (jamais le secret) ;
- `Online check: token obtained` et `Result: valid` (code de sortie `0`).

> **Mise en garde importante :** un code `0` de `check-config --online` prouve uniquement que votre configuration est bien formée et que PISTE a délivré un jeton OAuth. **Cette commande n'appelle ni l'API Légifrance ni l'API Judilibre** (ni le BOFiP ni Service-Public). Si votre application PISTE n'est pas abonnée à l'une des deux API, `check-config --online` renvoie tout de même `0` : seule l'étape 3 ci-dessous révèle un éventuel refus HTTP `403`.

### 2. Contrôle de l'état dans votre client MCP (`fr_coverage`)

Dans une nouvelle conversation avec votre assistant, demandez :

> *« Appelle l'outil `fr_coverage` du serveur `legifrance` et indique-moi l'environnement actif, le statut et s'il existe des problèmes de configuration. »*

Vérifiez que la réponse annonce :
- `status: "ok"` (et non `"degraded"`) ;
- `environment: "production"` (si vous avez configuré la production) ;
- `credentials_configured: true` et aucun problème signalé.

### 3. Question de contrôle sur les quatre sources

Posez ensuite cette demande neutre (qui vérifie simultanément Légifrance, Judilibre, le BOFiP et Service-Public, et détecte tout oubli d'abonnement `403`) :

> *« Fais quatre vérifications rapides avec le serveur `legifrance` :*
> *1. Légifrance : résous puis lis l'article 1240 du code civil (`fr_resolve`, `fr_get_text`).*
> *2. Judilibre : cherche un arrêt de la Cour de cassation sur la responsabilité du fait des choses (`fr_search_judilibre`).*
> *3. BOFiP : cherche la doctrine sur le crédit d'impôt services à la personne (`fr_search_bofip`).*
> *4. Service-Public : cherche la fiche pratique sur le délai de rétractation d'un achat en ligne (`fr_search_service_public`).*
> *Pour chacune des quatre sources, indique si l'appel a réussi ou recopie le message d'erreur exact. »*

Si les quatre appels répondent avec des résultats, votre installation est entièrement fonctionnelle.

---

## Si ça ne marche pas

Repérez le message exact affiché par votre client ou par `check-config` :

| Message exact ou symptôme | Cause probable | Comment corriger |
|---|---|---|
| `[config_error] PISTE credentials missing: set LF_PISTE_CLIENT_ID and LF_PISTE_CLIENT_SECRET (from your piste.gouv.fr application, section OAuth Credentials).` *(ou dans `check-config`, code `2` : `PISTE credentials missing: set LF_PISTE_CLIENT_ID and LF_PISTE_CLIENT_SECRET`)* | Les identifiants PISTE ne sont pas présents dans l'environnement du serveur (ou sont vides). Rappel : le binaire ne lit aucun fichier `.env`. | Chargez `piste.env` dans le terminal (`set -a; . ~/.config/mcp-legifrance/piste.env; set +a`) avant de lancer Claude Code, ou renseignez les champs MCPB / VS Code, puis **redémarrez** le client. *(Normal si vous faites l'essai de 2 minutes sans PISTE.)* |
| `[config_error] PISTE rejected the credentials (HTTP 401): check LF_PISTE_CLIENT_ID, LF_PISTE_CLIENT_SECRET and LF_PISTE_ENV.` *(ou `HTTP 400` ; `check-config --online` code `3` : `Online check: credentials refused by PISTE (HTTP 401)` ; journaux : `error invalid_client`)* | Clés `production` utilisées alors que `LF_PISTE_ENV` vaut `sandbox` (défaut), ou l'inverse ; erreur de copier-coller ; ou copie prise dans « API Keys » au lieu de « Identifiants Oauth ». | Vérifiez que `LF_PISTE_ENV` correspond exactement à l'environnement de votre application PISTE (`production` ou `sandbox`), recopiez les clés depuis « Identifiants Oauth », puis redémarrez le client. |
| `[config_error] PISTE denied access (HTTP 403): check that the PISTE application is subscribed to the Legifrance API.` | Le jeton OAuth est accepté (`check-config --online` rend `0`), mais votre application PISTE n'est pas abonnée à l'API **Légifrance** dans cet environnement. | Sur <https://piste.gouv.fr>, acceptez les CGU de l'API Légifrance, cochez-la dans votre application et enregistrez. |
| `[config_error] Your PISTE application is not subscribed to the Judilibre API (free): accept its terms on piste.gouv.fr and tick it in your application.` | Votre application PISTE n'est pas abonnée à l'API **Judilibre** *(note : réponse exacte de PISTE non encore observée en direct, `V-65`)*. | Sur <https://piste.gouv.fr>, acceptez les CGU de l'API Judilibre, cochez-la dans votre application, enregistrez, puis **redémarrez le client MCP** (le serveur attend 10 minutes après un `403` Judilibre tant qu'il n'est pas redémarré). |
| `[config_error] LF_PISTE_ENV='…' is invalid: expected sandbox or production.` *(ou `… points to the PISTE production host but LF_PISTE_ENV is sandbox: set LF_PISTE_ENV=production, or fix the URL.`)* | Faute de frappe (`prod` au lieu de `production`) ou surcharge d'URL vers la production sans `LF_PISTE_ENV=production`. | Écrivez exactement `production` ou `sandbox` dans `LF_PISTE_ENV`, et supprimez toute surcharge `LF_PISTE_OAUTH_URL` / `LF_PISTE_BASE_URL` inutile. |
| `[audit_error] audit log unavailable; the call was not recorded and its result is withheld (see server logs).` | Le journal d'audit local n'a pas pu être écrit (mode `strict` par défaut) : `LF_AUDIT_DIR` relatif (`LF_AUDIT_DIR must be an absolute path`), dossier protégé en écriture, volume `/data/audit` absent dans Docker, lien symbolique ou disque plein. | Lancez `mcp-legifrance check-config` pour voir le chemin effectif du journal et les problèmes. Corrigez les droits du dossier (sous Windows, vérifiez avec `icacls`, `V-165`/`V-167`), ou montez `-v mcp-legifrance-audit:/data/audit` sous Docker. |
| `[upstream_error] Service-Public archive is still downloading; retry in a minute.` | Le premier appel télécharge l'archive du jour (~24 Mo pour Particuliers) ; sur connexion lente, le téléchargement continue au-delà de l'échéance de l'appel (`LF_TOOL_DEADLINE_S`, 60 s par défaut). | Patientez une minute puis réessayez : l'archive reste ensuite en mémoire pendant 24 heures. |
| `[config_error] the BOFiP source is turned off …` *(ou `the Service-Public source is turned off …` / `the Judilibre source is turned off …`)* | La variable (`LF_BOFIP`, `LF_SERVICE_PUBLIC` ou `LF_JUDILIBRE`) vaut `off`, contient une valeur non reconnue (`true`, `1`, `oui` — toute valeur autre que `on` ou `off` coupe la source par sécurité), ou `LF_DILA_DIR` (mode hors ligne) est défini. | Retirez la variable ou définissez-la exactement à `on`, puis redémarrez le client. |
| `[rate_limited] PISTE quota reached; retry in …` *(ou `BOFiP portal quota reached` / `Service-Public server quota reached`)* | Plafond de débit atteint (par défaut 5 req/s sur PISTE, 2 req/s sur le BOFiP). | Attendez le délai annoncé ; ne relancez pas en boucle. |
| `Online check: PISTE could not be reached` *(code `4` de `check-config --online`)* | Coupure réseau, pare-feu ou proxy d'entreprise bloquant l'accès aux hôtes PISTE. | Vérifiez votre connexion et les hôtes autorisés (voir [`README.md` § Hôtes contactés](../README.md#hôtes-contactés)) ; derrière un proxy d'entreprise, vérifiez `HTTPS_PROXY`. |
| `command not found` / commande introuvable / le client MCP ne démarre pas le serveur | Le `PATH` n'est pas encore rechargé, le fichier JSON contient `~`, des barres inverses simples sous Windows, une erreur de syntaxe JSON, ou le client n'a pas été redémarré. | Ouvrez un nouveau terminal, redémarrez complètement le client, vérifiez la validité du JSON et renseignez le **chemin absolu** vers `mcp-legifrance` (avec `\\` sous Windows). |
| Les six skills apparaissent en double dans Claude Code | Le binaire `1.7.0` sert les skills **et** le plugin `legifrance@mcp-legifrance` est également installé. | Gardez un seul jeu : `claude plugin uninstall legifrance@mcp-legifrance`, ou bloquez celles du serveur avec la règle `Skill(mcp__legifrance__*)`. |

### Alertes Windows et macOS

Les binaires et le bundle MCPB ne sont pas signés par un certificat payant (ni Authenticode sous Windows, ni notarisation Apple sous macOS). **Ne désactivez jamais les protections de votre système d'exploitation.**

- **Windows 11 — Smart App Control :** bloque sans exception les exécutables non signés. **Ne désactivez jamais Smart App Control** (sa désactivation est irréversible sans réinstaller Windows). Utilisez l'un des deux replis officiels :
  - l'[image Docker](#repli-docker-oci--tous-les-clients-et-windows-smart-app-control) via Docker Desktop (`docker.exe` est signé par son éditeur) ;
  - ou [WSL](#repli-wsl--windows-11) (binaire Linux natif).
  *(Fonctionnement réel de ces replis sous Smart App Control non encore vérifié sur poste physique, `V-173`. Sous Windows ARM64, l'émulation du binaire x86_64 n'est pas vérifiée, `V-192`.)*
- **Windows — SmartScreen** (téléchargement d'une archive `.zip` ou d'un `.exe` via un navigateur) : Windows peut afficher un avertissement du type « Windows a protégé votre ordinateur » *(libellé exact selon la version de Windows, `V-278`)*. Contrôlez toujours la somme SHA-256 (`Get-FileHash`) et l'attestation GitHub (`gh attestation verify`), puis préférez l'installeur PowerShell, Docker ou WSL — ou autorisez ponctuellement l'exécutable vérifié via « Informations complémentaires » → « Exécuter quand même » *(intitulés selon la version de Windows)*.
- **macOS — Gatekeeper** (téléchargement par navigateur portant l'attribut de quarantaine) : macOS peut indiquer que le développeur ne peut pas être vérifié *(libellé exact selon la version de macOS, `V-278` ; comportement sur un binaire extrait d'un MCPB non vérifié, `V-174`)*. **Ne désactivez jamais Gatekeeper.**
  - Voies recommandées : l'**installeur shell** (`curl … | sh`, qui ne pose pas l'attribut de quarantaine) ou `cargo install --git`.
  - Si vous utilisez une archive téléchargée par navigateur : vérifiez d'abord sa somme SHA-256 (`shasum -a 256`) et l'attestation GitHub, puis suivez la procédure officielle d'Apple pour autoriser ce logiciel précis (Réglages Système → Confidentialité et sécurité → « Ouvrir quand même », *intitulés selon la version de macOS*).

---

## Mentions légales, confidentialité et limites

- **Non-affiliation :** ce logiciel est un projet indépendant et non officiel. Il n'est ni édité, ni approuvé, ni soutenu par la DILA, l'AIFE (qui exploite PISTE), la DGFiP, la Cour de cassation ni aucune autorité publique. *Not affiliated with or endorsed by DILA, AIFE or any French public body.*
- **Compte PISTE nominatif :** votre compte et vos clés PISTE vous sont strictement personnels (CGU PISTE). Ne les partagez jamais ; en cas de compromission, révoquez-les immédiatement sur PISTE et prévenez la DILA et l'AIFE.
- **Bac à sable (`sandbox`) :** ses données sont incomplètes, peuvent différer de la production et n'offrent aucun engagement de service. Utilisez une application de **production** (`LF_PISTE_ENV=production`) pour tout travail juridique réel.
- **Valeur juridique des textes :** les réponses de ce serveur n'ont **aucune valeur juridique opposable** et ne constituent pas un avis juridique. Seules les éditions du **Journal officiel signées électroniquement** font foi. Le **BOFiP** est la doctrine fiscale en vigueur aujourd'hui (et non la loi ; la garantie de l'article L. 80 A du livre des procédures fiscales s'apprécie à la date des opérations en cause). Les fiches **Service-Public** sont un guide administratif dans leur version du jour (et non la loi). Les décisions **Judilibre** sont pseudonymisées : n'essayez jamais d'en réidentifier une partie, et n'employez jamais l'identité des magistrats ou greffiers pour évaluer, analyser, comparer ou prédire leurs pratiques (interdiction pénale, article L. 111-13 du code de l'organisation judiciaire).
- **Licence des données :** les textes officiels servis proviennent de données ouvertes sous **Licence Ouverte 2.0** (Etalab). Quand vous citez un texte obtenu par le serveur, reprenez sa mention de source (`attribution`) et la date de consultation (`consulted_on`, donnée par `fr_coverage`).
- **Confidentialité et hôtes contactés :** le serveur tourne sur votre poste, sans télémétrie ni configuration distante. Seuls sont contactés, à la demande d'un outil : les hôtes officiels de PISTE (Légifrance et Judilibre), `data.economie.gouv.fr` (BOFiP, qui reçoit vos mots de recherche fiscale) et `lecomarquage.service-public.gouv.fr` (Service-Public, téléchargement de l'archive du jour sans aucun mot de recherche ni numéro de fiche). Détail complet dans [`PRIVACY.md`](../PRIVACY.md) et [`README.md` § Hôtes contactés](../README.md#hôtes-contactés).
- **Ce qui n'est pas encore vérifié sur installation réelle :** écrans actuels de `piste.gouv.fr` (`V-276`), bundle MCPB à six champs et comportement dans Claude Desktop (`V-51`, `V-197`, `V-277`), installation du plugin sur `1.7.0` et libellés exacts SmartScreen / Gatekeeper (`V-278`), Cursor (`V-52`), confirmation `openWorldHint` dans VS Code (`V-53`), syntaxes et emplacements détaillés de tous les clients (`V-212`), réponse exacte `403` Judilibre non abonné (`V-65`), droits ACL et chemin d'audit par défaut sous Windows (`V-165`, `V-167`), replis sous Smart App Control (`V-173`), quarantaine macOS d'un MCPB (`V-174`) et émulation Windows ARM64 (`V-192`). Voir aussi [`README.md` § Ce qui n'est pas encore vérifié](../README.md#ce-qui-nest-pas-encore-vérifié).

### Pour aller plus loin

- [README principal](../README.md) : liste des dix-neuf outils, réglages avancés (`LF_PISTE_RPS`, délais…), mode hors ligne (index local DILA) et migration depuis `fr-eli-mcp`.
- [Politique de confidentialité (`PRIVACY.md`)](../PRIVACY.md) : inventaire exact des données envoyées et conservées localement.
- [Politique de sécurité (`SECURITY.md`)](../SECURITY.md) : modèle de menace, limites connues et signalement privé d'une vulnérabilité.
- [Journal des modifications (`CHANGELOG.md`)](../CHANGELOG.md) : nouveautés par version.
