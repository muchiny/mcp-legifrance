# ADR-0038 — Service-Public : relier les fiches aux articles de loi dans les deux sens, sans appel à PISTE

- **Statut** : **Proposé** (2026-12-01) ; accepté par la fusion de sa PR de documents. Choix du propriétaire du 2026-12-01 : « fais tout ce que tu me recommande », soit Q54 = B, Q55 = B1 sous réserve de V-263 (repli B2), Q56 = Oui et Q57 = bornes et plage simple.
- **Date** : 2026-12-01
- **Jalons concernés** : ML (Liens Service-Public et articles de loi, 07 §2.18), en deux PR après cette PR de documents (PR 1 : mesures locales DILA et contrôle SemVer B1/B2 ; PR 2 : code, verrou et skill). Ajouts sur la surface MCP (05 §9.5) : version mineure visée **1.8.0** (regroupable avec MA en 1.8.0 au choix du propriétaire).
- **Questions liées** : Q54 (B : fiche → loi enrichi et sens inverse 100 % local), Q55 (B1 : filtres optionnels sur `fr_search_service_public` sous réserve du contrôle SemVer V-263, repli B2 : outil dédié `fr_find_service_public_for_text`), Q56 (Oui : discipline d'ADR-0032, aucun appel PISTE caché dans `fr_get_service_public`), Q57 (bornes exactes et correspondance de plage simple sur même préfixe numérique avec mention explicite), toutes décidées le 2026-12-01.
- **Vérifications** : V-259 à V-265 (09 §2.27), ouvertes par cette PR. V-259, V-260, V-261 et V-263 bloquent la PR 2 de code de ML ; V-262 et V-265 ne bloquent pas ; V-264 est sans objet sous Q54 = B (réservée à l'Option C écartée).
- **Amendements** : AM-106 (00 §14). Complète [ADR-0033](0033-service-public-fiches-pratiques.md) (décisions 3, 5, 7, 8 et 13 : lève le report du sens inverse côté local sans PISTE) et étend à Service-Public la méthode d'[ADR-0032](0032-bofip-articles-cites.md). Amende [00-decisions.md](../plan/00-decisions.md) §0, §6, §7 et §11.

## Contexte

- **Ce qui existe (v1.5.0, ADR-0033).** Les deux archives ZIP quotidiennes de la DILA (`Particuliers` : 24,3 Mo, 2 997 fiches ; `Entreprendre` : 11,1 Mo, 775 fiches ; 106 communes ; premier chargement mesuré T-MS-46 : 3,6 s + 1,2 s, 47 Mio RSS ; `crates/lf-adapter-service-public/tests/fixtures/README.md:11,26,35`, `docs/plan/07-feuille-de-route.md:1413`) sont servies en mémoire sans compte PISTE. Le relevé archivé du 2026-11-23 recense **45 269 liens vers Légifrance sous 118 formes** (médiane 4 liens distincts par fiche, p99 = 37, max = 56, 3 fiches au-delà de 50 ; `crates/lf-domain/src/guidance/references.rs:4-5,27-29`), et **2 694 fiches sur 2 997** chez Particuliers citent Légifrance (`docs/plan/00-decisions.md:476`, `docs/plan/09-risques-et-questions.md:1174`). *(Note : le chiffre « 16 509 références » et une étude du « 2026-10-27 » ou « 2026-10-28 » ne figurent pas dans le dépôt à `a843bbd` et restent **NON VÉRIFIÉ**.)*
- **Trois lacunes mesurées dans le code à `a843bbd`.**
  1. **58 % des liens des fixtures sortent sans `id` exploitable.** Sur les 6 fiches distinctes avec références des fixtures (`crates/lf-domain/src/guidance/references.rs:565-618`), 19 liens sur 33 n'ont pas d'`id` (`F468` : 0/3 ; `F1437` : 1/3 ; `F2408` : 1/4 ; `F1903` : 8/19), parce que la DILA lie souvent vers une section `LEGISCTA` ou un texte JO initial `JORFTEXT`, même quand `<Titre>` nomme un article précis (`crates/lf-adapter-service-public/tests/fixtures/xml/part/F468.xml:1` : `Code de la sécurité sociale : article L136-8`). La proportion sur les 45 269 liens reste **NON VÉRIFIÉ** [V-259 · sp-liens-sans-id-et-titres].
  2. **Deux pertes de lecture XML et de grammaire.** `collect_links` (`crates/lf-adapter-service-public/src/page.rs:436-457`) ignore `<Complement>`, qui précise pourtant le point exact fondé par le texte (`<Complement>Montant</Complement>`, `crates/lf-adapter-service-public/tests/fixtures/xml/part/F1437.xml:7`). Dans le parseur de citations, `code_first` (`crates/lf-domain/src/citation/grammar/codes.rs:1350-1356`) appelle `art_item` (un seul article) au lieu de `art_list` (`crates/lf-domain/src/citation/grammar/codes.rs:778-809`), ce qui perd la seconde borne des titres DILA de la forme `Code X : articles A à B` (`crates/lf-adapter-service-public/tests/fixtures/xml/part/F1437.xml:7` : `articles L162-1 à L162-2`).
  3. **Aucun sens inverse (article de loi → fiches).** Au chargement, `Store` ne lit que les 64 premiers Kio de chaque XML (`crates/lf-adapter-service-public/src/store.rs:138-157`) et n'indexe pas `<Reference>`. Piège des versions : un `LEGIARTI` dans un XML DILA peut désigner une ancienne version `MODIFIE` (`crates/lf-adapter-piste/src/map/m7.rs:378-404`), différente du `LEGIARTI` en vigueur aujourd'hui ; l'ampleur réelle reste **NON VÉRIFIÉ** [V-262 · sp-legiarti-obsoletes]. Côté PISTE, `comporteLiensSP` (`crates/lf-adapter-piste/tests/fixtures/reference/consult_article.json:110`) et `POST /consult/servicePublicLinksArticle` (`docs/plan/annexes/C-api-legifrance.md:248-249`) sont non câblés et **NON VÉRIFIÉ** [V-264 · sp-piste-service-public-links].
- **Statut juridique et budgets.** Une fiche Service-Public est indicative et non opposable (mentions légales `service-public.gouv.fr`, lues le 2026-12-01), contrairement à la doctrine fiscale BOFiP (art. L. 80 A LPF) et aux circulaires des sites ministériels désignés (art. L. 312-2, L. 312-3 et D. 312-11 CRPA, décret n° 2018-1047 du 28 novembre 2018, lus le 2026-12-01 ; liste annexe de D. 312-11 **NON VÉRIFIÉ** verbatim [V-265 · sp-crpa-d312-11-liste]). Les budgets MCP sont très serrés : `INSTRUCTIONS_V03` = 3 992 / 4 000 caractères (8 de marge), `tools_list_bytes` = 57 287 / 59 000 octets (1 713 de marge ; `tests/tools.lock.json:13,112-113`).

## Décision

1. **Étendre la grammaire `code_first` dans `lf-domain` (`crates/lf-domain/src/citation/grammar/codes.rs:1350-1356`).** Remplacer `art_item` par `art_list` pour lire les plages (`Code X : articles A à B`) et listes d'articles derrière un titre de code, et intégrer les variantes d'intitulés DILA avérées par V-259 (par exemple « Code des procédures civiles de l'exécution »), sans affaiblir le taux de faux positifs existant.
2. **Enrichir `fr_get_service_public` sans aucun appel PISTE (Q54 = B, Q56 = Oui).**
   - Ajouter le champ optionnel `complement` sur chaque entrée de `legal_references` (extrait de `<Complement>`, borné dans le budget métadonnées de 20 000 caractères, calibré par V-261).
   - Ajouter `cited_articles` (au plus 50 formes canoniques d'articles de codes du dictionnaire, plages écrites en leurs deux bornes, ordre de première apparition, sans doublon) et `cited_articles_truncated` (omis sauf `true`), calculés par une fonction pure de `lf-domain` depuis les `<Reference><Titre>` (y compris pour les liens `LEGISCTA` sans `id`), sur le modèle exact d'[ADR-0032](0032-bofip-articles-cites.md).
   - `fr_get_service_public` n'appelle jamais PISTE : la note fixe rappelle d'utiliser `fr_verify_citations` (puis `fr_diff_article` si l'article a changé après `updated`) avant de s'appuyer sur un montant, un délai ou une condition.
3. **Index inverse 100 % local et paresseux dans `lf-adapter-service-public` (Q54 = B, Q57).**
   - Construit **à la demande**, uniquement au premier appel inverse, à partir de l'archive ZIP déjà en mémoire (aucun téléchargement supplémentaire, aucune écriture disque, aucun compte ni quota PISTE), puis mis en cache pour la journée avec l'archive et jeté à son renouvellement. Les recherches textuelles ordinaires gardent exactement le coût actuel (lecture des 64 premiers Kio).
   - **Double clé d'indexation** : (a) identifiants Légifrance exacts présents dans les URLs (`LEGIARTI`, `LEGITEXT`, `LEGISCTA`, `KALITEXT`, `KALIARTI`, `JORFTEXT`, `JURITEXT`, `CETATEXT`, `CONSTEXT`, `CNILTEXT`), et (b) couples `(CodeKey, ArticleNum)` et plages simples extraits des `<Reference><Titre>`, afin de retrouver une fiche même derrière une section `LEGISCTA` ou un `LEGIARTI` `MODIFIE`.
   - **Plages d'articles (Q57)** : une plage `A à B` de même préfixe et structure numérique simple est indexée sur ses bornes **et** matchée pour un article intermédiaire simple de même préfixe, sans énumérer ni deviner les suffixes latins (`bis`/`ter`) ; la réponse indique explicitement le mode de correspondance (identifiant exact, article exact ou plage citée) et affiche toujours `updated` (ou son absence) ainsi que `guidance_note`.
   - Budgets mémoire et temps bornés (plafonds fixés après mesure V-260 avant écriture du code).
4. **Exposition MCP : variante B1 privilégiée, repli B2 si rupture SemVer (Q55 = B1).**
   - **B1 (cible)** : ajouter sur `fr_search_service_public` des filtres optionnels (par exemple `legifrance_id` et/ou `cited_article`) permettant la recherche inverse sans créer de 20ᵉ outil et en consommant **0 caractère** dans `INSTRUCTIONS_V03`.
   - **Condition bloquante (V-263)** : `cargo xtask lock-descriptors --compare v1.7.0` doit classer le diff en **Ajout** (jamais en Rupture ; notamment vérifier l'effet exact si `query` devient conditionnellement optionnel). Si B1 entraînait une rupture de schéma ou une ambiguïté de contrat, le jalon bascule automatiquement sur le **repli B2** (outil dédié `fr_find_service_public_for_text`, garanti Ajout, avec relèvement AM-63 de `TOOLS_LIST_BUDGETS` et compression contrôlée d'`INSTRUCTIONS_V03` ≤ 4 000 caractères).
   - Si le plafond `tools_list_bytes` (59 000 octets) est franchi, il est recalculé selon la règle d'AM-63 (mesure + 3 %, arrondie à la centaine supérieure).
5. **Architecture, dépendance et skill.** Port `PublicGuidance` étendu proprement ; logique d'extraction, de normalisation et de comparaison de plages pure dans `lf-domain` ; construction paresseuse dans `lf-adapter-service-public`. **Aucune nouvelle crate externe** (`Cargo.lock` inchangé). Mise à jour de `plugin/skills/droits-et-demarches/SKILL.md` (enchaînement `cited_articles` → `fr_verify_citations` et usage du sens inverse) et montée synchronisée de `plugin/.claude-plugin/plugin.json`.
6. **Version mineure (05 §9.5).** Ajout de champs de sortie optionnels et de paramètres optionnels (ou d'un outil) = classe **Ajout** → version mineure **1.8.0** (rubrique « Tool surface » dans `CHANGELOG.md`).
7. **Hors de ce jalon.** Branchement de `POST /consult/servicePublicLinksArticle` / `comporteLiensSP` (Option C, V-264), vérification automatique de vigueur côté serveur, suivi des liens hors Légifrance (Cerfa, `impots.gouv.fr`, `urssaf.fr`), suivi des recodifications/renumérotations et historique des fiches.

## Questions tranchées

| Question | Décision (2026-12-01) | Options écartées |
|---|---|---|
| **Q54** Niveau de liaison Service-Public ↔ loi | **B** : sens fiche → loi enrichi (`complement`, `cited_articles`, plages) + sens inverse 100 % local depuis l'archive en mémoire | A : fiche → loi seul (manque le trajet loi → démarches) ; C : couplage PISTE `servicePublicLinksArticle` et vigueur opt-in (double source, quotas, ~70 % faux positifs d'ADR-0032, dépend d'un compte PISTE) |
| **Q55** Exposition MCP du sens inverse | **B1** sous réserve de V-263 : filtres optionnels sur `fr_search_service_public` (repli **B2** : outil dédié `fr_find_service_public_for_text` si V-263 l'exige) | B2 d'emblée : consomme ~1 500–2 500 octets de `tools/list` et impose une compression d'`INSTRUCTIONS_V03` |
| **Q56** Discipline ADR-0032 (0 appel PISTE caché) | **Oui** : aucun appel PISTE dans `fr_get_service_public` ; l'appelant passe `cited_articles` à `fr_verify_citations` | Non : vérification serveur automatique ou opt-in |
| **Q57** Plages d'articles dans le sens inverse | **Bornes exactes + plage simple de même préfixe numérique**, avec mention explicite de la plage citée | Bornes exactes seules (raterait `L162-3` dans `L162-1 à L162-5`) |

## Conséquences

### Positives
- Lève la perte d'`id` sur les liens `LEGISCTA`/`JORFTEXT` (58 % sur les fixtures réelles) en donnant des citations canoniques prêtes pour `fr_verify_citations` et `fr_resolve`, plus le contexte `<Complement>`.
- Ouvre le trajet article de loi → fiches pratiques en restant **100 % local, sans compte PISTE, sans quota et sans fuite réseau** (respect intégral de `PRIVACY.md` et d'ADR-0033).
- Survit aux réformes législatives qui changent le `LEGIARTI` grâce à la seconde clé `(CodeKey, ArticleNum)`.
- Zéro nouvelle dépendance Cargo ; en B1, 0 caractère ajouté à `INSTRUCTIONS_V03`.

### Négatives
- Le premier appel inverse de la journée balaie les ~3 772 fichiers XML complets (coût temps et pic RAM à mesurer en V-260).
- Une fiche retrouvée par `(code, article)` peut commenter une ancienne rédaction ou rater une recodification (renumérotation) ; l'utilisateur doit toujours vérifier `updated` et l'article en vigueur.
- Les descripteurs de Service-Public changent : les clients qui épinglent redemandent une approbation.

### À surveiller
- **NON VÉRIFIÉ** [V-259 · sp-liens-sans-id-et-titres] : part sans `id`, couverture du parseur sur les 45 269 liens réels et variantes de noms de codes DILA (bloquant PR 2).
- **NON VÉRIFIÉ** [V-260 · sp-index-inverse-memoire-temps] : temps de construction et pic RSS de l'index inverse paresseux sur WSL 24 Go (bloquant PR 2).
- **NON VÉRIFIÉ** [V-261 · sp-complement-frequence-budget] : fréquence et taille p99/max de `<Complement>` dans le budget de 20 000 caractères (bloquant PR 2).
- **NON VÉRIFIÉ** [V-262 · sp-legiarti-obsoletes] : part des `LEGIARTI` de l'archive pointant vers une version `MODIFIE`/`ABROGE` (calibrage de la note).
- **NON VÉRIFIÉ** [V-263 · sp-surface-b1-semver-budgets] : verdict exact de `xtask lock-descriptors --compare` et octets `tools/list` pour B1 vs B2 (bloquant PR 2).
- **NON VÉRIFIÉ** [V-265 · sp-crpa-d312-11-liste] : vérification verbatim de la liste annexe de l'art. D. 312-11 CRPA pour la documentation.

### Tests qui la gardent
- `lf-domain` : `code_first` sur plages/listes (`Code X : articles A à B`), non-régression de la suite de citations existante, extraction `cited_articles` (≤ 50, bornes dépliées, relecture à l'identique par le parseur), comparateur de plages simples (`L162-3` ∈ `L162-1 à L162-5`, exclusions `bis`/`ter` et préfixes différents).
- `lf-adapter-service-public` : extraction `<Complement>`, construction paresseuse (0 balayage complet sur une recherche textuelle ordinaire), cache et invalidation au renouvellement d'archive, double clé ID exact + `(CodeKey, ArticleNum)`, plafonds mémoire/éléments, proxy témoin confirmant 0 requête réseau supplémentaire.
- `lf-adapter-mcp` et `xtask` : `lock-descriptors --compare v1.7.0` (Ajout seul), budget de sortie 20 000 caractères, tests de dérive de la skill `droits-et-demarches`, couverture 100 % des régions et 0 mutant survivant.

## Alternatives envisagées

| Option | Raison du rejet |
|---|---|
| Option A (sens fiche → loi seul) | Ne répond pas au besoin symétrique très fréquent de partir d'un article cité par un notaire, une banque ou le fisc vers la démarche pratique. |
| Option C (couplage PISTE `servicePublicLinksArticle` + vigueur serveur) | Double source de vérité (archive DILA vs PISTE), 20 à 100 requêtes PISTE par grosse fiche, dépendance au compte PISTE, et biais prouvé d'ADR-0032 (~70 % de faux positifs). |
| Index inverse construit dès le chargement initial de l'archive | Pénaliserait le premier `fr_search_service_public` ordinaire (aujourd'hui 3,6 s + 1,2 s en ne lisant que 64 Kio par XML). |
| Index inverse par `LEGIARTI` seul | Raterait à la fois les sections `LEGISCTA` (~58 % sur les fixtures) et les fiches dont le `LEGIARTI` pointe vers une version `MODIFIE`. |

## Références et sources

- Code vérifié à `a843bbd` (v1.7.0) : `crates/lf-domain/src/guidance/references.rs:1-70,565-618`, `crates/lf-domain/src/citation/grammar/codes.rs:778-809,1081-1088,1350-1356`, `crates/lf-domain/src/doctrine/cited.rs:1-120`, `crates/lf-adapter-service-public/src/page.rs:436-457`, `crates/lf-adapter-service-public/src/store.rs:138-157`, `crates/lf-adapter-mcp/src/views/get_text.rs:98-134`, `crates/lf-adapter-mcp/src/views/get_service_public.rs:33-111`, `tests/tools.lock.json:13,112-113`.
- Textes officiels (lus le 2026-12-01) : mentions légales `service-public.gouv.fr` (DILA) ; art. L. 80 A LPF ; art. L. 312-2, L. 312-3 et D. 312-11 CRPA ; décret n° 2018-1047 du 28 novembre 2018 (`legifrance.gouv.fr`).
- Plan et ADR : [ADR-0032](0032-bofip-articles-cites.md), [ADR-0033](0033-service-public-fiches-pratiques.md), [ADR-0037](0037-skills-de-base.md) ; [00-decisions.md](../plan/00-decisions.md) §0, §6, §7, §11, §14 (AM-63, AM-99, AM-100, AM-106) ; [05-outils-mcp.md](../plan/05-outils-mcp.md) §5.16, §5.17, §9.5 ; [07-feuille-de-route.md](../plan/07-feuille-de-route.md) §2.12 et §2.18 (jalon ML) ; [09-risques-et-questions.md](../plan/09-risques-et-questions.md) §2.20, §2.23, §2.27.
