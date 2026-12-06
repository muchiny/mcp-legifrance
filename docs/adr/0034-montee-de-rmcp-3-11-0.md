# ADR-0034 — Montée de rmcp à 3.11.0 (exception à la règle d'âge, sans motif de sécurité)

- **Statut** : Accepté
- **Date** : 2026-11-26
- **Jalons concernés** : version qui suit la 1.5.0 (numéro non décidé le 2026-11-26)
- **Questions liées** : — (décision du propriétaire du 2026-11-26 : « bump tout en 3.11.0 », sans attendre l'éligibilité du 2026-12-01)
- Amendements : AM-102 (00 §14). Révise l'épinglage d'[ADR-0026](0026-montee-de-rmcp-3-9-0.md) (`=3.9.0` devient `=3.11.0`), donc celui d'[ADR-0003](0003-mcp-2026-07-28-dual-era-rmcp.md) ; le reste de ces deux ADR est inchangé. Les numéros ADR-0025 et AM-89 restent réservés (ADR-0026).

## Contexte

- `rmcp` et `rmcp-macros` sont épinglés `=3.9.0` depuis le 2026-11-11 (ADR-0026). Deux versions ont paru depuis (releases `rmcp-v3.10.0` du 2026-11-12 et `rmcp-v3.11.0` du 2026-11-17, lues le 2026-11-26) ; 3.11.0 est la dernière version publiée.
- **Aucun motif de sécurité.** La base RustSec locale (dernier commit du 2026-11-25) porte quatre avis sur `rmcp` (RUSTSEC-2026-0189, -0457, -0461 et -0462), tous corrigés au plus tard en 3.9.0, et aucun sur `rmcp-macros`. `cargo deny` passe avec 3.11.0 (mesure du 2026-11-26). L'exception `security-fix` (00 §2, 06 §13.1, CONTRIBUTING « Dépendances ») ne s'applique donc pas.
- Âge (sortie de `make min-age` du 2026-11-26, base `origin/main`) : `rmcp` 3.11.0 est publié le 2026-11-17T15:32:59Z et `rmcp-macros` 3.11.0 le 2026-11-17T15:32:34Z ; ils ont 8 jours et sont éligibles le 2026-12-01.
- Ce que 3.10.0 et 3.11.0 changent pour un serveur, d'après leurs notes et la lecture du code (annexe D §9.6) :

  | PR amont | Version | Objet | Effet sur nous |
  |---|---|---|---|
  | #1340 | 3.11.0 | pour un pair d'avant 2026-07-28, un `outputSchema` dont la racine n'est pas un objet est retiré de `tools/list`, et un `structuredContent` non objet passe en bloc de texte (corrige l'issue #1337 de l'annexe D §9.1) | aucun : nos 17 `outputSchema` ont une racine `object` ; le SDK double désormais la parade « `struct` à la racine » |
  | #1446 | 3.11.0 | les corps par défaut de `tools/list`, `prompts/list`, `resources/list`, `resources/templates/list` et `completion/complete` répondent `-32601` quand la capacité n'est pas annoncée | aucun : `LegifranceServer` écrit lui-même ces cinq méthodes (`crates/lf-adapter-mcp/src/server.rs:316`, `:345`, `:354`, `:379`, `:399`) |
  | #1428 | 3.10.0 | filtre des annotations `x-mcp-header` côté client : les mots-clés `dependencies` et `dependentRequired` ne font plus écarter un outil | aucun : code de la feature `client-side-sse`, compilée dans aucune configuration du projet ; aucun descripteur n'emploie `x-mcp-header` ni ces mots-clés |
  | #1246 | 3.11.0 | réponses Streamable HTTP mises en mémoire avec une borne | aucun : code des clients HTTP (`transport-streamable-http-client-*`), compilé dans aucune configuration du projet |

## Décision

1. **Épinglage exact `=3.11.0`** de `rmcp` et de `rmcp-macros` dans `[workspace.dependencies]` (`Cargo.toml`) et dans la table `PINNED` de `check-arch` (`xtask/src/arch.rs`). La politique d'ADR-0003 (épinglage exact des deux crates, montée manuelle et testée) est inchangée ; seule la version change.
2. **Exception à la règle d'âge, décidée par le propriétaire et sans motif de sécurité** (00 §2) pour `rmcp` et `rmcp-macros` 3.11.0, verrouillés 5 jours avant leur éligibilité du 2026-12-01. Le libellé `security-fix` n'est pas posé, `MIN_AGE_DAYS` reste à 14 et `make min-age` n'est pas lancé avec `SECURITY_FIX=true` : l'étape `min-age` du job `deny` reste rouge sur la PR jusqu'au 2026-12-01, puis passe seule à la relance. L'exception ne couvre que ces deux paquets et ne modifie pas la règle.
3. **Aucune entrée nouvelle dans `Cargo.lock`.** `rmcp` 3.11.0 dépend en plus de `percent-encoding`, `unicode-general-category` et `unicode-normalization`, déjà au verrou (2.3.2, 1.1.0 et 0.1.26) ; seules changent la version et la somme des deux paquets, et la liste des dépendances de `rmcp`. `THIRD_PARTY_LICENSES.md` est régénéré dans la même PR (cargo-about 0.9.2).
4. `deny.toml` : aucune règle ne change ; trois motifs citent maintenant 3.11.0. `sha2` reste admis sous `rmcp` (ADR-0026, décision 4) et `const-oid` reste à 0.10.2.
5. Aucune ligne de code de production ou de test n'est adaptée à `rmcp` 3.11.0, hors la table `PINNED` et ses tests. `PreLifecycleFilter` reste : le constat 1 de l'annexe D §9.2 n'est pas corrigé en amont.

## Conséquences

### Positives

- Le projet suit la dernière version publiée de `rmcp` ; l'écart à relire à la prochaine montée repart de zéro.
- L'issue #1337 est corrigée dans la version épinglée (#1340) ; il reste trois issues ouvertes parmi les sept de l'annexe D §9.1 (#1347, #1325, #1108).

### Négatives

- Une exception à la règle d'âge qui ne repose sur aucun avis : la porte `min-age` est rouge sur la PR jusqu'au 2026-12-01, et la fusion avant cette date se fait en le sachant.
- `rmcp` a trois dépendances directes de plus, non optionnelles (module `model/skill.rs`, que le projet n'emploie pas).
- Les numéros de ligne de `rmcp` cités dans les ADR, dans l'annexe D §9.1 à §9.5 et dans les commentaires du code sont ceux de 3.5.1 ou de 3.9.0 ; l'annexe D §9.6 donne ceux de 3.11.0.

### À surveiller

- **Mesuré le 2026-11-26 avec `rmcp` 3.11.0** (Linux, toolchain 1.99.0, `make -k ci`) : compilation `--all-features` et toutes les suites de tests vertes sans changement de source ; clippy et rustdoc verts ; couverture à 100 % (régions, fonctions, lignes) ; verrou des descripteurs inchangé (`lock-descriptors --check` ok ; `tools/list` 49 792 octets, 17 outils ; instructions 3 937 caractères pour un plafond de 4 000) ; golden de parité identique ; `cargo deny` ok. `arch` a échoué à ce passage, la table `PINNED` n'étant pas encore montée, et passe depuis. La MSRV de `rmcp` et de `rmcp-macros` 3.11.0 est 1.88 (`rust-version` de leur `Cargo.toml`), comme en 3.9.0.
- **NON VÉRIFIÉ en local** : build à la MSRV 1.88 (CI), macOS, Windows, et la suite officielle de conformité HTTP, qui ne tourne que dans le job `conformance-http` de la CI (`.github/workflows/conformance-http.yml`, révisions 2026-07-28 puis 2025-11-25) et n'a pas été relancée à la main. `tests/conformance-baseline.yml` n'est pas modifié ; l'exemple `conformance_server` écrit lui aussi les cinq méthodes de #1446 et ne rend aucune sortie structurée (lecture).
- **NON VÉRIFIÉ : aucun rejeu de production ni comparaison hors ligne des binaires** 3.9.0 et 3.11.0 (celle d'ADR-0026 n'est pas refaite).
- Les constats de lecture de l'annexe D §9.2 sont relus sur 3.11.0 par comparaison des sources publiées, sans mesure (annexe D §9.6) : 23 constats inchangés, 2 qui changent de façon additive (7 et 21, par #1340), aucun au rouge.
- Procédure pour la prochaine montée : annexe D §9.4.

### Tests qui la gardent

- `make arch` : `check-arch` exige `=3.11.0` pour les deux crates (table `PINNED`, tests du module `tests` de `xtask/src/arch.rs`).
- `make deny` ; `make min-age`, rouge jusqu'au 2026-12-01 pour ces deux paquets.
- `cargo xtask lock-descriptors --check` (inclus dans `make lock`) : le verrou des descripteurs ne change pas.
- `legacy_tools_call_structured_content_is_object` et la transcription `legacy_2025_06_18` (C-21, 06 §6.1) : le `structuredContent` servi à un pair legacy reste un objet, que #1340 s'applique ou non.

## Alternatives envisagées

| Option | Raison du rejet |
|---|---|
| Rester à `=3.9.0` | Aucun avis ne l'interdit. Le propriétaire a choisi de monter (2026-11-26). |
| Attendre le 2026-12-01 pour monter sans exception | Même résultat cinq jours plus tard, sans porte rouge. Écartée par la décision du propriétaire. |
| Monter à 3.10.0 seulement (release du 2026-11-12, 14 jours le 2026-11-26 ; `pubtime` de crates.io non lu) | N'apporte ni #1340 ni #1446, et demande une seconde montée pour atteindre la dernière version. |
| Poser le libellé `security-fix` ou baisser `MIN_AGE_DAYS` pour verdir la porte | Faux : aucun avis ne vise 3.9.0. La porte rouge dit la vérité jusqu'au 2026-12-01. |

## Références et sources

- [00-decisions.md](../plan/00-decisions.md) §2 (âge minimal), §6 (SDK), §14 (AM-102) ; [ADR-0003](0003-mcp-2026-07-28-dual-era-rmcp.md) ; [ADR-0026](0026-montee-de-rmcp-3-9-0.md) ; [annexe D](../plan/annexes/D-mcp-2026-07-28.md) §9.4 et §9.6.
- [CONTRIBUTING.md](../../CONTRIBUTING.md) « Dépendances » ; [06-qualite.md](../plan/06-qualite.md) §13.1.
- Notes des releases `rmcp-v3.10.0` et `rmcp-v3.11.0`, issues #1337, #1347, #1325 et #1108 : https://github.com/modelcontextprotocol/rust-sdk (tags `rmcp-v3.9.0` et `rmcp-v3.11.0`). Avis : base RustSec.
