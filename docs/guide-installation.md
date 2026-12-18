# Guide d'installation pas à pas (`mcp-legifrance` v1.12.0)

> **Mentions importantes**
> - **Projet non officiel, sans lien avec la DILA.** Ce serveur interroge directement les API publiques officielles depuis votre ordinateur, sans serveur intermédiaire.
> - **Compte PISTE strictement personnel et nominatif.** Vos identifiants PISTE vous appartiennent (conditions d'utilisation de PISTE) : le projet n'en fournit aucun et leur partage est interdit.
> - **Bac à sable vs production.** Le serveur démarre sur le bac à sable (`sandbox`) par défaut : ses données sont incomplètes et sans engagement de service. Pour un usage juridique fiable, utilisez une application **production** (`LF_PISTE_ENV=production`).
> - **Non-opposabilité.** Les textes sont rendus tels que publiés par leurs sources officielles ; seul le Journal officiel authentifié fait foi.

---

## 1. Quel parcours choisir ? (3 lignes)

- **Vous utilisez Claude Desktop (sans terminal)** → suivez le [Parcours 1 : Claude Desktop (bundle MCPB)](#parcours-1--claude-desktop-bundle-mcpb).
- **Vous utilisez Claude Code ou un terminal Linux / macOS** → suivez le [Parcours 2 : Claude Code + plugin](#parcours-2--claude-code--plugin-des-7-skills).
- **Vous êtes sous Windows 11 avec Smart App Control actif (ou utilisez VS Code / Cursor)** → suivez le [Parcours 3 : VS Code, Cursor et replis Docker / WSL](#parcours-3--vs-code-cursor-et-replis-docker--wsl).

---

## 2. Essayer en 2 minutes sans compte PISTE

Avant même de créer un compte sur `piste.gouv.fr`, vous pouvez lancer le serveur et tester immédiatement **les sources sans compte** :

- **Doctrine fiscale (BOFiP)** : `fr_search_bofip`, `fr_get_bofip` (en vigueur et historique depuis 2012) ;
- **Fiches pratiques (Service-Public.gouv.fr & Entreprendre)** : `fr_search_service_public`, `fr_get_service_public` ;
- **Droit européen (EUR-Lex, CJUE, CEDH)** : `fr_search_eu`, `fr_get_eu` ;
- **Calcul des délais légaux (hors ligne)** : `fr_compute_deadline` ;
- **Couverture et état** : `fr_coverage` et les **7 skills** embarquées.

### Exemple rapide (Linux / macOS)

```sh
curl --proto '=https' --tlsv1.2 -LsSf \
  https://github.com/muchiny/mcp-legifrance/releases/download/v1.12.0/mcp-legifrance-installer.sh | sh
```

Déclarez ensuite le binaire (`~/.mcp-legifrance/bin/mcp-legifrance`, argument `serve`) dans votre client MCP sans variable PISTE, puis posez une question comme :
> « Vérifie `fr_coverage`, puis cherche la fiche Service-Public sur le délai de rétractation et calcule une échéance de 14 jours à compter d'aujourd'hui. »

**Deux limites normales sans identifiants PISTE :**
1. `mcp-legifrance check-config` retourne le code de sortie `2` tant que `LF_PISTE_CLIENT_ID` et `LF_PISTE_CLIENT_SECRET` manquent — c'est attendu, mais le serveur `serve` démarre quand même en mode dégradé pour les sources ci-dessus.
2. Le bundle MCPB de Claude Desktop (et `server.json`) demandent des clés PISTE renseignées dans le formulaire (`required: true`) : pour Claude Desktop via MCPB, passez d'abord par l'étape 3 ci-dessous.

---

## 3. Créer votre application gratuite sur `piste.gouv.fr`

L'accès aux API **Légifrance** (codes, lois, décrets, Journal officiel `JORF`, jurisprudence, conventions collectives) et **Judilibre** (décisions judiciaires de la Cour de cassation, cours d'appel, tribunaux judiciaires, tribunaux de commerce et conseils de prud'hommes) est **gratuit**, via le portail gouvernemental PISTE.

> *Note sur les libellés d'écrans (`V-276`)* : les intitulés ci-dessous reflètent le parcours usuel de la console `https://piste.gouv.fr` (relevé de référence du dépôt ; les intitulés exacts de certains boutons peuvent évoluer dans l'interface PISTE).

1. **Créer un compte nominatif** sur <https://piste.gouv.fr> et valider votre adresse électronique.
2. **S'abonner aux deux API gratuites** dans le catalogue PISTE :
   - Ouvrez l'API **Légifrance** (DILA) et acceptez ses conditions d'utilisation.
   - Ouvrez l'API **Judilibre** (Cour de cassation) et acceptez ses conditions d'utilisation.
   *(Sans l'abonnement à Judilibre, les outils Légifrance fonctionnent mais `fr_search_judilibre` / `fr_get_judilibre` répondront une erreur `403`.)*
3. **Créer une application** :
   - Pour un usage juridique réel, créez une application dans l'environnement **Production** (`LF_PISTE_ENV=production`).
   - Vous pouvez aussi créer une application **Sandbox** séparée pour des essais techniques ; attention : les identifiants **sandbox** et **production** sont **distincts** et ne sont pas interchangeables (utiliser les clés d'un environnement dans l'autre provoque `invalid_client`).
   - Dans l'application créée, cochez les deux API **Légifrance** et **Judilibre**, puis enregistrez.
   - En production, une courte activation peut être nécessaire après la création ou l'ajout d'une API.
4. **Relever vos identifiants OAuth** :
   - Ouvrez la section **« Identifiants Oauth »** (ou *OAuth Credentials*) de l'application — **pas** la rubrique « API Keys ».
   - Relevez le **Client ID** (`LF_PISTE_CLIENT_ID`) et le **Client Secret** (`LF_PISTE_CLIENT_SECRET`).

---

## 4. Ranger vos identifiants en sécurité

Le binaire `mcp-legifrance` suit une règle stricte (`ADR-0005`) : **il ne lit aucun fichier `.env` ni aucun fichier de configuration local ou distant.** Il lit uniquement les variables d'environnement transmises au démarrage par votre client MCP ou votre shell.

### Solutions recommandées (de la plus sûre à la plus simple)

1. **Stockage sécurisé du client** : champs sensibles du bundle MCPB (Claude Desktop) ou invites `promptString` (`"password": true`) de VS Code.
2. **Fichier privé hors dépôt chargé par votre shell** (Linux / macOS / WSL) :
   ```sh
   mkdir -p ~/.config/mcp-legifrance && chmod 700 ~/.config/mcp-legifrance
   # Créez ~/.config/mcp-legifrance/piste.env avec vos clés :
   #   LF_PISTE_ENV=production
   #   LF_PISTE_CLIENT_ID=<votre Client ID>
   #   LF_PISTE_CLIENT_SECRET=<votre Client Secret>
   chmod 600 ~/.config/mcp-legifrance/piste.env
   ```
   Puis chargez-le dans le terminal avant de lancer votre client :
   ```sh
   set -a; . ~/.config/mcp-legifrance/piste.env; set +a
   ```

### Ce qu'il ne faut jamais faire

- **Jamais** dans un dépôt Git, un partage réseau, un courriel, une issue GitHub ou une conversation avec un assistant IA.
- **Jamais** en argument de ligne de commande (par exemple `claude mcp add --env LF_PISTE_CLIENT_SECRET=...`) : la valeur reste dans l'historique du shell et est visible dans la liste des processus.
- **Jamais** avec `setx` sous Windows : la valeur est enregistrée en clair dans le registre Windows et dans l'historique PowerShell.

### En cas de fuite de vos clés

1. **Réinitialisez immédiatement** le secret (ou supprimez l'application) dans la console <https://piste.gouv.fr>.
2. **Signalez l'incident à la DILA et à l'AIFE**, conformément aux conditions d'utilisation de PISTE.

---

## 5. Installer et brancher votre client MCP

### Parcours 1 — Claude Desktop (bundle MCPB)

> *État de vérification* : le chargement graphique du bundle dans Claude Desktop n'a pas encore été éprouvé sur un poste tiers (`V-197` / `V-277`) ; le paquet est en revanche contrôlé automatiquement sur 4 plateformes en CI. Les binaires et le bundle MCPB ne sont pas signés (voir la fiche de dépannage ci-dessous).

1. Téléchargez **`mcp-legifrance-1.12.0.mcpb`** depuis la [page des releases GitHub](https://github.com/muchiny/mcp-legifrance/releases/tag/v1.12.0).
2. Double-cliquez sur le fichier (ou glissez-le dans les réglages d'extensions de Claude Desktop).
3. Renseignez les **sept champs** proposés par l'extension :
   - **PISTE client ID** *(obligatoire, masqué)* ;
   - **PISTE client secret** *(obligatoire, masqué)* ;
   - **PISTE environment** : `production` (ou `sandbox` par défaut) ;
   - **Tax doctrine source (BOFiP)** : `on` par défaut ;
   - **Practical sheets source (Service-Public)** : `on` par défaut ;
   - **Court decisions source (Judilibre)** : `on` par défaut ;
   - **European law source (EUR-Lex / CJEU / ECHR)** : `on` par défaut.
4. Redémarrez complètement Claude Desktop si le serveur n'apparaît pas immédiatement.

*(Si vous préférez le fichier manuel `claude_desktop_config.json`, reportez-vous à la section [Claude Desktop](../README.md#claude-desktop) du `README.md`.)*

---

### Parcours 2 — Claude Code (+ plugin des 7 skills)

1. **Installez le binaire** (Linux / macOS) :
   ```sh
   curl --proto '=https' --tlsv1.2 -LsSf \
     https://github.com/muchiny/mcp-legifrance/releases/download/v1.12.0/mcp-legifrance-installer.sh | sh
   ```
   *(Sous Windows PowerShell : voir la section [Installeurs](../README.md#installeurs-linux-macos-windows) du `README.md`.)*
   Le binaire est installé dans `~/.mcp-legifrance/bin/mcp-legifrance`.

2. **Déclarez le serveur** dans `.mcp.json` (sans secret en clair : `${NOM}` lit votre environnement shell) :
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
   Remplacez `/home/alice/...` par le chemin absolu réel (n'utilisez pas `~` dans un fichier JSON).

3. **Skills (méthodes de lecture juridique)** :
   - Avec `mcp-legifrance` `1.7.0` ou plus, le serveur sert déjà directement les **7 skills** en session interactive Claude Code (`/legifrance:<skill>`).
   - Si votre session ne charge pas les skills du serveur (par exemple `claude -p`, Agent SDK ou certains comptes d'organisation), installez le plugin épinglé sur la même version :
     ```sh
     claude plugin marketplace add muchiny/mcp-legifrance#v1.12.0
     claude plugin install legifrance@mcp-legifrance
     ```
   - **Un seul jeu à la fois** : si vous voyez deux fois les mêmes skills, désinstallez le plugin (`claude plugin uninstall legifrance@mcp-legifrance`) ou masquez celles du serveur dans Claude Code avec la règle de refus `Skill(mcp__legifrance__*)`.
   - Pour mettre à jour le plugin lors d'une nouvelle release : `claude plugin marketplace update mcp-legifrance` puis `claude plugin update legifrance@mcp-legifrance`.

---

### Parcours 3 — VS Code, Cursor et replis Docker / WSL

> *État de vérification* : les syntaxes VS Code et Cursor ont été relevées dans leurs documentations officielles et n'ont pas été éprouvées en installation complète sur chaque OS (`V-51`, `V-52`, `V-278`).

#### VS Code (`.vscode/mcp.json`, invites sécurisées)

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

#### Cursor (`~/.cursor/mcp.json` ou `.cursor/mcp.json`)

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

#### Pièges JSON courants
- Utilisez toujours un **chemin absolu** (jamais `~`).
- Sous Windows, **doublez les barres obliques inverses** : `"C:\\Users\\alice\\.mcp-legifrance\\bin\\mcp-legifrance.exe"`.
- **Redémarrez** le client après installation ou modification de sa configuration.

#### Repli Docker / OCI (recommandé sous Windows 11 avec Smart App Control)

Si Windows Smart App Control bloque l'exécutable non signé, **ne le désactivez pas** : utilisez l'image officielle `ghcr.io/muchiny/mcp-legifrance:1.12.0` (ou WSL sous Windows) :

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
        "ghcr.io/muchiny/mcp-legifrance:1.12.0"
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

---

## 6. Premier test complet des sources

1. **Dans votre terminal** (avec vos variables d'environnement chargées) :
   ```sh
   mcp-legifrance --version
   mcp-legifrance check-config --online
   ```
   Un code de sortie `0` confirme que le jeton OAuth2 PISTE est bien délivré.
   **Attention** : `check-config --online` vérifie uniquement l'obtention du jeton OAuth2, pas l'abonnement de votre application aux API Légifrance ni Judilibre.

2. **Dans votre client MCP**, demandez au modèle :
   > « Appelle `fr_coverage` (vérifie que l'environnement est `production`), puis teste une recherche courte sur Légifrance (`article 1240 du code civil`), Judilibre, BOFiP, Service-Public et droit européen (`CELEX:32016R0679`). »

Si l'une des deux API PISTE renvoie `403`, vous le saurez immédiatement avant votre première vraie recherche.

---

## 7. Si ça ne marche pas (dépannage)

| Symptôme ou message exact | Cause probable | Correctif |
|---|---|---|
| `invalid_client` (HTTP 400 OAuth2) | Clés sandbox utilisées avec `LF_PISTE_ENV=production` (ou l'inverse), ou secret copié depuis « API Keys » au lieu d'« Identifiants Oauth », ou faute de copie. | Vérifiez que l'environnement (`sandbox` / `production`) correspond à l'application PISTE et recopiez `Client ID` et `Client Secret` depuis « Identifiants Oauth ». |
| HTTP `403` sur les outils Légifrance | L'application PISTE n'est pas abonnée à l'API Légifrance (ou l'abonnement production est en cours d'activation). | Dans `piste.gouv.fr`, ouvrez l'application, cochez l'API **Légifrance**, acceptez les CGU et enregistrez. |
| `Your PISTE application is not subscribed to the Judilibre API` (HTTP `403`) | L'application PISTE est abonnée à Légifrance mais pas à Judilibre. | Dans `piste.gouv.fr`, abonnez la même application à l'API **Judilibre** (gratuite), puis redémarrez le serveur (sinon il attend 10 min avant de réessayer). |
| `PISTE credentials missing` | `LF_PISTE_CLIENT_ID` ou `LF_PISTE_CLIENT_SECRET` n'est pas transmis au processus du serveur. | Vérifiez que les variables sont exportées dans le shell avant lancement (`set -a; . ~/.config/mcp-legifrance/piste.env; set +a`) ou renseignées dans le client. |
| `audit log unavailable` / `[audit_error]` | Le répertoire d'audit (`LF_AUDIT_DIR` ou dossier par défaut) n'est pas inscriptible ou pointe sur un lien symbolique. | Vérifiez les droits du dossier affiché par `mcp-legifrance check-config`, ou définissez `LF_AUDIT_DIR` vers un dossier privé existant (ou `LF_AUDIT_MODE=best-effort`). |
| `Service-Public archive is still downloading; retry in a minute.` | Le premier téléchargement quotidien (~24 Mo) dépasse `LF_TOOL_DEADLINE_S` (60 s) sur une connexion lente. | Patientez une minute et relancez : le téléchargement continue en arrière-plan. |
| `command not found` / serveur introuvable | Le client graphique n'hérite pas du nouveau `PATH`. | Remplacez `mcp-legifrance` par son **chemin absolu** (`~/.mcp-legifrance/bin/mcp-legifrance` développé) et redémarrez le client. |
| Alerte Windows (SmartScreen / Smart App Control, libellé selon la version de Windows) | Les binaires publiés ne sont pas signés Authenticode. | **Ne désactivez jamais Smart App Control.** Passez par l'[image Docker](#repli-docker--oci-recommandé-sous-windows-11-avec-smart-app-control) ou WSL. Vérifiez toujours les sommes SHA-256 et `gh attestation verify` (voir [`README.md`](../README.md#vérifier-un-téléchargement)). |
| Alerte macOS (Gatekeeper, libellé selon la version de macOS) | Les binaires publiés ne sont pas notarisés par Apple. | **Ne désactivez jamais Gatekeeper.** Vérifiez la somme SHA-256 et la provenance GitHub, puis autorisez ponctuellement le binaire dans *Réglages Système → Confidentialité et sécurité* ou passez par l'image Docker. |

---

## Aller plus loin

- Référence complète des 22 outils, variables d'environnement et mode hors ligne DILA : [`README.md`](../README.md).
- Politique de sécurité et signalement de vulnérabilité : [`SECURITY.md`](../SECURITY.md).
- Confidentialité et hôtes contactés : [`PRIVACY.md`](../PRIVACY.md).
