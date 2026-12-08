# ADR-0042 — BOFiP : versions historiques via `bofip.impots.gouv.fr` et reconnaissance des citations `BOI-…` et annexes CGI

- **Statut** : **Accepté** (PR #149 fusionnée le 2026-12-08 ; révise [ADR-0028](0028-bofip-doctrine-fiscale.md) décisions 4 et 11 et complète [AM-85](../plan/00-decisions.md#14-journal-des-amendements)). Décisions du propriétaire du 2026-12-07 : Q67 et Q69 (lecture des versions passées sur `bofip.impots.gouv.fr` après contrôle `robots.txt`/CGU + citations `BOI-…` et annexes CGI dans `fr_resolve`/`fr_verify_citations`).
- **Date** : 2026-12-07
- **Jalons concernés** : MBH (BOFiP historique et citations, 07 §2.22), après `MJO` et après la levée de **V-285**, **V-286**, **V-288** et **V-289**. Ajouts sur la surface MCP (05 §9.5) : version mineure visée **1.11.0**.
- **Questions liées** : Q31 (citations `BOI-…` reportées d'ADR-0028, reprise ici), Q67 (plan en 3 jalons), Q69 (historique BOFiP sur `bofip.impots.gouv.fr` + extensions parseur de citations), décidée le 2026-12-07.
- **Vérifications** : **V-285**, **V-286**, V-287 (non bloquante), **V-288** et **V-289** (09 §2.31).
- **Amendements** : AM-110 (00 §14). Révise [ADR-0028](0028-bofip-doctrine-fiscale.md) (décision 4 : second hôte `bofip.impots.gouv.fr` pour l'historique seul ; décision 11 : citations `BOI-…`) et amende [00-decisions.md](../plan/00-decisions.md) §0, §1, §2, §3, §4, §7 et §11.

## Contexte

- **Opposabilité datée de la doctrine fiscale (`FR-106`).** L'article L. 80 A du LPF (vérifié dans `LEGIARTI000037312533`, V-225) protège le contribuable contre un changement de doctrine selon l'interprétation publiée **à la date des opérations en cause**. Aujourd'hui `fr_get_bofip` lit uniquement `bofip-vigueur` (en vigueur aujourd'hui).
- **Faits mesurés le 2026-12-07 (0 appel PISTE).**
  - Sur `data.economie.gouv.fr`, seul `bofip-vigueur` (9 182 publications) et `bofip-impots` (7 enregistrements : 1 stock annuel `2025-12-24` + 6 flux hebdomadaires récents) existent ; aucun jeu open data ne porte l'historique multi-années. `https://bofip.impots.gouv.fr/opendata/` rend `404`.
  - En revanche, `https://bofip.impots.gouv.fr/robots.txt` autorise `/bofip/` (règles Drupal standard : `/core/`, `/profiles/` interdits), et la lecture directe d'un permalien (`https://bofip.impots.gouv.fr/bofip/627-PGP.html/identifiant=BOI-SJ-RES-10-10-10-20200304`, puis version passée `20130718`) rend `HTTP 200` (`105 168` octets) sans clé ni blocage anti-bot, avec le sélecteur complet `block-affichageversionsboiblock` (`Version en vigueur du 18/07/2013 au 04/03/2020`, `du 12/09/2012 au 18/07/2013`) et le texte structuré dans `<article class="bofip-content full clearfix">`.
- **Lacunes connues du parseur de citations.** `fr_resolve` et `fr_verify_citations` ignorent encore les références `BOI-…` (Q31), la forme longue des annexes du CGI (« article 75 de l'annexe II au code général des impôts », relevé du 2026-11-16), `art. 757 b` en minuscule (rejeté par AM-85), `N° de pourvoi :` avec deux-points et les dates à tirets hors jurisprudence (`CHANGELOG.md` `[1.2.0]`).

## Décision

1. **Lecture des versions historiques dans `fr_get_bofip` (`version_date?`, 0 nouvel outil, Q69).**
   - **Appel sans `version_date`** : parcours 100 % inchangé sur `data.economie.gouv.fr` (**0 requête** vers `bofip.impots.gouv.fr`).
   - **Appel avec `version_date` (`YYYY-MM-DD`, borné `2012-09-12..=aujourd'hui`)** : `lf-adapter-bofip` récupère d'abord le permalien courant dans `bofip-vigueur`, lit le sélecteur de versions sur `https://bofip.impots.gouv.fr/bofip/…` (qui donne chaque période `[date_debut, date_fin)` et son URL datée), sélectionne la version applicable à `version_date`, puis lit son `<article class="bofip-content …">` par `LongText::from_html` (aucune crate HTML ajoutée).
   - **Sortie enrichie** : champs optionnels `valid_to?` (date de fin de la version historique, omis pour la version courante) et `versions?` (liste des versions connues `{version_date, valid_from, valid_to?, source_url}` quand l'historique est interrogé). `authority` reste `tax_doctrine` (omise sur `kind == news`, ADR-0039). Si `version_date` est antérieure à la première publication (2012) ou si la page n'existe plus dans `bofip-vigueur`, `[not_found]` explicite sans deviner.
   - **Sécurité et débit sur `bofip.impots.gouv.fr`** : hôte fixé dans le code (déjà en liste blanche), `https` seul, **aucune redirection suivie**, plafond 4 Mio après décompression, limiteur conservateur dédié (≤ 1 req/s, 1 en vol, quota journalier partagé, repos sur 429, 0 réessai), soumis à `LF_BOFIP=on|off` (coupé en mode hors ligne). Aucun cache disque.
2. **Reconnaissance et vérification des citations `BOI-…` (Q31, Q69).**
   - Ajouter `CitationRef::Bofip` (`BOI-<SERIE>-…`, date optionnelle `-YYYYMMDD`, paragraphe `§ N` optionnel) dans `lf-domain/src/citation/`.
   - Dans `fr_resolve` et `fr_verify_citations`, résoudre une citation `BOI-…` via le port `TaxDoctrine` (**0 appel PISTE** ; si une date figure dans la citation ou `as_of`, consulter la version correspondante). Quand `LF_BOFIP=off`, la citation rend `unresolvable` avec une note fixe sans dégrader les citations Légifrance du même lot.
3. **Extensions ciblées du parseur de citations (zéro faux positif, V-288).**
   - Reconnaître la forme longue des annexes du CGI (« article X de l'annexe I/II/III/IV au code général des impôts »), `N° de pourvoi :` avec deux-points, les dates à tirets `jj-mm-aaaa` dans `jorf.rs` et `codes.rs`, et la lettre minuscule isolée après un numéro d'article (`art. 757 b` → `757 B`) uniquement lorsqu'un code reconnu est présent et hors exceptions d'AM-85 (`a`, `y`, abréviations devant point, début de code).
4. **Couverture, documentation, skill et SemVer.**
   - `FR-106` dans `fr_coverage` est reformulée pour préciser que les versions passées des publications présentes dans `bofip-vigueur` sont accessibles via `version_date`, tandis que les publications totalement retirées sans page courante ne le sont pas (V-287).
   - `PRIVACY.md`, `SECURITY.md`, `README.md`, `08-distribution.md` et `plugin/skills/doctrine-fiscale/SKILL.md` documentent l'accès conditionnel à `bofip.impots.gouv.fr` (uniquement sur `version_date` ou citation `BOI-…` datée).
   - **0 nouvelle crate externe**, **0 nouvel outil**, `INSTRUCTIONS_V03` ≤ 4 000 caractères (cible : +0 car.) ; version mineure visée **1.11.0** (V-289).
5. **Hors du jalon.** Recherche plein texte dans les archives historiques, téléchargement/indexation locale des `.tgz` de `bofip-impots`, export PDF BOFiP, suivi des publications supprimées hors `bofip-vigueur`.

## Questions tranchées

| Question | Décision (2026-12-07) | Options écartées |
|---|---|---|
| **Q69** BOFiP historique et citations `BOI-…` | Lire les versions passées sur `bofip.impots.gouv.fr` via `version_date?` sur `fr_get_bofip` (après contrôle V-285/V-286) + citations `BOI-…` et annexes CGI | Rester sur `data.economie.gouv.fr` seul (aucun historique multi-années disponible en open data) ; ou télécharger des gigaoctets d'archives locales |

## Conséquences

### Positives
- Lève la principale limite fiscale du serveur (`FR-106`) pour l'opposabilité `L. 80 A LPF` sur opérations passées, sans compte, sans stockage local et sans nouvel outil.
- Permet à `fr_verify_citations` et `fr_resolve` de vérifier directement les références `BOI-…` et les annexes du CGI citées par un courrier des impôts, un notaire ou un CGP.

### Négatives
- Introduit une lecture HTML du site `bofip.impots.gouv.fr` (uniquement lors d'un appel daté) : sensible à une refonte Drupal future (gardée par un test en direct non bloquant dans `live.yml` et repli explicite en `[upstream_error]`).
- Un appel `fr_get_bofip` daté envoie jusqu'à 3 requêtes (1 portail open data + 1 à 2 pages `bofip.impots.gouv.fr`).

### À surveiller
- [V-285 · bofip-site-robots-mentions-legales] *(levée le 2026-12-08 avec réserve rétention journaux HTTP)* : mentions légales / CGU complètes de `bofip.impots.gouv.fr` (DGFiP, Licence Ouverte 2.0, CPI L. 341-1, réserve rétention consignée dans `PRIVACY.md`).
- [V-286 · bofip-html-versions-et-contenu] *(levée le 2026-12-08)* : structure HTML de `block-affichageversionsboiblock` et `<article class="bofip-content …">` → `<div class="field--name-body">` vérifiée sur 14 pages 2012–2026 (1 à 15 versions), 5 fixtures `site-*.html` installées.
- [V-287 · bofip-identifiant-abroge-hors-vigueur] *(consignée le 2026-12-08)* : HTTP 404 sur les identifiants retirés hors `bofip-vigueur`, périmètre consigné dans `FR-106`.
- [V-288 · citations-boi-et-annexes-cgi-non-regression] *(levée le 2026-12-08)* : 0 régression et 0 faux positif nouveau sur les corpus positif/négatif synchronisés.
- [V-289 · bofip-historique-semver-budgets] *(levée le 2026-12-08)* : `--compare v1.9.0` = 3 ajouts / 6 fixes / 0 rupture, `INSTRUCTIONS_V03` = `3 977 / 4 000` car., `tools/list` = `63 445 / 64 800` o.

### Tests qui la gardent
- `lf-domain` : parseur des versions BOFiP (dates, périodes `[debut, fin)`, sélection à `version_date`), extraction HTML bornée, corpus positif/négatif étendu (`BOI-…`, annexes CGI, `757 b`, pourvoi, dates à tirets), 100 % régions et 0 mutant survivant.
- `lf-adapter-bofip` : 0 requête vers `bofip.impots.gouv.fr` sans `version_date` (prouvé par faux serveur), lecture historique bornée, refus redirection/HTTP, débit et repos 429, test `live_bofip_historical` dans `live.yml`.
- `lf-application` & `lf-adapter-mcp` : résolution/vérification `BOI-…` avec `LF_BOFIP=on` et `LF_BOFIP=off`, `make lock`, `make instructions`, `make ci`.

## Alternatives envisagées

| Option | Raison du rejet |
|---|---|
| Indexer les `.tgz` de `bofip-impots` | Le jeu ne contient que le stock `2025-12-24` et 6 flux récents, pas l'historique 2012–2024. |
| Créer un outil dédié `fr_get_bofip_history` | Redondant avec `fr_get_bofip` (`version_date?` suit exactement le modèle de `fr_get_act` et `fr_get_text`) et alourdirait `tools/list` et `INSTRUCTIONS_V03`. |
| Résoudre `BOI-…` via PISTE | PISTE ne sert pas le BOFiP ; le port `TaxDoctrine` est déjà dédié à cette source. |

## Références et sources

- Sondes publiques du 2026-12-07 (`data.economie.gouv.fr` `bofip-impots` / `bofip-vigueur`, `https://bofip.impots.gouv.fr/robots.txt`, `https://bofip.impots.gouv.fr/bofip/627-PGP.html/identifiant=BOI-SJ-RES-10-10-10-20200304` et `-20130718`).
- Plan et ADR : [ADR-0028](0028-bofip-doctrine-fiscale.md), [ADR-0029](0029-bofip-precisions-apres-mesure.md), [ADR-0030](0030-bofip-texte-lu-dans-le-html.md), [ADR-0032](0032-bofip-articles-cites.md), [ADR-0039](0039-force-des-sources.md) ; [00-decisions.md](../plan/00-decisions.md) §1–§4, §7, §11, §14 (AM-85, AM-92, AM-97, AM-110) ; [07-feuille-de-route.md](../plan/07-feuille-de-route.md) §2.22 ; [09-risques-et-questions.md](../plan/09-risques-et-questions.md) §2.31 (V-285 à V-289).
