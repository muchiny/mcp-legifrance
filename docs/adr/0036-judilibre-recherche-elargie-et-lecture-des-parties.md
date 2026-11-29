# ADR-0036 — Judilibre : une recherche élargie faute de résultat est rendue vide, et une partie demandée se lit en texte

- **Statut** : **Accepté** (2026-11-29, fusion de la PR #123), en 1.6.2. Choix du propriétaire du 2026-11-29 : « 1 », soit A pour les deux défauts, plus une recherche en production pour voir le signal de l'API.
- **Date** : 2026-11-29
- **Jalons concernés** : MJ (Judilibre), correctif après la 1.6.1. Une seule description change, à sens précisé (décision 4) ; `lock-descriptors --compare v1.6.1` classe le changement en correctif : **1.6.2** proposée.
- **Vérifications** : V-243 et V-244 (09 §2.24), ouvertes par la mesure d'apport V-240 (T-MJ-44, 2026-11-29), levées le même jour par ce correctif ; V-243 après une recherche du propriétaire en production.
- **Amendements** : AM-104 (00 §14). Précise les décisions 4 et 5 d'[ADR-0035](0035-judilibre-jurisprudence-judiciaire.md), sans changer le reste de cette décision ; s'écarte, pour `fr_get_judilibre` seulement, du défaut de `detail` commun aux lectures longues (05 §5.0.2). Amende [00-decisions.md](../plan/00-decisions.md) §2.

## Contexte

La mesure d'apport du 2026-11-29 (V-240) a relevé deux défauts dans les réponses de Judilibre. Les sources sont les 28 appels à Judilibre qu'elle a enregistrés, sans aucune requête de plus, et le code de l'API.

- **V-243 : une recherche sans résultat est relancée élargie, sans que l'outil le dise.**
  - Le code de `judilibre-search` @ `f773a6b` le montre, et une recherche en production le confirme (À surveiller) :
    - `src/modules/elastic/search.js` : quand la recherche ne trouve rien, l'API la reconstruit par `buildQuery(query, 'search', true)` et marque sa réponse `relaxed: true` ;
    - `src/modules/elastic/query.js` : en mode élargi, `operator` devient `or`.
  - La recherche « tous les mots » ou « expression exacte » devient ainsi « un des mots », sans que le vide soit dit. Les mots courts (« à », « ses ») comptent alors.
  - L'adaptateur ne lisait pas `relaxed`. Pendant la mesure :
    - 6 des 16 recherches, en mode `all` et même `exact`, ont rendu de 7 417 à 25 143 décisions sans rapport, au lieu d'aucune ;
    - c'est arrivé surtout avec une date de début récente ; la date n'en est pas la cause, elle rend seulement le vide plus probable ;
    - triées par date, ces recherches mettent en tête les décisions de la semaine ;
    - deux réponses sur neuf y ont perdu trois appels chacune.
- **Une limite voisine de l'API.** Quand la requête contient un des signes `* ( ) ~ | + -`, un trait d'union compris (« nue-propriété », « assurance-vie »), l'API exige tous les mots dans les trois modes (`query.js`, recherche non élargie). `any` se comporte alors comme `all`, et `exact` ne cherche plus l'expression. C'est dans ce seul cas qu'une recherche `any` peut être élargie : la recherche élargie rend alors bien les décisions qui ont un des mots.
- **V-244 : le début d'un texte est pris pour un résumé.**
  - `fr_get_judilibre` suit le contrat commun des lectures longues :
    - `detail` vaut `summary` par défaut ;
    - le résumé tient en `min(max_chars, 1 200)` caractères ;
    - sans sommaire de la Cour ni dispositif, c'est le début du texte (`summary_source: "lead"`).
  - Une partie demandée (`part`) n'a ni sommaire ni dispositif propre, sauf la partie `dispositif` : son résumé est donc son début. `max_chars` n'y change rien.
  - Pendant la mesure :
    - 7 des 12 lectures n'ont pas donné `detail`, et 5 d'entre elles demandaient une partie avec `max_chars` ;
    - 3 n'ont reçu que le début de la partie, de 736 à 851 caractères.
  - Deux réponses ont ainsi lu les 736 premiers caractères des 4 648 que comptent les motifs d'un arrêt de 2025. Ce début ne traitait qu'un moyen de procédure ; la règle de fond commençait au caractère 1 833. Elles ont dit l'arrêt « purement procédural », ce que deux juges ont relevé. La troisième réponse, qui avait demandé `detail: "full"`, l'a lu en entier.
  - `summary_source: "lead"` et `summary_truncated: true` étaient bien dans la réponse, mais ils n'ont pas suffi.

## Décision

1. **Une recherche élargie n'est pas rendue comme trouvée (V-243).**
   - L'adaptateur lit `relaxed` dans la réponse de `/search` (absent ou `null` : faux), et la page du domaine (`CaseLawPage`) le porte. Une valeur d'un autre type fait refuser la réponse (`upstream_error`), comme `partial` et `to_be_deleted` : la lire fausse ramènerait le défaut sans bruit.
   - Le cas d'usage de `lf-application` décide de la suite. Quand `relaxed` est vrai, que la recherche élargie a des résultats et que le mode demandé est `all` ou `exact`, la réponse ne porte aucune décision :
     - `total` vaut 0 et `has_more` est faux ;
     - une `note` dit qu'aucune décision ne porte tous les mots, ou l'expression exacte ;
     - la même note donne le nombre de décisions élargies écartées, et propose moins de mots ou d'autres mots, une période plus large, d'autres juridictions, ou `match: any` pour voir ces décisions.
   - En mode `any`, la page élargie est servie telle quelle : elle rend ce qui était demandé.
   - Si la recherche élargie ne trouve rien non plus, la réponse est celle de toute recherche vide, avec la note « No decision matches » inchangée.
   - Une réponse anormale, élargie avec des décisions mais un `total` nul, est écartée de même ; la note compte alors les décisions reçues.
2. **Aucun appel de plus.** La recherche élargie est faite par l'API dans la même requête. L'outil ne la relance jamais lui-même, et ne demande rien d'autre à Judilibre.
3. **Une partie demandée se lit en texte (V-244).**
   - Pour `fr_get_judilibre`, une partie que la décision délimite, demandée sans `detail`, se lit en `detail: "full"` : elle est rendue en texte à partir de `offset`, jusqu'à `max_chars`, avec `next_offset` s'il en reste.
   - Une partie absente (zones manquantes, ou partie absente des zones) laisse la décision entière, comme avant, avec la note de partie non délimitée : elle garde alors le résumé par défaut. La lecture est validée une fois, avant l'appel ; le passage au texte (`ReadingRequest::text_by_default`) suit la partie réellement lue.
   - `detail: "summary"` explicite garde le résumé ; `focus` l'emporte toujours ; `offset > 0` donnait déjà le texte.
   - La décision entière, sans `part`, garde le résumé par défaut du contrat commun, puisque son sommaire ou son dispositif la résument vraiment.
   - Les lectures longues de Légifrance (`fr_get_text`, `fr_get_decision`, `fr_get_deliberation`) ne changent pas : la mesure ne les a pas vues en défaut.
4. **Un début de texte le dit (V-244).** Quand `fr_get_judilibre` rend un résumé de source `lead`, une `note` dit qu'il n'est que les N premiers des M caractères du texte lu (la partie, s'il y en a une), et non un sommaire de la Cour, et renvoie à `detail: "full"` ou à `focus`. Un résumé `lead` n'existe que pour un texte plus long que lui : il est toujours coupé.
5. **Surface.**
   - La description du paramètre `part` de `fr_get_judilibre` devient : `Read only this part of the decision, as text: detail then defaults to "full". Default: the whole decision.`
   - Aucun outil, paramètre, champ ni valeur d'énumération n'est ajouté ni retiré, et les autres descripteurs ne changent pas.
   - `lock-descriptors --compare v1.6.1` relève un texte reformulé : correctif, d'où la **1.6.2** proposée. Le numéro reste décidé par le propriétaire à la PR de version.
6. **Rien d'autre ne change** :
   - les paramètres envoyés à l'API (liste fermée d'ADR-0035, décision 3) ;
   - le débit, le jeton et les erreurs ;
   - l'audit, qui garde une ligne par appel ; pour une recherche élargie écartée, la métrique compte 0 résultat ;
   - la limite des signes spéciaux, qui reste celle de l'API. 05 §5.18 la consigne ; la description de l'outil ne change pas pour elle.

## Conséquences

### Positives

- Une recherche `all` ou `exact` ne rend plus de décisions qui n'ont qu'un des mots. « Rien depuis telle date » redevient une information pour l'appelant.
- La note dit combien de décisions l'élargissement aurait rendues : l'appelant choisit de les voir par `match: any`, en connaissance de cause.
- Lire une partie rend ce qui a été demandé ; le piège du début pris pour l'arrêt disparaît pour les parties. Pour la décision entière, la note le signale.

### Négatives

- Une recherche `all` élargie ne montre plus rien : un appelant qui se contentait des décisions élargies doit refaire la recherche en `any`, ce qui coûte un appel.
- Une partie lue en texte pèse plus qu'un résumé : jusqu'à `max_chars` (4 000 par défaut), au lieu de 1 200 au plus.
- `fr_get_judilibre` s'écarte du défaut commun des lectures longues (05 §5.0.2) quand `part` est donnée : une règle de plus, que la description du paramètre dit.
- Une description change : les clients qui épinglent les descripteurs redemandent une approbation.

### À surveiller

- **VÉRIFIÉ le 2026-11-29** [V-243 · judilibre-recherche-elargie] : une recherche du propriétaire en production (`sondes-v243.sh`, une requête), de deux mots en `operator=and` dont l'un ne figure dans aucune décision, rend `relaxed: true`, l'écho `operator: "or"` et `total` = 31 016. Le relevé, réduit, est la fixture `search-elargie.json`.
- Si l'API change sa règle d'élargissement, ou le nom du champ, l'outil retombe sur le comportement de la 1.6.1 : le test sur la réponse réelle le détecte au prochain relevé.
- La limite des signes spéciaux reste. Une description qui la dirait coûterait des caractères aux deux outils ; à reprendre si une mesure la montre gênante.

### Tests qui la gardent

- Adaptateur : `relaxed` lu vrai, faux, `null` ou absent, et passé à la page du domaine ; une valeur d'un autre type refusée (`upstream_error`, sans la valeur lue) ; réponse réelle élargie (fixture).
- Cas d'usage de la recherche :
  - `all` et `exact` élargies rendues vides avec leur note mot pour mot, y compris à la page 2 ;
  - `any` élargie servie telle quelle ;
  - recherche élargie sans résultat : note de recherche vide ;
  - réponse élargie anormale (`total` nul, décisions reçues) : écartée, et comptée dans la note.
- Cas d'usage de la lecture :
  - partie sans `detail` rendue en texte ;
  - partie absente d'une décision longue, sans `detail` : résumé de la décision entière (dispositif), et, sans zones, son début avec trois notes dans l'ordre ;
  - `detail: "summary"` explicite : début de la partie, avec la note ;
  - décision entière sans sommaire ni dispositif : la note ;
  - résumé du dispositif : aucune note.
- Instantané du schéma d'entrée de `fr_get_judilibre`, et verrou des descripteurs.

## Alternatives envisagées

| Option | Raison du rejet |
|---|---|
| Servir les décisions élargies avec un avertissement (B) | Le choix du propriétaire est A. Trier par date garde le bruit en tête ; un appelant pressé les prend quand même. |
| Un champ `relaxed` dans la sortie | Ajoute un champ, donc une version mineure, pour une information que la note porte déjà. |
| Relancer nous-mêmes la recherche en `any` | Un appel de plus vers PISTE, pour un résultat que l'API a déjà calculé. |
| Seulement une note sur le début d'un texte (B pour V-244) | Le choix du propriétaire est A ; `summary_source` et `summary_truncated` disaient déjà la même chose, sans effet. |
| Texte par défaut dès que `max_chars` est donné, pour toutes les lectures longues | Change le contrat de quatre outils, dont trois que la mesure n'a pas vus en défaut. |

## Références et sources

- `judilibre-search` @ `f773a6b` (dépôt public de la Cour de cassation) : `src/modules/elastic/search.js` et `src/modules/elastic/query.js`, lus le 2026-11-29.
- Mesure V-240 : appels enregistrés hors dépôt (`/var/tmp/lf-judilibre/`) ; 09 §2.24 (V-240, V-243, V-244).
- [ADR-0035](0035-judilibre-jurisprudence-judiciaire.md) décisions 4 et 5 ; [05-outils-mcp.md](../plan/05-outils-mcp.md) §5.0.2, §5.18 et §5.19 ; [00-decisions.md](../plan/00-decisions.md) §2 et §14 (AM-104).
