# ADR-0039 — Force des sources : champ conservateur `authority` sur les lectures, notes harmonisées et quatre skills enrichies

- **Statut** : **Accepté** (2026-12-02, fusion de la PR #131 ; précisé le 2026-12-03 : V-271, V-272, V-274 et V-275 levées sur fixtures/code/budgets, omission stricte de `authority` sur BOFiP `kind: "news"`). Choix du propriétaire du 2026-12-01 : « fais tout ce que tu me recommande », soit Q61 = C, Q62 = omission stricte + `ordinance` et Q63 = enrichir les quatre skills existantes.
- **Date** : 2026-12-01
- **Jalons concernés** : MA (Autorité des sources, 07 §2.19), en deux à trois PR après cette PR de documents (PR 1 : vérifications, domaine et vues ; PR 2 : quatre skills et prompt `etat_du_droit`, regroupable avec PR 1). Ajout d'un champ de sortie optionnel (`authority`) sur les neuf outils de lecture `fr_get_*` : version mineure (**1.9.0** proposée, ou regroupable avec `ML` dans **1.8.0**).
- **Questions liées** : Q61 (architecture : Option C), Q62 (cas ambigus : omission + `ordinance`), Q63 (organisation des skills : enrichir les 4 skills existantes), toutes trois décidées le 2026-12-01.
- **Vérifications** : V-271 à V-275 (09 §2.28), ouvertes par cette PR ; **V-271**, **V-272**, **V-274** et **V-275** bloquantes avant la fusion du code ; V-273 non bloquante tant que la valeur prudente `regulator_decision` est retenue.
- **Amendements** : AM-107 (00 §14). Complète [00-decisions.md](../plan/00-decisions.md) §0, §6, §7, §11 et [05-outils-mcp.md](../plan/05-outils-mcp.md) §5 ; respecte `FR-002` (05 §5.8), les règles de `lf-domain` pur (00 §2) et le plafond d'instructions de 4 000 caractères (ADR-0033, décision 14). Aucune décision d'ADR-0001 à ADR-0038 ne change.

## Contexte

- **Le manque.** Sur une même question, un utilisateur (en particulier un non-juriste) lit souvent plusieurs sources dans la même session : une fiche Service-Public, un article de code, une page du BOFiP et un arrêt trouvé sur Judilibre ou Légifrance. Aujourd'hui, aucun des neuf outils de lecture (`fr_get_text`, `fr_get_act`, `fr_get_decision`, `fr_get_deliberation`, `fr_get_convention`, `fr_get_company_agreement`, `fr_get_bofip`, `fr_get_service_public`, `fr_get_judilibre`) ne porte de champ structuré indiquant le rang institutionnel de la source.
- **Asymétries des notes existantes (`a843bbd`).**
  - BOFiP (`crates/lf-adapter-mcp/src/views/search_bofip.rs:30`, `crates/lf-adapter-mcp/src/views/get_bofip.rs:35-41`) : `doctrine_note` cite l'article L. 80 A du LPF (vérifié sur `LEGIARTI000037312533`, V-225), mais ne mentionne ni l'article L. 80 B (rescrit) ni le fait que le BOFiP ne lie pas le juge.
  - Service-Public (`crates/lf-adapter-mcp/src/views/search_service_public.rs:31`, `crates/lf-adapter-mcp/src/views/get_service_public.rs:33-37`) : `guidance_note` dit « not the law », sans préciser explicitement « not opposable ».
  - Judilibre (`crates/lf-adapter-mcp/src/views/search_judilibre.rs:29`, `crates/lf-adapter-mcp/src/views/get_judilibre.rs:80`) : `case_law_note` rappelle la pseudonymisation et l'article L. 111-13 du COJ, sans mentionner l'absence de règle du précédent (art. 5 du Code civil) ni la distinction Cour de cassation / juges du fond.
  - Conventions collectives (`crates/lf-adapter-mcp/src/views/get_convention.rs:37`) : le champ `etat` ne porte pas `ETAT_GLOSSARY_SHORT` (contrairement à `fr_get_act`, `crates/lf-adapter-mcp/src/views/get_act.rs:33`).
- **État des quatre skills existantes.** `verifier-une-regle-de-droit`, `doctrine-fiscale`, `lire-la-jurisprudence` et `droits-et-demarches` comptent entre 57 et 68 lignes sur un plafond de 150 (`crates/lf-adapter-mcp/src/skills.rs:151`). Elles couvrent déjà le rescrit L. 80 B et le fait que le BOFiP ne lie pas le juge (`plugin/skills/doctrine-fiscale/SKILL.md:32,53` ; `plugin/skills/verifier-une-regle-de-droit/SKILL.md:35,46`), ainsi que les articles 62 de la Constitution et 5 du Code civil (`plugin/skills/lire-la-jurisprudence/SKILL.md:44`), mais laissent plusieurs lacunes pédagogiques : préfixes d'articles (`L.`, `LO.`, `R*`, `R.`, `D.`, `A.`), statut des ordonnances non ratifiées (art. 38 de la Constitution), détail des quatre alinéas de L. 80 A, articles exacts du CRPA (`L. 312-2`, `L. 312-3`, `D. 312-11`), non-opposabilité explicite de Service-Public, distinction CNIL sanction vs recommandation, et portée de la publication au Bulletin ou au Recueil Lebon. En outre, les skills n'atteignent pas les clients MCP qui ne les chargent pas (`docs/adr/0037-skills-de-base.md:17`).
- **Contraintes de surface et d'API (`a843bbd`).**
  - Les instructions serveur mesurent **3 992 / 4 000 caractères** (`crates/lf-adapter-mcp/src/text.rs:46,324` ; Claude Code coupe à 4 096) : 8 caractères de marge seulement.
  - `tools_list_bytes` pèse **57 287 / 59 000 octets** (`tests/tools.lock.json:113` ; 1 713 octets de marge).
  - `V-142` est déjà levée en sandbox pour `LOI` (`docs/plan/09-risques-et-questions.md:1083,1101`, seul le commentaire de `crates/lf-domain/src/entity/article.rs:43,54-55` est périmé), mais les autres valeurs de `textTitles[].nature` (décrets, ordonnances, arrêtés) et la confirmation production restent à recenser (**NON VÉRIFIÉ** [V-271 · autorite-nature-prefixes-codes]). Certains codes anciens (Code civil, CGI, Code pénal) portent des articles sans préfixe `L.`/`R.`/`D.`/`A.`.
  - Le serveur respecte `FR-002` (`crates/lf-domain/src/coverage.rs:290-294`) : il n'évalue jamais la force juridique d'un texte pour un cas particulier.
- **Socle juridique vérifié le 2026-12-01** (`legifrance.gouv.fr`, `impots.gouv.fr`, `conseil-etat.fr`, `service-public.gouv.fr`) : Constitution art. 34, 37, 38 (ordonnance à valeur réglementaire tant qu'elle n'est pas expressément ratifiée), 55 (traités/UE > loi, hors couverture `FR-009`) et 62 (décisions du Conseil constitutionnel) ; Code civil art. 1er et 5 ; LPF art. L. 80 A (`LEGIARTI000037312533`) et L. 80 B (`LEGIARTI000048561952`, à reconfirmer en `V-274`) ; CRPA art. L. 312-2 et L. 312-3 ; fiches Service-Public purement informatives et non opposables.

## Décision

1. **Type pur `SourceAuthority` dans `lf-domain` (0 nouvelle crate, 0 appel réseau).** Énumération fermée déduite exclusivement des signaux sûrs déjà présents dans la réponse amont :
   - `constitutional_ruling` (`fr_get_decision` sur `CONSTEXT`) ;
   - `legislation` (`fr_get_act` sur `LOI`, `LOI_ORGANIQUE`, `LOI_CONSTITUTIONNELLE` ; `fr_get_text` uniquement sur préfixe `L.`/`LO.` avéré ou nature parent législative confirmée par V-271) ;
   - `regulation` (`fr_get_act` sur `DECRET`, `ARRETE` ; `fr_get_text` uniquement sur préfixe `R*`/`R.`/`D.`/`A.` avéré après V-271) ;
   - `ordinance` (`fr_get_act` sur `ORDONNANCE` — catégorie dédiée, jamais confondue avec `legislation` ni `regulation`) ;
   - `supreme_court` (`fr_get_judilibre` `Court::Cassation` ; `fr_get_decision` Cour de cassation ou Conseil d'État selon la table vérifiée en V-272) ;
   - `lower_court` (`fr_get_judilibre` `ca`/`tj`/`tcom`/`cph` ; `fr_get_decision` CA, CAA, TA, TJ selon V-272) ;
   - `collective_agreement` (`fr_get_convention`, `fr_get_text` `KALIARTI`) et `company_agreement` (`fr_get_company_agreement`) ;
   - `regulator_decision` (`fr_get_deliberation`, CNIL — valeur prudente tant que sanction vs droit souple n'est pas distingué) ;
   - `tax_doctrine` (`fr_get_bofip` `kind == doctrine` ; `tax_news` ou omission pour `kind == news`, tranché par V-274) ;
   - `public_guidance` (`fr_get_service_public`).
2. **Omission stricte sur tout cas ambigu (Q62).** En cas d'absence de signal certain (code entier mêlant `L.` et `R.`, article de code sans préfixe type Code civil ou CGI, `ParentNature::Unknown`, juridiction non reconnue), `authority` vaut `None` et est **omis du JSON** (jamais `null`, jamais deviné). Le champ qualifie uniquement la catégorie institutionnelle objective du document et ne déroge jamais à `FR-002`.
3. **Champ optionnel `authority` sur les neuf outils `fr_get_*`, avec sous-énumérations par outil.** Chaque vue de lecture n'expose dans son `outputSchema` que les valeurs qu'elle peut réellement émettre (ex. `["tax_doctrine", "tax_news"]` pour `fr_get_bofip`, `["public_guidance"]` pour `fr_get_service_public`) afin de minimiser le coût en octets dans `tools_list_bytes`. Si le total dépasse 59 000 octets, `TOOLS_LIST_BUDGETS` (`xtask/src/lock_descriptors/checks.rs:43`) et `descriptor_size_budget` (`crates/lf-adapter-mcp/tests/budgets.rs:2360`) sont relevés selon la règle AM-63 (+3 %, arrondi à la centaine supérieure, V-275).
4. **Harmonisation des notes fixes et glossaires.**
   - `ConventionView::etat` (`crates/lf-adapter-mcp/src/views/get_convention.rs:37`) reçoit `ETAT_GLOSSARY_SHORT`.
   - `guidance_note!` précise que la fiche n'est pas opposable (« not opposable »).
   - `doctrine_note!` mentionne le rescrit (art. L. 80 B LPF, après V-274) et que la doctrine ne lie pas le juge (« does not bind courts »).
   - `CASE_LAW_NOTE` ajoute une phrase courte rappelant l'absence de règle du précédent (art. 5 C. civ.) et la distinction entre Cour de cassation et juges du fond.
   - Chaque constante reste sous sa réserve `*_CONSTANTS_RESERVE_CHARS` (V-275).
5. **Enrichissement des quatre skills existantes et du prompt `etat_du_droit` (Q63).** Sans créer de septième skill (pour ne pas diluer le routage V-247), les quatre skills existantes (`verifier-une-regle-de-droit`, `doctrine-fiscale`, `lire-la-jurisprudence`, `droits-et-demarches`) et le corps de `ETAT_DU_DROIT_TEXT` (`crates/lf-adapter-mcp/src/prompts.rs:69-78`) sont complétés : lecture de `authority`, préfixes `L.`/`LO.`/`R*`/`R.`/`D.`/`A.`, ordonnances art. 38, quatre alinéas L. 80 A, CRPA L. 312-2/L. 312-3/D. 312-11, non-opposabilité Service-Public, CNIL sanction vs recommandation, publication Bulletin/Lebon, valeur du JO authentifié (décret n° 2002-1064, V-275). Chaque skill reste sous 150 lignes et sans chiffre de loi (`CONTRIBUTING.md:122-123`).
6. **Instructions serveur inchangées.** `INSTRUCTIONS_V03` reste à 3 992 caractères sur 4 000 (0 caractère consommé).
7. **SemVer et verrou (`05 §9.5`).** L'ajout du champ de sortie optionnel `authority` classe le changement en **Ajout (version mineure)** ; `tests/tools.lock.json`, `plugin/.claude-plugin/plugin.json` et la rubrique « Tool surface » du CHANGELOG sont mis à jour ensemble.
8. **Hors du jalon.** Évaluation de légalité, constitutionnalité ou conventionnalité (`FR-002`), droit UE/CEDH (`FR-009`), champ `authority` sur les résultats de recherche (`fr_search*`), et création d'une skill dédiée `force-des-sources`.

## Conséquences

### Positives
- Signal structuré uniforme disponible sur **tous** les clients MCP (y compris Claude Desktop, VS Code, Cursor et `claude -p` sans plugin).
- Aucune nouvelle dépendance, aucun appel réseau supplémentaire, aucun caractère pris sur les instructions serveur.
- Omission conservatrice et valeur `ordinance` dédiée empêchant toute sur-qualification juridique trompeuse.
- Synergie directe avec le jalon `ML` (ADR-0038) : le passage d'une fiche Service-Public (`public_guidance`) vers un article de loi (`legislation` / `regulation`) devient explicite dans les données.

### Négatives
- L'ajout de `authority` sur neuf schémas de sortie consomme la marge restante de `tools_list_bytes` (1 713 octets) et impose un relèvement du plafond selon AM-63 (V-275).
- La classification de `fr_get_text` et `fr_get_decision` dépend de tables d'entrée à maintenir si la DILA introduit de nouvelles valeurs de `nature` ou `juridiction` (repli sûr par omission).
- Les utilisateurs du plugin Claude Code ne reçoivent l'enrichissement des quatre skills qu'après la montée de `plugin.json` à la version publiée (`CONTRIBUTING.md:125`).

### À surveiller
- **NON VÉRIFIÉ** [V-271 · autorite-nature-prefixes-codes] : valeurs complètes de `textTitles[].nature` (décrets, ordonnances, arrêtés, confirmation production), recensement des préfixes d'articles dans les fixtures, texte officiel de codification des préfixes, et nettoyage du commentaire périmé dans `crates/lf-domain/src/entity/article.rs:43,54-55`.
- **NON VÉRIFIÉ** [V-272 · autorite-juridictions-juri-cetat] : valeurs exactes de `juridiction` dans les fixtures JURI et CETAT pour séparer `supreme_court` et `lower_court` sans faux classement.
- **NON VÉRIFIÉ** [V-273 · autorite-cnil-conventions] : valeurs réelles de `nature`/`nature_delib` CNIL et rédaction verbatim des articles L. 2261-9 et L. 2261-10 du Code du travail (non bloquant tant que `regulator_decision` reste neutre).
- **NON VÉRIFIÉ** [V-274 · autorite-l80b-bofip-actualites] : version en vigueur exacte de LPF art. L. 80 B (`LEGIARTI000048561952`) et portée doctrinale des actualités BOFiP (`kind: "news"`) au regard de L. 80 A (`BOI-SJ-RES-10-10`).
- **NON VÉRIFIÉ** [V-275 · autorite-budget-reserves-jo] : coût exact en octets de `authority` dans `tools_list_bytes` (AM-63), tenue sous `*_CONSTANTS_RESERVE_CHARS`, et rédaction exacte du décret n° 2002-1064 (textes consolidés Légifrance vs JO authentifié).

### Tests qui la gardent
- `lf-domain` : tests unitaires exhaustifs de `SourceAuthority` couvrant chaque nature, préfixe (`L.`, `LO.`, `R*`, `R.`, `D.`, `A.`), ordonnance, juridiction, et tous les cas d'omission (`None`) ; 100 % des régions, 0 mutant survivant.
- `lf-adapter-mcp` : tests de sérialisation (omission quand `None`, jamais `null`), sous-énumérations par outil dans `outputSchema`, garde des réserves `*_CONSTANTS_RESERVE_CHARS`, `descriptor_size_budget` (AM-63), tests de dérive `crates/lf-adapter-mcp/src/skills.rs` (les 4 skills citent `authority` qui existe dans `tests/tools.lock.json`, < 150 lignes), `cargo xtask lock-descriptors --check` et `--compare` en classe « ajout » (mineure).

## Alternatives envisagées

| Option | Raison du rejet |
|---|---|
| Option A — Enrichissement des 4 skills + prompt `etat_du_droit` seuls | Aucun effet sur les clients MCP qui ne chargent pas les skills (Claude Desktop, VS Code, Cursor, `claude -p` sans plugin) ; aucun repère structuré dans le JSON des outils. |
| Option B — Champ `authority` + notes fixes seuls (sans enrichir les skills) | Laisse les trous pédagogiques dans les 4 skills (préfixes `L.`/`R.`, ordonnances art. 38, alinéas L. 80 A, CRPA L. 312-2/L. 312-3, Bulletin/Lebon) et n'explique pas au modèle comment exploiter `authority`. |
| Septième skill dédiée `force-des-sources` (Q63 écartée) | La force d'une source s'évalue au moment même où on la lit ; une skill séparée créerait un chevauchement de déclenchement avec les quatre skills existantes (risque sur V-247). |
| Catégorie par défaut sur les cas ambigus (Q62 écartée) | Un rang deviné (ex. article sans préfixe ou ordonnance non ratifiée classés en `legislation`) trompe le néophyte ; l'omission est plus sûre. |
| Ajouter la hiérarchie des sources dans `INSTRUCTIONS_V03` | Les instructions n'ont que 8 caractères de marge sous 4 000 (coupure Claude Code à 4 096) ; le champ structuré et les skills portent mieux cette information. |

## Références et sources

- Constitution (art. 34, 37, 38, 55, 62), Code civil (art. 1er, 5), LPF (art. L. 80 A `LEGIARTI000037312533`, art. L. 80 B `LEGIARTI000048561952`), CRPA (art. L. 312-2, L. 312-3) : `legifrance.gouv.fr`, `conseil-etat.fr`, `impots.gouv.fr` (`BOI-SJ-RES-10-10`), `service-public.gouv.fr`, vérifiés le `2026-12-01`.
- Code à `a843bbd` : `crates/lf-adapter-mcp/src/text.rs:42-46,324`, `crates/lf-adapter-mcp/src/skills.rs:151`, `crates/lf-adapter-mcp/src/prompts.rs:69-78`, `crates/lf-adapter-mcp/src/views/{search_bofip,get_bofip,search_service_public,get_service_public,search_judilibre,get_judilibre,get_act,get_text,get_decision,get_deliberation,get_convention,get_company_agreement}.rs`, `crates/lf-domain/src/entity/article.rs:14-43`, `crates/lf-domain/src/coverage.rs:290-294,332-336`, `tests/tools.lock.json:13,112-113`.
- [00-decisions.md](../plan/00-decisions.md) §0, §6, §7, §11, §14 (AM-63, AM-105, AM-107) ; [05-outils-mcp.md](../plan/05-outils-mcp.md) §5, §6.6, §8.5, §8.6, §9.5 ; [07-feuille-de-route.md](../plan/07-feuille-de-route.md) §2.19 (jalon MA) ; [09-risques-et-questions.md](../plan/09-risques-et-questions.md) §2.28 (V-271 à V-275) ; [ADR-0037](0037-skills-de-base.md).
