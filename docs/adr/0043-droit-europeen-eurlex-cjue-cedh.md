# ADR-0043 — Droit européen (`EUR-Lex`, `CJUE`, `CEDH`) : port `EuropeanLaw`, crate `lf-adapter-eu` et deux outils unifiés

- **Statut** : **Accepté** (accepté à la fusion de la PR de documents #149 ; applique la décision 7 d'[ADR-0004](0004-piste-puis-dila.md) ; vérifications bloquantes **V-290** à **V-293** levées le 2026-12-08 ; choix V-294 arrêté sur l'enrichissement de 3 skills existantes sans 8ᵉ skill). Décisions du propriétaire du 2026-12-07 : Q67 (cadencement en 3 jalons `MJO` → `MBH` → `MEU`) et Q70 (deux outils unifiés `fr_search_eu` et `fr_get_eu` couvrant `eurlex`, `cjue` et `cedh`).
- **Date** : 2026-12-07
- **Jalons concernés** : MEU (Droit européen EUR-Lex, CJUE et CEDH, 07 §2.23), après `MBH` et après la levée de **V-290**, **V-291**, **V-292** et **V-293**. Deux nouveaux outils MCP (05 §9.5) : version mineure visée **1.12.0**.
- **Questions liées** : Q67 (plan en 3 jalons), Q70 (2 outils unifiés `fr_search_eu` + `fr_get_eu` avec `source`), décidées le 2026-12-07.
- **Vérifications** : **V-290**, **V-291**, **V-292**, **V-293** (bloquantes) et V-294 (recette avant release) (09 §2.32).
- **Amendements** : AM-111 (00 §14). Amende [00-decisions.md](../plan/00-decisions.md) §0, §1, §2, §3, §4, §6, §7 et §11, et [08-distribution.md](../plan/08-distribution.md) §1.4 et §4.3.

## Contexte

- **Angle mort juridique (`FR-009`).** En fiscalité (TVA, prélèvements sociaux, libertés de circulation), consommation, banque, protection des données (RGPD) et droit de propriété (art. 1 du Protocole n° 1 CEDH), le droit de l'Union européenne et la Convention EDH priment sur la loi interne (art. 55 Constit.). Aujourd'hui `fr_coverage` (`crates/lf-domain/src/coverage.rs:336-340`) exclut intégralement l'UE, la CJUE et la CEDH.
- **Sondes publiques du 2026-12-07 (0 appel PISTE, 0 compte, 0 clé).**
  - **`publications.europa.eu` (CELLAR — Office des publications de l'UE)** : l'endpoint SPARQL `https://publications.europa.eu/webapi/rdf/sparql` répond directement en JSON pour la législation UE (**EUR-Lex**, ex. `32016R0679` RGPD) **et** pour la jurisprudence **CJUE** (ex. `62018CJ0311` → `ECLI:EU:C:2020:559` + titre français). La lecture directe de l'URI CELLAR en HTTPS (`https://publications.europa.eu/resource/cellar/<uuid>…`, `Accept: application/xhtml+xml`, `Accept-Language: fra`) rend `HTTP 200` (`876 858` octets pour le RGPD, XHTML officiel français) **sans redirection**. En revanche `/resource/celex/…` répond `303` vers `http://…` : il ne doit jamais être suivi en HTTP.
  - **`hudoc.echr.coe.int` (CEDH — Conseil de l'Europe)** : l'API JSON `/app/query/results` répond librement (`233 325` décisions, `itemid`, `docname`, `kpdate`, `ecli`, `languageisocode`) et `GET /app/conversion/docx/html/body?library=ECHR&id=<itemid>` sert le corps HTML complet (méthode `GET` seule, `HEAD` rend `405`).
- **Contraintes de surface MCP.** `INSTRUCTIONS_V03` est à `3 977 / 4 000` caractères (23 car. de marge ; coupure Claude Code à 4 096) et `tools_list_bytes` à `62 843 / 64 800` octets. Ajouter 4 ou 6 outils saturerait les budgets : deux outils unifiés (`fr_search_eu` + `fr_get_eu`, Q70) limitent l'empreinte.

## Décision

1. **Port distinct `EuropeanLaw` et nouveau crate `crates/lf-adapter-eu`.**
   - Port `EuropeanLaw` dans `lf-application` (RPITIT, 2 opérations : `search(&EuSearchQuery) -> EuSearchPage`, `get(&EuDocId) -> EuDoc`), injecté dans `LegalService` avec défaut `NoEuropeanLaw` et `AnyEuropeanLaw { Live, Off }` dans `lf-app`.
   - Nouveau crate `lf-adapter-eu` (déclaré dans `RULES` de `xtask/src/arch.rs`, porte `reqwest` ouverte dans `CONFINED` et dans `wrappers` de `deny.toml` ; **0 nouvelle crate externe** dans `Cargo.lock` : `reqwest`, `serde_json` et `LongText::from_html` suffisent).
   - Deux clients internes à hôtes fixés dans le code (`https://publications.europa.eu` et `https://hudoc.echr.coe.int`), `https` seul, **aucune redirection suivie**, requêtes SPARQL et HUDOC bâties par constructeurs typés à échappement strict (anti-injection), plafonds après décompression (1 Mio recherche, 8 Mio lecture XHTML/HTML), limiteur de débit (≤ 2 req/s, 2 en vol, 5 000 req/jour/processus, repos après 429, 0 réessai), respect de `Deadline`, aucun cache disque, aucun compte.
2. **Deux outils unifiés `fr_search_eu` et `fr_get_eu` (Q70, préfixe `fr_*` conservé).**
   - `fr_search_eu` : `query`, `source` (`eurlex`, `cjue`, `cedh`, `all` — défaut `all` ou explicite selon V-290/V-292), `date_from?`/`date_to?`, `language?` (`fr` par défaut, `en`), `page?`, `page_size?` (1..=50). Rend identifiant (`CELEX:…`, `ECLI:…` ou `HUDOC:…`), `source`, `title`, `date?`, `ecli?`, `language`, `citation`, `source_url`, jamais le texte.
   - `fr_get_eu` : `id` (CELEX, ECLI `ECLI:EU:C:…` / `ECLI:CE:ECHR:…` ou `HUDOC:<itemid>`), `language?` (`fr` par défaut, repli explicite sur `en` si seule la version anglaise existe en HUDOC), lecture progressive (`detail`, `offset`, `max_chars`, `focus`).
   - Sortie enrichie : `authority` conservatrice (extension de `SourceAuthority`, ADR-0039 : `eu_primary_law`, `eu_legislation`, `eu_case_law`, `echr_case_law`, omission si ambigu), `attribution` (UE décision 2011/833/UE ou CEDH/HUDOC) et note fixe (primauté/effet direct non évalué au cas particulier, `FR-002` ; langue servie signalée).
3. **Configuration `LF_EU_LAW`, mode hors ligne et couverture.**
   - Variable `LF_EU_LAW=on|off` (défaut `on`, échec fermé si valeur invalide `InvalidEuLaw`, coupée d'office sous `LF_DILA_DIR` sauf `LF_EU_LAW=on` explicite ; réglage `eu_law` dans `packaging/mcpb/manifest.json` ; absente de `server.json`, AM-94). Fonctionne sans compte PISTE.
   - `fr_coverage` (v0.3) ajoute la famille `EU_LAW`, met à jour `FR-009` (ne liste plus UE/CJUE/CEDH comme exclus) et ajoute les lacunes calculées `FR-112` (source active : recherche sur titres/métadonnées, certaines décisions CEDH en anglais seul) et `FR-113` (source coupée).
4. **Budgets MCP, skills, confidentialité et SemVer (V-293, V-294).**
   - `INSTRUCTIONS_V03` compressé de façon ciblée pour citer les 22 outils en restant **≤ 4 000 caractères** (sans retirer aucune règle de sécurité) ; `TOOLS_LIST_BUDGETS` relevé par la règle AM-63.
   - `PRIVACY.md`, `SECURITY.md`, `README.md` et `08-distribution.md` nomment `publications.europa.eu` et `hudoc.echr.coe.int` ; les skills (`verifier-une-regle-de-droit`, `doctrine-fiscale`, `lire-la-jurisprudence`, ou 8ᵉ skill `droit-europeen` tranchée en V-294) intègrent le contrôle du droit européen. Version mineure visée **1.12.0**.
5. **Hors du jalon.** WebService SOAP EUR-Lex (exige un compte EU Login), droit national d'autres États membres, résolution automatique des citations UE/CEDH dans `fr_verify_citations` (sujet ultérieur, V-294), cache disque des actes UE.

## Questions tranchées

| Question | Décision (2026-12-07) | Options écartées |
|---|---|---|
| **Q70** Exposition MCP du droit européen | **2 outils unifiés** `fr_search_eu` + `fr_get_eu` (`source: eurlex \| cjue \| cedh`) | 4 outils séparés (+12 Ko dans `tools/list`, compression trop agressive d'`INSTRUCTIONS_V03`) ; EUR-Lex seul sans CEDH |

## Conséquences

### Positives
- Comble l'angle mort majeur UE / CJUE / CEDH (`FR-009`) sans aucun compte ni clé, avec texte officiel en français et citations CELEX/ECLI/HUDOC exactes.
- Préserve l'isolation hexagonale (crate et port dédiés, coupables par `LF_EU_LAW=off`, coupés hors ligne) et reste à 0 nouvelle dépendance Cargo.

### Négatives
- Ajoute 2 hôtes externes (`publications.europa.eu`, `hudoc.echr.coe.int`) vers lesquels partent les mots de recherche de `fr_search_eu` (documenté dans `PRIVACY.md` et coupable via `LF_EU_LAW=off`).
- Ajoute 2 outils (20 → 22) : impose une compression soignée d'`INSTRUCTIONS_V03` sous 4 000 caractères et un relèvement AM-63 de `TOOLS_LIST_BUDGETS`.
- La recherche SPARQL CELLAR porte sur les titres/métadonnées (pas de plein texte intégral sur tout EUR-Lex), ce que la note et `FR-112` annoncent honnêtement.

### À surveiller
- **VÉRIFIÉ (2026-12-08)** [V-290 · eurlex-cellar-sparql-recherche-quotas] : requêtes SPARQL Virtuoso `bif:contains` (accents conservés en NFC, `^^xsd:string` et filtre `work_date_document` / `work_has_resource-type`), pagination `LIMIT`/`OFFSET`, Décision 2011/833/UE lue verbatim dans `cellar-2011-833.xhtml` (`© European Union, https://eur-lex.europa.eu/`).
- **VÉRIFIÉ (2026-12-08)** [V-291 · eurlex-cellar-xhtml-https-taille] : lecture HTTPS directe `HTTP 200` (0 redirection) sur `/resource/cellar/<uuid>…` (`cellar-tfue63.xhtml` 2,4 Kio, `cellar-2011-833.xhtml` 51 Kio, `cellar-deruyter.xhtml` 58 Kio, RGPD `32016R0679` 877 Kio, directive TVA consolidée `02006L0112-20250414`), extraction propre par `LongText::from_html` sans nouvelle crate sous le plafond 8 Mio.
- **VÉRIFIÉ (2026-12-08)** [V-292 · hudoc-api-et-corps-html-cgu] : contrat JSON HUDOC (`/app/query/results`, `sort=kpdate Descending`, filtres `FRE`/`ENG`, plage `kpdate`), corps HTML `GET /app/conversion/docx/html/body?library=ECHR&id=<itemid>` (repli explicite `fallback_from` si la langue demandée manque), conditions HUDOC vérifiées verbatim (`© ECHR-CEDH`, reproduction gratuite privée/information/éducation uniquement ; usage commercial soumis à autorisation écrite).
- **VÉRIFIÉ (2026-12-08)** [V-293 · eu-instructions-budget-et-tools-list] : `INSTRUCTIONS_V03` = **3 865 / 4 000 caractères** (`3 873` o, marge 135 car., 22 outils, `v0.1`/`v0.2` intacts à l'octet, 0 règle de sécurité retirée), `tools/list` = **70 159 octets**, plafond AM-63 relevé à **72 300 octets**, `lock-descriptors --compare v1.9.0` = 5 `[addition]`, 11 `[fix]`, 0 `[breaking]`.
- **En cours (recette non bloquante)** [V-294 · eu-citations-ecli-etranger-et-skill] : choix arrêté sur l'enrichissement de 3 skills existantes (`verifier-une-regle-de-droit`, `doctrine-fiscale`, `lire-la-jurisprudence`) + `## Règles communes` harmonisé sur les 7 skills (frontmatter `description` inchangé, pas de 8ᵉ skill) ; essai de déclenchement sur le poste du propriétaire en T-MEU-21 ; articulation `ForeignEcli` reportée hors MEU.

### Tests qui la gardent
- `lf-domain` : types `EuDocId` (CELEX, ECLI UE/CEDH, HUDOC), constructeurs de requêtes sûrs, `SourceAuthority` UE/CEDH, `FR-009`/`FR-112`/`FR-113`, 100 % régions et 0 mutant survivant.
- `lf-adapter-eu` : fixtures enregistrées CELLAR + HUDOC, anti-injection SPARQL/HUDOC, refus redirection/`http://`, plafonds 1 Mio/8 Mio, débit et repos 429, tests `live_eu_*` dans `live.yml` (sans secret).
- `lf-adapter-mcp`, `lf-app` & `xtask` : `LF_EU_LAW=on|off|invalide` + coupure sous `LF_DILA_DIR`, `check-arch` (`lf-adapter-eu`), `make instructions` (≤ 4 000 car., 22 outils), `make lock`, `make ci`.

## Alternatives envisagées

| Option | Raison du rejet |
|---|---|
| WebService SOAP EUR-Lex | Impose un compte EU Login et une authentification par utilisateur, contraire à l'accès ouvert sans compte. |
| Quatre outils séparés (`eu_search_eurlex`/`eu_get_eurlex` + `eu_search_echr`/`eu_get_echr`) | Ajoute ~12 Ko dans `tools/list` et rend la compression d'`INSTRUCTIONS_V03` sous 4 000 caractères très fragile. |
| Serveur MCP séparé (`mcp-eurlex`) | Oblige l'utilisateur à installer et maintenir deux serveurs ; perd la couverture unifiée (`fr_coverage`) et les skills intégrées. |

## Références et sources

- Sondes publiques du 2026-12-07 : `https://publications.europa.eu/webapi/rdf/sparql`, `https://publications.europa.eu/resource/cellar/3e485e15-11bd-11e6-ba9a-01aa75ed71a1.0009.03/DOC_1` (RGPD `32016R0679`), CJUE `62018CJ0311` (`ECLI:EU:C:2020:559`), `https://hudoc.echr.coe.int/app/query/results` et `/app/conversion/docx/html/body`.
- Plan et ADR : [ADR-0004](0004-piste-puis-dila.md) décision 7, [ADR-0028](0028-bofip-doctrine-fiscale.md), [ADR-0033](0033-service-public-fiches-pratiques.md), [ADR-0037](0037-skills-de-base.md), [ADR-0039](0039-force-des-sources.md) ; [00-decisions.md](../plan/00-decisions.md) §0–§4, §6, §7, §11, §14 (AM-63, AM-94, AM-111) ; [07-feuille-de-route.md](../plan/07-feuille-de-route.md) §2.23 ; [08-distribution.md](../plan/08-distribution.md) §1.4, §4.3 ; [09-risques-et-questions.md](../plan/09-risques-et-questions.md) §2.32 (V-290 à V-294).
