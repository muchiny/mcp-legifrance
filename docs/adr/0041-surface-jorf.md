# ADR-0041 — Surface Journal officiel (`JORF`) : recherche, lecture et résolution des `JORFTEXT`

- **Statut** : **Accepté et implémenté** (PR de documents #149 fusionnée le 2026-12-08 ; code livré sur `feat/mjo-surface-jorf` le 2026-12-13 ; révise `AM-65` sur la surface JORF). Décisions du propriétaire du 2026-12-07 : Q67 (cadencement en 3 jalons `MJO` → `MBH` → `MEU`, exécuté dans l'ordre `MBH` + `MEU` en `1.10.0`, puis `MJO` en `1.11.0`) et Q68 (script hors dépôt de sondes PISTE à ≤ 1 req/s lancé par le propriétaire avant le code).
- **Date** : 2026-12-07 (implémenté le 2026-12-13)
- **Jalons concernés** : MJO (Surface Journal officiel `JORF`, 07 §2.21), après la levée de **V-280** à **V-284** le 2026-12-13. Ajouts sur la surface MCP (05 §9.5) : version mineure visée **1.11.0** (`1.10.0` ayant livré `MBH` + `MEU`).
- **Questions liées** : Q67 (plan en 3 jalons séquentiels), Q68 (script de sondes PISTE exécuté par le propriétaire dans son terminal), décidées le 2026-12-07.
- **Vérifications** : **V-280**, **V-281**, **V-282**, **V-283** et **V-284** (09 §2.30), toutes **levées le 2026-12-13**. Relié à V-180 (`dereferenced` / `inap`).
- **Amendements** : AM-109 (00 §14). Révise [AM-65](../plan/00-decisions.md#14-journal-des-amendements) sur la seule surface JORF et complète [00-decisions.md](../plan/00-decisions.md) §0, §4, §7, §8 et §11.

## Contexte

- **Lacune actuelle (`FR-007`).** En M7 (`AM-65`, PR #27), la surface JORF n'a pas été retenue : `Fond` reste fermé à 8 valeurs (`crates/lf-domain/src/coverage.rs:324-328` déclare `FR-007`), `fr_get_act` n'accepte que `LEGITEXT`, et `jorf_hits` (`crates/lf-adapter-piste/src/map/m6.rs:17-19,241`) écarte tout texte du Journal officiel sans version consolidée `LEGITEXT`.
- **Besoin juridique avéré.** Les lois de finances récemment promulguées, décrets d'application et arrêtés annuels (taux d'intérêt légal, plafonds, émoluments, textes en `VIGUEUR_DIFF`) paraissent d'abord au Journal officiel ; tant qu'ils ne sont pas consolidés dans `LODA`, ils restent introuvables par le serveur.
- **Socle déjà présent.** Le domaine porte déjà `IdKind::JorfText`, `IdKind::JorfArti` (`crates/lf-domain/src/id.rs`) et `JorfCite` (`crates/lf-domain/src/citation/types.rs:1641`) ; les fixtures de référence attestent `JORF` dans les facettes (`"JORF": 1125515`), `ConsultJorfDto` existe dans `lf-adapter-piste`, et [C-api-legifrance.md](../plan/annexes/C-api-legifrance.md) documente `POST /search` (`fond: "JORF"`) et `POST /consult/jorf` (`{ textCid }`, avec `hasLoda`, `dereferenced`, `inap`).
- **Contraintes.** Aucune requête PISTE n'est envoyée sans accord du propriétaire (Q3, AM-88) ; les textes JO nominatifs protégés (`inap = true`, `dereferenced = true`, art. R. 221-15 et R. 221-16 CRPA, V-180) ne doivent jamais être indexés publiquement ni copiés en fixture avec des noms de personnes physiques (V-178, R-15) ; `INSTRUCTIONS_V03` pèse `3 977 / 4 000` caractères (23 car. de marge).

## Décision

1. **Étendre `Fond` avec `Fond::Jorf` (9ᵉ valeur, 0 nouvel outil).**
   - `fr_search` accepte `fond = "JORF"` (`POST /search` avec `fond: "JORF"` et ses facettes de date vérifiées en V-280).
   - `fr_search_all` accepte `"JORF"` dans `fonds` ; les fonds par défaut de `fr_search_all` ne changent pas (aucune rupture ni surcoût sur les appels existants).
2. **Lire un texte du Journal officiel via `fr_get_act` (`POST /consult/jorf`).**
   - `fr_get_act` accepte un `LegiTextId` (`LEGITEXT…`, inchangé) **ou** un `JorfTextId` (`JORFTEXT…`, routé vers `POST /consult/jorf`, nouvelle méthode `get_jorf` ou extension typée sur `LegalCorpus`).
   - La réponse signale explicitement qu'il s'agit du **texte tel que publié au Journal officiel** (non consolidé), expose `has_consolidated_version` si `hasLoda` est renvoyé par l'API (V-281), renvoie vers `LODA` pour la version consolidée à jour, et attribue `authority` de façon conservatrice selon [ADR-0039](0039-force-des-sources.md) (omission en cas d'ambiguïté, `ordinance` distincte).
3. **Résoudre les `JORFTEXT` sans version consolidée (`fr_resolve` et `fr_verify_citations`).**
   - Quand `/consult/getJoWithNor` ou une recherche JORF renvoie un `JORFTEXT` sans `LEGITEXT` (V-282), `jorf_hits` ne l'écarte plus : il le résout avec `source_url = https://www.legifrance.gouv.fr/jorf/id/JORFTEXT…` (V-283) et une note rappelant son caractère initial (non consolidé).
4. **Garde `inap` / `dereferenced` (V-180, V-283).**
   - `DilaCorpus` (index hors ligne M9, LEGI seul) n'indexe pas `JORF` et signale son indisponibilité en mode hors ligne.
   - En lecture PISTE, `inap = true` ou `dereferenced = true` sont lus dans le DTO : la réponse porte un avertissement explicite de protection nominative (ou refuse selon V-283), et aucune fixture enregistrée ne conserve de donnée nominative non pseudonymisée.
5. **Couverture, budgets et SemVer (`05 §9.5`).**
   - `fr_coverage` ajoute la famille `JORF` en surface v0.3 et **lève `FR-007`** quand PISTE est actif (`FR-007` reste émise en mode hors ligne `LF_DILA_DIR`, ou remplacée par la mention locale).
   - **Aucune nouvelle crate externe** (`Cargo.lock` inchangé), **aucun nouvel hôte** (PISTE seul, même jeton et même débit), **0 nouvel outil**.
   - `INSTRUCTIONS_V03` reste ≤ 4 000 caractères (marge 23 car.) ; `TOOLS_LIST_BUDGETS` est relevé par AM-63 si nécessaire ; `cargo xtask lock-descriptors --compare v1.9.0` doit rendre **Ajout** (version mineure **1.10.0**, V-284).
6. **Hors du jalon.** `POST /consult/jorfCont` (sommaire complet d'un numéro du JO), téléchargement de PDF/fac-similé JO, ingestion de dumps DILA JORF dans `lf-adapter-dila`.

## Questions tranchées

| Question | Décision (2026-12-07) | Options écartées |
|---|---|---|
| **Q67** Cadencement des 3 sources | Plan complet en 3 jalons (`MJO` → `MBH` → `MEU`) après 1 PR de documents | Tout coder dans une seule PR monolithique (relecture et mutation CI intenables) |
| **Q68** Sondes PISTE pour `MJO` | Script hors dépôt (`/var/tmp/lf-jorf/sondes.sh`, ~6 requêtes à ≤ 1 req/s) lancé par le propriétaire dans son terminal | Appels PISTE lancés par un agent sans contrôle ; ou sandbox seul (données incomplètes) |

## Conséquences

### Positives
- Comble `FR-007` : les lois de finances, décrets récents et arrêtés non consolidés deviennent cherchables, lisibles et résolubles.
- Réutilise la chaîne PISTE existante (jeton, limiteur, audit, cache, contrat de citation) sans nouvel outil ni nouvel hôte.

### Négatives
- Un texte JORF n'est pas consolidé : une mauvaise lecture par le modèle pourrait confondre texte d'origine et rédaction en vigueur si la note n'est pas explicite.
- Ajoute une 9ᵉ valeur à `Fond` : `fr_search`, `fr_search_all` et `fr_get_act` changent de descripteur (demande de réapprobation sur les clients qui épinglent).

### À surveiller
- **Levée le 2026-12-13** [V-280 · jorf-search-et-facettes] : `POST /search` `fond="JORF"` vérifié sur 3 sondes PISTE production (`DATE_PUBLICATION`, `typePagination: "DEFAUT"`, `titles[0].id = "JORFTEXT…_01-01-2999"`, `etat: null`).
- **Levée le 2026-12-13** [V-281 · jorf-consult-jorf-schema] : `POST /consult/jorf` (`{ textCid }`) vérifié sur 3 sondes PISTE production (`hasLoda`, `articles[].content`, `sections`, `inap`, `dereferenced`, `eli`, `jorfText`).
- **Levée le 2026-12-13** [V-282 · jorf-get-jo-with-nor-et-resolve] : `POST /consult/getJoWithNor` vérifié sur `ECOT2628305V` (`hasLoda: null`, `cid: "JORFTEXT000055064545"`), `jorf_hits` résout désormais en `Fond::Jorf`.
- **Levée le 2026-12-13** [V-283 · jorf-inap-dereferenced-url] : garde stricte `inap || dereferenced` → `restricted_access: true`, corps omis, note CRPA ; URL canonique `/jorf/id/JORFTEXT…` ; 0 donnée nominative dans les 7 fixtures (`integrity.rs` vert).
- **Levée le 2026-12-13** [V-284 · jorf-semver-budgets-instructions] : `lock-descriptors --compare v1.10.0` = 6 `[addition]`, 6 `[fix]`, 0 `[breaking]` ; `INSTRUCTIONS_V03` = `3 896 / 4 000` car. (marge 104 car.) ; `tools/list` = `70 304 / 72 300` o (marge 1 996 o).

### Tests qui la gardent
- `lf-domain` : `Fond::Jorf`, URL `/jorf/id/JORFTEXT…`, `SourceAuthority` conservatrice, levée de `FR-007` en mode PISTE et maintien hors ligne.
- `lf-adapter-piste` : fixtures enregistrées `search_jorf.json` et `consult_jorf.json` (sans donnée nominative, contrôlées par `integrity.rs`), `get_jorf`, `jorf_hits` résolu, drapeaux `inap`/`dereferenced`.
- `lf-adapter-mcp` et `xtask` : `lock-descriptors --compare v1.9.0` (Ajout seul), `make instructions` ≤ 4 000 car., `make ci` (100 % régions) et `make mutants FILE=…` (0 survivant).

## Alternatives envisagées

| Option | Raison du rejet |
|---|---|
| Créer un 21ᵉ outil dédié `fr_get_jorf` | Consommerait ~2,5 Ko de `tools/list` et imposerait une nouvelle compression d'`INSTRUCTIONS_V03` alors que `fr_get_act` gère déjà les actes consolidés (`LEGITEXT`) avec le même retour progressif. |
| Exposer `JORF` en recherche seule sans `/consult/jorf` | Laisserait le modèle avec des titres sans pouvoir lire le texte d'un arrêté ou d'une loi fraîchement publiée. |
| Ajouter `JORF` aux fonds par défaut de `fr_search_all` | Augmenterait le coût PISTE et le bruit (textes non consolidés) sur toutes les recherches transverses existantes. |

## Références et sources

- Code vérifié à `91fec3b` (v1.9.0) : `crates/lf-domain/src/coverage.rs:324-328`, `crates/lf-domain/src/id.rs`, `crates/lf-domain/src/citation/types.rs:1641-1697`, `crates/lf-adapter-piste/src/map/m6.rs:17-19,241`.
- Plan et ADR : [00-decisions.md](../plan/00-decisions.md) §4, §7, §8, §11, §14 (AM-29, AM-65, AM-109) ; [C-api-legifrance.md](../plan/annexes/C-api-legifrance.md) §1.7.5, §2 ; [07-feuille-de-route.md](../plan/07-feuille-de-route.md) §2.21 ; [09-risques-et-questions.md](../plan/09-risques-et-questions.md) §2.30 (V-280 à V-284) ; [ADR-0039](0039-force-des-sources.md).
