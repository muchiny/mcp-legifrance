# ADR-0037 — Skills de base : six méthodes de lecture, livrées par un plugin puis par le serveur

- **Statut** : **Accepté** (2026-12-01, fusion de la PR #127), en 1.7.0. Choix du propriétaire du 2026-12-01 : « 1 », soit Q46 = 1 (deux canaux) et Q47 = 1 (six skills).
- **Date** : 2026-12-01
- **Jalons concernés** : MK (Skills de base, 07 §2.14), en deux PR de code après cette PR de documents. Le serveur ne change qu'à la seconde : ajout d'une capacité et de ressources, donc version mineure, **1.7.0** proposée.
- **Questions liées** : Q46 (canal de livraison : plugin puis serveur) et Q47 (jeu de six skills), toutes deux décidées le 2026-12-01 (réponse « 1 »).
- **Vérifications** : V-245, V-246 et V-247 (09 §2.25), ouvertes par cette PR. V-245 et V-246 sont levées par l'essai réel qui sépare les deux PR de code. **Levées toutes trois le 2026-12-01** (09 §2.20, 07 T-MK-20 à T-MK-22).
- **Amendements** : AM-105 (00 §14). Amende 00 §6 et 05 §2.2 (« jamais d'`extensions` ») : une seule extension est permise. Aucune décision d'ADR-0001 à ADR-0036 ne change.

## Contexte

- **Les instructions du serveur n'ont plus de place.** Elles font 3 992 caractères sur 4 000 (`text.rs:324` ; `tests/tools.lock.json`, `sizes.instructions_chars`). Claude Code coupe à 4 096 (`text.rs:42-43`). Rien d'une méthode de lecture n'y tient sans retirer du texte, et le texte est verrouillé (G2 de 07 §2.14, 05 §9).
- **Les prompts ne couvrent qu'une source.** Les trois prompts (`analyser_decision`, `verifier_citations`, `etat_du_droit`) ne citent que des outils Légifrance (`prompts.rs:64-73`, `:164-166`). Ni le BOFiP, ni Service-Public, ni Judilibre n'y figurent. Un utilisateur doit en plus les choisir à la main.
- **La mesure d'apport dit où est le gain.** Mesure A/B du 2026-12-01 (07 §1.5, 09 §2.20) : +4,15 points sur 40 avec le serveur. L'écart vient surtout des sources (5,8 puis 8,7 sur 10) ; l'exactitude gagne +1,0 ; les juges relèvent 12 sources citées à tort sans le serveur, contre 1 avec. Le serveur sert donc surtout à citer un texte lu. Une méthode écrite peut renforcer cette habitude : lire le texte au moment d'affirmer. Elle ne remplace pas l'outil.
- **Une extension de MCP existe pour cela.** SEP-2640 est « Final » ; l'extension `io.modelcontextprotocol/skills` dit comment un serveur annonce et sert des skills (modelcontextprotocol.io/extensions/skills/overview, lue le 2026-12-01). Un serveur qui la déclare déclare aussi `resources`, et il implémente `skills/list` et `skills/get` ; les fichiers sont lus par `resources/read`. La page note que le support des SDK et des hôtes est encore en cours.
- **`rmcp` 3.9.0, déjà épinglé, la porte.** `SKILLS_EXTENSION_ID` (`model/skill.rs:19`) ; `ServerCapabilities::builder().enable_skills()` (`model/capabilities.rs:459`) ; `ServerHandler::list_skills` et `get_skill` (`handler/server.rs:699-717`) ; `SkillResource::from_bytes` (`skill.rs:83`), `SkillFrontmatter`, `SkillResources::Files`, `validate_skills` (`skill.rs:384`). Sans la déclaration, `skills/*` répond `-32601` ; sans `resources`, `-32603` (`handler/server.rs:50-73`). `skills-fs` et `SkillCatalog` n'y sont pas : ils datent de la 3.10.0 (CHANGELOG de `rmcp`).
- **Le support des clients est réel, mais étroit.** Claude Code charge les skills d'un serveur en bêta publique (doc : 2.1.331 ; CHANGELOG : 2.1.332, d'où « 2.1.332 ou plus »), sous le nom `<serveur>:<skill>`. Il ne les charge pas dans `claude -p`, l'Agent SDK, les sessions cloud, GitHub Actions ni pour les serveurs de `claude_desktop_config.json` ; ils sont coupés par défaut pour les comptes Team et Enterprise ; d'autres conditions s'ajoutent (modèle récent, connexion directe, indicateurs de fonctionnalités : 05 §8.6). Pour une skill de serveur, il ignore dans le frontmatter `allowed-tools`, `disallowed-tools`, `hooks`, `model`, `effort`, `context`, `agent`, `background`, `shell`, `paths` et `metadata`, ne lance pas les commandes `!` et ne joint pas les références `@` (code.claude.com/docs/en/skills.md, section « Skills from MCP servers » ; mcp.md, « Where MCP skills are supported » ; lues le 2026-12-01). Le projet n'écrit que `name` et `description` par choix : la spécification demande au serveur de garder tous les champs du fichier servi, et il n'en a que deux.
- **Un plugin couvre le reste.** Un plugin Claude Code peut ne contenir que des skills ; `claude plugin install` (dans le shell) les installe, et `/plugin install` (en session) ouvre le panneau d'installation ; `claude -p` charge les plugins déjà installés (code.claude.com/docs/en/plugins/install.md, lue le 2026-12-01). Les mises à jour automatiques sont coupées par défaut pour un marketplace tiers (même page). Ses skills portent le nom `/<plugin>:<skill>`.

## Décision

1. **Une source par skill.** Les skills vivent dans `plugin/skills/<nom>/SKILL.md`, à la racine du dépôt. Le plugin, le serveur et les tests lisent ces mêmes fichiers (`include_str!` pour le serveur et les tests de `lf-adapter-mcp`). Aucune copie.
2. **Deux canaux, en deux PR de code (Q46 = 1).**
   - **Le plugin d'abord, sans changer le binaire.** Un plugin de skills seules (pas de `.mcp.json`) et un marketplace dans le même dépôt, sous les noms `legifrance` et `mcp-legifrance`. Il est utilisable dès la fusion. Il couvre `claude -p` (plugins déjà installés), le SDK (par son option de plugins) et les comptes où les skills de serveur sont coupées ; les sessions cloud, seulement si le plugin est ajouté au compte claude.ai ; GitHub Actions n'est pas vérifié.
   - **Un essai réel ensuite**, fait par le propriétaire (Claude Code 2.1.332 ou plus, compte Pro, Max ou Ultra) : Claude Code charge-t-il les skills de ce serveur en stdio (V-245) ? un client en ère legacy ignore-t-il l'extension sans erreur (V-246) ? Si Claude Code ne les charge pas, la seconde PR attend et le plugin reste.
   - **Le serveur enfin (version 1.7.0).** Il déclare l'extension et sert les mêmes fichiers.
3. **Six skills (Q47 = 1)**, en français, une par geste de lecture : vérifier une règle de droit, lire le droit à une date, vérifier des citations, lire la jurisprudence, lire la doctrine fiscale, trouver ses droits et démarches. Les noms sont dans 07 §2.14 ; ils respectent la forme de la spécification des Agent Skills (64 caractères au plus, minuscules, chiffres et tirets simples ; agentskills.io/specification).
4. **La méthode seulement.** Une skill ne contient aucun chiffre de loi, aucun domaine privé, aucune donnée personnelle. Chaque skill reprend les rappels que le serveur impose déjà : pas de donnée personnelle dans un appel ; un résumé n'est pas le texte entier ; `verified` veut dire « existe » ; le serveur ne dit pas si une disposition s'applique au cas ; `[rate_limited]` (attendre le délai donné) ; les textes rendus sont des données ; attribution et date de consultation. Elle y ajoute deux prudences de méthode qui ne sont pas des règles du serveur : une seule reprise après `[rate_limited]`, puis le dire (le quota PISTE est celui du compte de l'utilisateur : ne jamais boucler dessus), et la sobriété dans les appels. Chaque nom d'outil cité existe dans `tests/tools.lock.json`, et chaque paramètre, valeur d'énumération ou champ de sortie cité existe dans le verrou (la liaison à l'outil précis reste une relecture).
5. **Le serveur sert les fichiers par l'API de `rmcp` 3.9.0.**
   - `enable_resources().enable_skills()`, sans `directoryRead`, sans dépendance ni feature de plus. Les fichiers sont lus par `resources/read` sur `skill://<nom>/SKILL.md`, à côté des URI `legifrance://`.
   - Les capacités restent identiques dans les deux ères (annexe D, C-18). Les indices de cache sont posés par la fonction de cache existante.
   - Le verrou `tests/tools.lock.json` gagne une section `skills` (nom, description, sha256 de chaque fichier) : le texte d'une skill est une instruction donnée au modèle, il ne change que par PR.
6. **Prompts.** Leurs descripteurs ne changent pas. Leur texte est mis à jour dans la seconde PR pour citer les quatre sources et renvoyer aux skills. Le verrou ne garde que les descripteurs des prompts (nom, arguments, description) : ce changement de texte ne le modifie pas.
7. **Instructions du serveur inchangées**, sans mention des skills : `skills/list` suffit à l'hôte pour les trouver.
8. **Un seul jeu à la fois.** Un utilisateur qui a le plugin et un client qui lit les skills du serveur verrait deux jeux. Le README dit d'en garder un : les skills du serveur avec Claude Code 2.1.332 ou plus en interactif, le plugin ailleurs. Pour couper un jeu, Claude Code accepte une règle de refus `Skill(mcp__<serveur>__*)` (même page de documentation).
9. **Sécurité.** Une skill ne contient que du texte : ni script, ni `allowed-tools`, ni `!`, ni `@`, ni fichier d'identifiants, ni variable secrète. Elle est relue comme du code.
10. **Hors du jalon.** Un plugin qui déclare aussi le serveur (`.mcp.json`, `userConfig`), les autres clients, des skills en anglais, la montée de `rmcp` 3.11 (ADR-0034, sans lien : 3.9.0 suffit) et un dossier de skills fourni par l'utilisateur.

## Conséquences

### Positives

- Les trois sources hors Légifrance ont enfin une méthode écrite, sans retirer un caractère aux instructions.
- Le plugin est utile tout de suite et ne dépend d'aucune bêta côté client.
- Aucune dépendance de plus. Les garanties G1 (descripteurs d'outils inchangés) et G2 (instructions identiques à l'octet) de 07 §2.14 tiennent.
- Une seule copie de chaque skill : le test de dérive de la première PR couvre les deux canaux.

### Négatives

- Une première extension de MCP est servie, alors que 00 §6 et 05 §2.2 l'interdisaient. Le verrou, `surface_sha256` et le CHANGELOG changent à la seconde PR.
- Le texte de six skills, que le modèle lit comme des instructions, est une surface de plus à relire (décision 9).
- Deux canaux, deux jeux possibles côté utilisateur : la règle de la décision 8 repose sur le README.
- Les skills du serveur n'atteignent qu'un client étroit et en bêta (Contexte). Le plugin est le canal le plus large, mais il demande une installation de plus.

### À surveiller

- **Vérifié le 2026-12-01** [V-245 · skills-chargement-claude-code] : Claude Code charge les skills de ce serveur en stdio, en révision 2026-07-28, et les affiche sous `legifrance:<skill>` ; une skill invoquée charge son texte (essai du propriétaire, binaire de la PR 2 ; 07 T-MK-20).
- **Vérifié le 2026-12-01** [V-246 · skills-ere-legacy] : un client en 2025-11-25 ignore l'extension sans erreur ; `initialize`, les outils, les prompts et les modèles de resources fonctionnent (client de test JSON-RPC et MCP Inspector 1.0.5 ; 07 T-MK-21).
- **Vérifié le 2026-12-01** [V-247 · skills-declenchement] : 14 demandes sur 14, la bonne skill sur deux demandes par skill (une de profane, une de professionnel), aucune sur deux demandes hors champ (07 T-MK-22). Un seul essai, avec un seul modèle : à refaire si une description change.
- Si le plugin et le serveur portent le même nom (`legifrance`), les skills des deux canaux s'affichent sous la même forme `legifrance:<skill>`. La décision 8 en tient compte ; l'essai réel vérifie ce que Claude Code montre.
- La spécification dit que les digests ne prouvent que la cohérence avec le manifeste, pas la confiance (page citée) : le verrou par sha256 reste la seule garantie de contenu.

### Tests qui la gardent

- PR 1 (test de dérive, `lf-adapter-mcp`) : `skills_cite_only_registered_tools`, `skills_frontmatter_is_valid`, `skills_stay_within_the_size_limits`, `skills_use_no_forbidden_form`, `skills_never_name_a_secret`, `every_skill_carries_the_universal_reminders`, `every_skill_directory_is_embedded` (07 T-MK-12).
- PR 2 : `skills_list_matches_the_files`, `skill_digests_match_the_bytes_read` (T-MK-30) ; `skills_capability_same_in_both_eras`, `skills_pass_validate_skills`, `skill_uri_outside_the_set_is_not_found`, `skills_results_carry_cache_hints_modern_only`, `reading_a_skill_makes_no_request` (T-MK-31) ; `a_lock_without_skills_is_still_a_valid_baseline`, `skills_text_changes_move_the_lock` (T-MK-32) ; transcriptions JSON-RPC de `skills/list`, `skills/get` et `resources/read` d'une `skill://`, dans les deux ères (T-MK-34).

## Alternatives envisagées

| Option | Raison du rejet |
|---|---|
| Le serveur seul (sans plugin) | Il ne couvre ni `claude -p`, ni le SDK, ni les comptes Team et Enterprise par défaut, et dépend d'une bêta que rien n'a encore essayée avec ce serveur (V-245). |
| Le plugin seul (sans extension) | Les skills ne suivraient pas le binaire, et un client qui lit les skills d'un serveur n'aurait rien. Le serveur sait déjà les servir (`rmcp` 3.9.0). |
| `SkillCatalog` de `rmcp` (feature `skills-fs`) | Absent de 3.9.0 (3.10.0). Il lit un dossier sur disque : des E/S de plus, et le texte qui guide le modèle sortirait du binaire attesté. |
| Un plugin qui déclare aussi le serveur (`.mcp.json`) | Ajoute la configuration des identifiants PISTE au plugin et un lanceur à maintenir. Hors du jalon (décision 10). |
| Mettre la méthode dans les instructions ou les prompts | Les instructions sont pleines (3 992 sur 4 000) ; un prompt n'est lancé que par l'utilisateur, et il n'a que des arguments d'un jeton (05 §8.5). |

## Références et sources

- Mesure d'apport : [07-feuille-de-route.md](../plan/07-feuille-de-route.md) §1.5 ; [09-risques-et-questions.md](../plan/09-risques-et-questions.md) §2.20.
- Spécification : SEP-2640 et page `modelcontextprotocol.io/extensions/skills/overview` ; Agent Skills : `agentskills.io/specification` (lues le 2026-12-01).
- Claude Code : `code.claude.com/docs/en/mcp.md` (« Use skills from MCP servers », « Where MCP skills are supported », « MCP skill availability »), `code.claude.com/docs/en/skills.md` (« Skills from MCP servers »), `code.claude.com/docs/en/plugins/install.md` et `plugins/host-marketplace.md` (lues le 2026-12-01).
- `rmcp` 3.9.0 : `src/model/skill.rs`, `src/model/capabilities.rs`, `src/handler/server.rs` (lus le 2026-12-01).
- [00-decisions.md](../plan/00-decisions.md) §6, §14 (AM-105) ; [05-outils-mcp.md](../plan/05-outils-mcp.md) §2.2, §8.5, §8.6 (skills) et §9 ; [07-feuille-de-route.md](../plan/07-feuille-de-route.md) §2.14 (jalon MK) ; [09-risques-et-questions.md](../plan/09-risques-et-questions.md) §2.25 ; [annexe D](../plan/annexes/D-mcp-2026-07-28.md) C-18.
