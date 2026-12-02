# ADR-0040 — Calcul des délais : outil calendrier pur `fr_compute_deadline` dans `lf-domain` et septième skill `calculer-un-delai`

- **Statut** : **Proposé** (2026-12-01) ; accepté par la fusion de sa PR de documents. Choix du propriétaire du 2026-12-01 : « fais tout ce que tu me recommande », soit Q58 = C, Q59 = métropole + `territory` et Q60 = Oui dès la v1.
- **Date** : 2026-12-01
- **Jalons concernés** : MT (Calcul des délais, 07 §2.20), en deux PR de code (PR 1 : moteur calendaire pur, outil `fr_compute_deadline`, compression des instructions et verrou ; PR 2 : septième skill `calculer-un-delai`, verrou et validation plugin — fusionnables si l'ampleur reste maîtrisée) après cette PR de documents et la levée de **V-266** à **V-269**. Nouvel outil MCP et nouvelle skill : version mineure (**1.10.0** proposée, ou **1.9.0** si `ML` et `MA` sortent ensemble en `1.8.0`).
- **Questions liées** : Q58 (architecture hybride : Option C), Q59 (jours fériés : métropole par défaut + `territory` Alsace-Moselle et Outre-mer), Q60 (mode `fiscal_year_end` art. R* 196-1 LPF dès la v1), toutes trois décidées le 2026-12-01.
- **Vérifications** : V-266 à V-270 (09 §2.29), ouvertes par cette PR ; **V-266**, **V-267**, **V-268** et **V-269** bloquantes avant la fusion du code ; V-270 (non-recouvrement des 7 skills) en recette avant release.
- **Amendements** : AM-108 (00 §14). Complète [00-decisions.md](../plan/00-decisions.md) §0, §6, §7, §11 et [05-outils-mcp.md](../plan/05-outils-mcp.md) §4, §5, §6.6, §8.6 ; respecte [ADR-0011](0011-dates-chrono-paris.md) (`CivilDate` pur sans `chrono`, horloge par port `Clock`), [ADR-0037](0037-skills-de-base.md) (méthode pure dans les skills, sans durée de loi en dur) et `FR-002`. Aucune décision d'ADR-0001 à ADR-0039 ne change.

## Contexte

- **Le besoin et le risque juridique.** Un modèle de langage commet régulièrement des erreurs d'arithmétique calendaire (années bissextiles, fin de mois 30/31, jour de la semaine d'une date future, fêtes mobiles liées à Pâques, report au premier jour ouvrable suivant, confusion entre délai civil ordinaire et délai franc administratif). Or, en droit français, un seul jour d'erreur sur une réclamation fiscale, un recours administratif, une rétractation ou une prescription fait perdre le droit définitivement. À l'inverse, coder des durées légales en dur dans le serveur (« 14 jours », « 2 mois », « 5 ans ») serait tout aussi dangereux : les durées changent par réforme, admettent de multiples exceptions et violeraient `FR-002` (`crates/lf-domain/src/coverage.rs:290-294`) comme `CONTRIBUTING.md:123`.
- **Existant dans le code (`a843bbd`).**
  - `CivilDate` (`crates/lf-domain/src/date.rs:1-406`, 100 % pur sans `chrono` ni `time`, `xtask/src/arch.rs:111-112`) valide déjà le calendrier grégorien et porte `days_from_civil` en oracle de test (`crates/lf-domain/src/date.rs:450-458`), mais n'expose ni ajout de jours/mois/années, ni jour de la semaine, ni calcul de Pâques ni table des jours fériés français.
  - L'horloge passe exclusivement par `Clock::today_paris()` (`crates/lf-application/src/ports/clock.rs:15-16`), implémenté par `SystemClock` (`crates/lf-app/src/clock.rs:4,37`, fondé sur `chrono` + `chrono-tz`).
  - Aucun des 19 outils (`crates/lf-application/src/tools.rs:75-95`) ni aucune des 6 skills (`plugin/skills/`) ne traite la computation des délais (`droit-a-une-date` porte uniquement sur le texte applicable à une date passée).
- **Contraintes de surface MCP (`a843bbd`).**
  - `INSTRUCTIONS_V03` pèse **3 992 / 4 000 caractères** (`crates/lf-adapter-mcp/src/text.rs:46,324` ; coupure Claude Code à 4 096), et `instructions_cite_exactly_the_tools_of_their_surface` (`crates/lf-adapter-mcp/src/text.rs:371-381`) impose que chaque outil enregistré y soit cité : ajouter un 20ᵉ outil exige de compresser ~100–140 caractères sans relever le plafond de 4 000.
  - `tools_list_bytes` pèse **57 287 / 59 000 octets** (`tests/tools.lock.json:113`, marge de 1 713 octets) : relèvement selon la règle AM-63 nécessaire.
  - `xtask/src/lock_descriptors/checks.rs:24-29` exige aujourd'hui `openWorldHint: true` sur tous les outils, alors qu'un calculateur local n'appelle aucun service externe.
- **Socle juridique vérifié le 2026-12-01** (`legifrance.gouv.fr`) : CPC art. 641 al. 1–2 (*dies a quo* exclu en jours ; même quantième ou dernier jour du mois en mois/années) et art. 642 (expiration à 24 h, prorogation si samedi/dimanche/jour férié ou chômé) ; Code du travail art. L. 3133-1 (11 jours fériés nationaux) ; LPF art. R* 196-1 (`LEGIARTI000030873173` : 31 décembre de la 2ᵉ année suivante en principe) ; Code de la consommation art. L. 221-18 et L. 221-19 (rétractation 14 jours) ; Code civil art. 2231, 2234, 2238–2241 et 2244 (causes de suspension et d'interruption, hors calcul automatique). Restent à vérifier verbatim avant code : CPC art. 640 et délais francs administratifs CJA art. R. 421-1 (**NON VÉRIFIÉ** [V-266 · delais-cpc-cja-computation]), LPF art. R* 196-2 / R* 196-3 / L. 169 (**NON VÉRIFIÉ** [V-267 · delais-fiscaux-consommation]), CCH art. L. 271-1 et fériés locaux art. L. 3134-13 / L. 3422-2 C. trav. et décret n° 83-1003 du 23 novembre 1983 (**NON VÉRIFIÉ** [V-268 · delais-ouvrables-feries-locaux]).

## Décision

1. **Moteur calendaire pur dans `lf-domain` (0 nouvelle crate, 0 I/O).** Étendre `lf-domain` (module `deadline` s'appuyant sur `CivilDate`, sans `chrono` ni dépendance nouvelle, conforme à `xtask/src/arch.rs:111-112` et ADR-0011) avec :
   - conversion civile (`days_from_civil` promu en interne), jour de la semaine et addition exacte de jours, mois (quantième / dernier jour du mois, CPC art. 641 al. 2) et années ;
   - calcul de Pâques par l'algorithme de Meeus/Jones/Butcher vérifié contre un oracle indépendant sur 1900–2199, y compris 2100 non bissextile (V-269) ;
   - les 11 jours fériés nationaux (art. L. 3133-1 C. trav.) par défaut, plus le paramètre optionnel `territory` (Q59 : `alsace_moselle`, `guadeloupe`, `guyane`, `martinique`, `mayotte`, `reunion` — complété le cas échéant de Saint-Barthélemy et Saint-Martin selon V-268, avec note sur la condition locale du Vendredi saint en Alsace-Moselle).
2. **Cinq modes de computation explicites, zéro durée légale codée en dur.**
   - `civil` : computation CPC art. 640–642 (prorogation au premier jour ouvrable suivant si fin samedi/dimanche/férié, V-266) ;
   - `administrative_clear` : délai franc administratif CJA art. R. 421-1 (V-266) ;
   - `working_days_6` : jours ouvrables (6 jours/semaine hors dimanches et fériés, V-268) ;
   - `business_days_5` : jours ouvrés (lundi au vendredi hors fériés, V-268) ;
   - `fiscal_year_end` : 31 décembre de l'année N+k (LPF art. R* 196-1, Q60 = Oui dès la v1, V-267).
   La durée (`amount`, `unit`) est toujours passée par l'appelant après lecture du texte officiel ; le binaire ne contient aucune table de durées légales de fond.
3. **Cas d'usage `compute_deadline` et outil MCP `fr_compute_deadline`.**
   - Dans `lf-application` : cas d'usage pur lisant la date courante exclusivement par `Clock::today_paris()` (`crates/lf-application/src/ports/clock.rs:15-16`), 100 % hors ligne (aucun appel PISTE, fonctionne sans identifiants). Audité comme tout appel d'outil (empreinte des arguments, aucune donnée personnelle).
   - Paramètres : `start_date` (`YYYY-MM-DD`), `amount` (entier borné), `unit` (`days`, `months`, `years`), `mode`, `territory?`, `extend_if_non_working?`.
   - Sortie structurée : `expiry_date`, `raw_expiry_date`, `extended_reason?`, `holidays_encountered`, `days_remaining_from_today`, `rule_basis` (référence de computation appliquée) et `deadline_note` (avertissement fixe : ne vérifie ni la durée légale, ni le point de départ factuel, ni la suspension ou l'interruption des articles 2231, 2234, 2238–2241 et 2244 du Code civil, ni la forclusion ; renvoi vers un professionnel si l'échéance est proche ou l'enjeu élevé).
4. **Surface MCP : compression d'`INSTRUCTIONS_V03`, budget AM-63 et `openWorldHint` (V-269).**
   - `INSTRUCTIONS_V03` est resserré de ~100–140 caractères à sens constant (comme au jalon MJ, `crates/lf-adapter-mcp/src/text.rs:320-322`) pour citer `fr_compute_deadline` en restant **≤ 4 000 caractères** (plafond jamais relevé au-delà de 4 000 à cause de la coupure Claude Code à 4 096).
   - `TOOLS_LIST_BUDGETS` (`xtask/src/lock_descriptors/checks.rs:43`) et `descriptor_size_budget` (`crates/lf-adapter-mcp/tests/budgets.rs:2360`) sont relevés selon la règle AM-63 (+3 %, arrondi à la centaine supérieure).
   - `openWorldHint` (`xtask/src/lock_descriptors/checks.rs:24-29`, Q11) : `fr_compute_deadline` étant purement local, `openWorldHint: false` est privilégié si `xtask/src/lock_descriptors/checks.rs` est adapté par outil (plus sûr), sinon `true` par uniformité ; point tranché par V-269 avant la PR de code.
5. **Septième skill `calculer-un-delai` (Q58 = C).** Ajoutée dans `plugin/skills/calculer-un-delai/SKILL.md` (source unique servie par le plugin et par le serveur, ADR-0037 ; moins de 150 lignes ; aucun chiffre de loi en dur, `CONTRIBUTING.md:123`). Elle impose : (a) lire d'abord l'article officiel en `detail: "full"` pour la durée et le point de départ, (b) choisir le bon `mode` et appeler `fr_compute_deadline`, (c) vérifier suspension, interruption, forclusion, mention des voies de recours (art. R. 421-5 CJA) et délais de distance (art. 643 CPC), (d) afficher date brute, date prorogée, source officielle datée et mise en garde si l'échéance est proche. Livrée après (ou avec) l'outil car le test de dérive `crates/lf-adapter-mcp/src/skills.rs` exige que `fr_compute_deadline` et ses paramètres figurent dans `tests/tools.lock.json`.
6. **SemVer (`05 §9.5`).** Nouvel outil + nouvelle skill → **Ajout (version mineure)** ; `tests/tools.lock.json`, `plugin/.claude-plugin/plugin.json` et la rubrique « Tool surface » du CHANGELOG sont mis à jour ensemble.
7. **Hors du jalon.** Catalogue de durées légales codées en dur, appréciation de recevabilité ou de prescription d'un dossier (`FR-002`), délais en heures ou rétrogrades, délais de droit étranger ou CEDH.

## Conséquences

### Positives
- Zéro erreur de calendrier (bissextiles, fin de mois, Pâques/Ascension/Pentecôte, prorogation week-end/férié, 31 décembre fiscal), prouvé par tests unitaires, tests de propriétés (`proptest`) et mutation.
- L'outil fonctionne **hors ligne et sur tous les clients MCP** (sans compte PISTE) ; la skill empêche l'assistant d'inventer une durée de mémoire.
- Zéro nouvelle dépendance Cargo ; aucune dette ajoutée sur `chrono` / `chrono-tz`.

### Négatives
- Compresser ~100–140 caractères dans `INSTRUCTIONS_V03` demande une relecture minutieuse pour ne perdre aucune règle de sécurité ni casser les assertions de `crates/lf-adapter-mcp/src/text.rs:329-390`.
- L'ajout d'un 20ᵉ outil et d'une 7ᵉ skill accroît `tools_list_bytes` (relèvement AM-63) et demande de vérifier le non-recouvrement de déclenchement des sept skills (V-270).

### À surveiller
- **NON VÉRIFIÉ** [V-266 · delais-cpc-cja-computation] : rédaction verbatim des art. 640, 641 et 642 CPC (portée exacte du « premier jour ouvrable suivant »), art. L. 3133-1 C. trav. et art. R. 421-1 CJA + règle jurisprudentielle des délais francs administratifs.
- **NON VÉRIFIÉ** [V-267 · delais-fiscaux-consommation] : rédaction verbatim des art. R* 196-1 (`LEGIARTI000030873173`), R* 196-2, R* 196-3 et L. 169 LPF (et report si 31 décembre non ouvrable) et art. L. 221-18 / L. 221-19 C. consom.
- **NON VÉRIFIÉ** [V-268 · delais-ouvrables-feries-locaux] : computation exacte des jours ouvrables (CCH art. L. 271-1) et ouvrés, et textes officiels des fériés locaux : Alsace-Moselle (art. L. 3134-13 C. trav.) et Outre-mer (art. L. 3422-2 C. trav. et décret n° 83-1003 du 23 novembre 1983).
- **NON VÉRIFIÉ** [V-269 · delais-paques-instructions-openworld] : oracle de Pâques sur 1900–2199 (y compris 2100), faisabilité de la compression de ~100–140 car. d'`INSTRUCTIONS_V03` sous 4 000, et règle `openWorldHint` dans `xtask/src/lock_descriptors/checks.rs:24-29`.
- **NON VÉRIFIÉ** [V-270 · delais-declenchement-sept-skills] : non-recouvrement de déclenchement entre `calculer-un-delai` et les six skills existantes (rejeu sur le modèle de V-247).

### Tests qui la gardent
- `lf-domain` : oracle Pâques 1900–2199, cas limites calendrier (29 février, 2100, 31 janv. + 1 mois, 31 déc. week-end, fériés consécutifs Ascension/Pentecôte, chaque `territory`), `proptest` de monotonie et d'invariants sur les 5 modes ; 100 % des régions, 0 mutant survivant.
- `lf-application` : `FixedClock` pour `days_remaining_from_today` (futur, jour J, dépassé), zéro appel réseau (proxy témoin), audit strict vérifié.
- `lf-adapter-mcp` et `xtask` : `instructions_fit_budget` (≤ 4 000), `instructions_cite_exactly_the_tools_of_their_surface` (20 outils), `descriptor_size_budget` (AM-63), tests de dérive `crates/lf-adapter-mcp/src/skills.rs` (7 skills, `calculer-un-delai` embarquée), `cargo xtask lock-descriptors --check` et `--compare` en classe « ajout » (mineure), `claude plugin validate`.

## Alternatives envisagées

| Option | Raison du rejet |
|---|---|
| Option A — Skill `calculer-un-delai` seule (sans outil) | Laisse le modèle calculer Pâques, les jours de la semaine et les reports de tête (erreurs silencieuses de 1 à 4 jours → forclusion) et reste invisible sur les clients sans skills. |
| Option B — Outil `fr_compute_deadline` seul (sans skill) | Sans méthode imposée, le modèle risque de passer un mauvais `mode` ou une durée de mémoire au lieu de lire l'article officiel et de vérifier suspension/interruption. |
| Outil « catalogue de délais légaux codés en dur » | Danger majeur : une durée codée en dur devient fausse dès une réforme ou un régime spécial et contredit `FR-002` et `CONTRIBUTING.md:123`. |
| Ajout d'une crate externe de calendrier ou de jours fériés | Inutile pour les règles françaises déterministes sur `CivilDate` ; ajouterait une dépendance à contrôler (14 jours, `deny.toml`, `DOMAIN_ALLOWED`). |

## Références et sources

- CPC (art. 641, 642, 643), Code civil (art. 2224, 2228–2229, 2231–2232, 2234, 2238–2241, 2244), LPF (art. R* 196-1 `LEGIARTI000030873173`, art. L. 169), CJA (art. R. 421-1, R. 421-5), CRPA (art. L. 411-2), Code de la consommation (art. L. 221-18, L. 221-19), Code du travail (art. L. 3133-1, L. 3134-13, L. 3422-2) : `legifrance.gouv.fr` et `travail.gouv.fr`, vérifiés le `2026-12-01` (points non vérifiés verbatim : `V-266` à `V-268`).
- Code à `a843bbd` : `crates/lf-domain/src/date.rs:1-406,450-458`, `crates/lf-application/src/ports/clock.rs:11-17`, `crates/lf-app/src/clock.rs:4,37`, `crates/lf-adapter-mcp/src/text.rs:41-46,320-325,371-381`, `xtask/src/lock_descriptors/checks.rs:18-43`, `tests/tools.lock.json:13,112-113`, `CONTRIBUTING.md:123`.
- [00-decisions.md](../plan/00-decisions.md) §0, §6, §7, §11, §14 (AM-63, AM-105, AM-108) ; [05-outils-mcp.md](../plan/05-outils-mcp.md) §4.2, §5, §6.6, §8.6, §9.5 ; [07-feuille-de-route.md](../plan/07-feuille-de-route.md) §2.20 (jalon MT) ; [09-risques-et-questions.md](../plan/09-risques-et-questions.md) §2.29 (V-266 à V-270) ; [ADR-0011](0011-dates-chrono-paris.md) ; [ADR-0037](0037-skills-de-base.md).
