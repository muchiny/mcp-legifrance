# ADR-0025 — Rejeux de production plus rapides à partir de la 1.1.2

- **Statut** : **Proposé**. Le propriétaire l'accepte et le fusionne lui-même, avant le premier appel d'un pilote (précondition : étude de débit, §6b). La lecture d'AM-88 retenue au point 2 de la décision est une **lecture proposée** : le propriétaire a demandé de tout préparer le 2026-11-06 (« fais tout »), il ne l'a pas arbitrée ; elle est à trancher à l'acceptation (questions ouvertes, fin de l'ADR).
- **Date** : 2026-11-06
- **Jalons concernés** : version 1.1.2 et suivantes (rejeux de non-régression en production)
- **Questions liées** : Q3 (politique des tests live et des fixtures, 00 §10)
- Amendements : AM-89 (00 §14, `00-decisions.md`). Sources hors dépôt : étude `/var/tmp/lf-111/etude-debit/etude-debit.md` (sections 2 à 7), règle de travail `.claude/rules/piste-quotas.md`.
- **Remplace** : rien. **Complète** [ADR-0024](0024-correctifs-1-1-1.md) (AM-88), dont la dérogation tombe à la publication de la 1.1.1 (point 5 de sa décision « Dérogation de rejeu de production »).

## Contexte

**La dérogation actuelle.** AM-88 (ADR-0024) autorise le rejeu de non-régression en production pour la 1.1.1 seulement : 1 requête par seconde cumulée, un seul serveur actif, lanceur `legifrance-run`. Elle tombe à la publication de la 1.1.1. Sans nouvel ADR, tout rejeu de la 1.1.2, même à 1 req/s, retombe sous Q3 (« sondes en lecture seule, ≤ 1 requête/s », 00 §10), qui ne couvre pas un rejeu de plusieurs milliers d'appels.

**Ce que coûte un rejeu.** Un rejeu de niveau 3 (2 252 appels, quatre lectures de base par appel, puis les relectures) dure aujourd'hui 17 à 20 heures. Les durées prévues au plan de la 1.1.1 (2 à 3 h) sont périmées ; l'estimation du harnais est de 15,3 h pour 2 092 appels (étude §2). Où part le temps, sur la passe de base du pilote 3 (7 025 s pour 1 343 lectures, 5,23 s par lecture) : le binaire 29 % (dont le limiteur à 1 req/s, environ 0,66 s par lecture), les pauses de 2,0 s 48 % (entre bords et après chaque requête perdue), l'exécution des requêtes perdues (« burns », `parity_burn_p` = 0,5, 680 burns pour 1 343 lectures) 20 %. Les relectures ajoutent 0,51 fois la passe de base avec la règle 2a ; 72 % de leur coût rejoue des préfixes de session. Le débit n'est donc pas le levier principal (étude §3 et §5) : pause de 2,0 à 1,0 s, 25 % de la passe de base ; burn à 0, 40 % ; débit de 1 à 2 req/s, 16 % (2,0 h sur 12,6 h).

**Les quotas réels.** Le propriétaire les a lus dans la console PISTE le 2026-11-06 (Applications, l'application, Actions, « View quotas »). Chaque opération de l'API Légifrance (`searchUsingPOST`, `getArticleUsingPOST`, `displayJuriUsingPOST`, `listLODAUsingPOST`, `pingUsingGET`…) porte les mêmes quatre limites : 40 req/s, 20 req/s, 500 000 req/jour et 1 000 000 req/jour. La plus basse s'applique : **20 req/s et 500 000 req/jour**. Scope OAuth `openid` partout. Restent inconnus : la portée (par opération ou pour toute l'application), le quota du point qui délivre les jetons OAuth (absent de la liste) et l'application lue (production ou bac à sable). On raisonne donc comme si les limites valaient pour toute l'application, jetons compris, et comme si le quota était partagé avec l'usage ordinaire du MCP par le propriétaire. Contre ces quotas, 1 req/s est 5 % de la limite par seconde, et 86 400 requêtes par jour au plus (17 % du quota du jour) ; le rejeu de niveau 3 actuel en fait environ 40 000 à 55 000 (étude §2 : ce qui a été mesuré en 17 à 20 h de rejeu réel ; le modèle à relectures de 0,51 fois la passe de base, plus bas, donne environ 28 800 requêtes hors jetons, voir Conséquences). Pour le budget du jour, on garde la fourchette haute.

**Ce qui reste un vrai risque.** Pas le quota, mais le bruit de Légifrance : PISTE répond depuis plusieurs répliques prises presque en alternance, et les seuils du harnais (`tau.json`, borne de bruit de 8 %, `total_rel_tol`) sont calibrés à 1 req/s et 2,0 s de pause. Le bruit mesuré est de 15/327 = 4,6 % (Wilson 95 % : 2,8 à 7,4 %). Aucune donnée ne descend sous 2 s d'écart ni ne dépasse 1 req/s : tout ce qui est plus rapide est une extrapolation, à prouver par un pilote. Les analyses hors ligne ne montrent aucun effet des burns ni de l'écart de temps, sans pouvoir exclure un petit effet (jusqu'à environ 9 points pour la parité). Un pilote A/A ne mesure en outre que les fausses alertes, pas les faux négatifs (un rythme plus rapide qui masquerait une vraie régression).

## Décision

### 1. Portée

Les rejeux de non-régression en production **de la 1.1.2 et des versions suivantes** peuvent appeler l'API PISTE de production, en lecture seule, aux conditions ci-dessous : rejeu de base, pilote A/A/A, mesures de borne de type T11, porte 0 de chaque vague, rejeu complet final et relectures. Les pilotes P1, P2 et P3 du point 4 en font partie. La dérogation d'AM-88 reste en vigueur, inchangée, pour la 1.1.1 jusqu'à sa publication. Q3 reste inchangée pour les sondes de release (≤ 1 requête/s) et pour tout le reste (sandbox par défaut, production jamais en CI) ; l'exception des rejeux est ajoutée à Q3 par AM-89.

Hors portée, donc non autorisé par cet ADR : toute expérience ad hoc en production hors des usages ci-dessus, dont l'option « 60 lectures consécutives sans burn sur 6 appels » de l'étude (§6b, 720 lectures, environ 3 300 requêtes) et le lot de preuves A/A/B du point 6 (binaires de versions différentes, hors du A/A/A de §4) ; chacun exige l'accord écrit séparé du propriétaire.

### 2. Lecture d'AM-88 retenue

Lecture proposée (le propriétaire a demandé de tout préparer le 2026-11-06 ; elle n'a pas été arbitrée, l'étude §6b et §7 point 4 la laisse à son arbitrage), à trancher à l'acceptation :

- **Un plafond instantané par processus**, pas une moyenne : la règle d'AM-88 (« 1 requête par seconde cumulée ») devient « le limiteur de chaque processus est réglé à `LF_PISTE_RPS` ≤ 2, `LF_PISTE_BURST` = 1, `LF_PISTE_CONCURRENCY` = 1 » ; le débit moyen estimé n'est pas une limite (C1 est à 0,85 req/s hors jetons et 1,00 avec).
- **Un seul processus serveur actif à la fois**, jamais deux rejeux en même temps, jamais de parallélisme (il brouillerait l'ordre ABBA et la parité des répliques). Un serveur de rejeu et un processus jetable (burn) ne tournent jamais en même temps non plus.
- **Les demandes de jeton OAuth comptent dans le budget du jour** (environ 5 000 par rejeu au réglage courant : chaque requête jetable lance un processus qui demande son jeton). Elles ne passent pas par le limiteur ; leur quota propre est inconnu, on n'augmente donc pas le nombre de processus sans besoin.
- **Limites absolues**, quelle que soit la lecture : 5 req/s cumulées au plus pour tout travail automatique, tous processus confondus (`.claude/rules/piste-quotas.md`, règle 1) ; budget du jour : avant un travail long, estimer appels × lectures × 2,13 requêtes par appel d'outil, plus un jeton par processus ; **s'arrêter et demander au propriétaire au-delà de 250 000 requêtes par jour** (la moitié du quota, pour laisser de la marge à l'usage ordinaire). Aucune montée de débit ne se décide sans le propriétaire : le quota ne l'autorise pas de lui-même.

### 3. Lanceurs

- `legifrance-run` reste **inchangé** : c'est la référence à 1 req/s (valeurs en dur `LF_PISTE_RPS=1`, `BURST=1`, `CONCURRENCY=1`), utilisée pour la 1.1.1 et pour le pilote P1.
- Un nouveau lanceur `legifrance-run-fast`, hors dépôt comme le premier, porte `LF_PISTE_RPS` ≤ 2, `BURST=1`, `CONCURRENCY=1` et ne diffère du premier que par cette ligne. Relu par le propriétaire **et** par l'agent `security-auditor` avant installation ; son sha256 est consigné au manifeste. Il n'est utilisé qu'à partir de P2 et jamais avec une valeur supérieure à 2.
- Le lancement reste manuel, sur la machine du mainteneur, jamais en CI ; aucun secret en argument, dans le dépôt, une fixture ou un journal ; sorties hors dépôt (`/var/tmp/lf-nr/`, 0700) ; les réponses rejouées ne deviennent pas des fixtures (ADR-0024, points 3 et 4).

### 4. Pilotes par étages : un seul changement à la fois

Chaque étage est validé par un pilote **en production** avant d'être utilisé pour un rejeu, et le suivant ne commence qu'après le succès du précédent. Le propriétaire a fixé l'ordre :

| Étage | Changement | Réglages | Durée estimée du rejeu complet (relectures à 0,51) |
|---|---|---|---|
| **P1** | `pause_s` 2,0 → 1,0 s, débit inchangé | limiteur 1 req/s, `parity_burn_p` 0,5, `legifrance-run` | 14,2 h au lieu de 19,0 h (étude, réglage C1) |
| **P2** | débit cumulé 1 → 2 req/s, avec `pause_s` 0,5 s | limiteur 2 req/s, `legifrance-run-fast`, `parity_burn_p` 0,5 | environ 8,9 h (étude §7 point 3 : extrapolation de C2, 11,8 h, à 2 req/s ; ce réglage n'est pas tabulé dans l'étude, ni C2 à 1 req/s ni S2 à pause 1,0 s ne le sont) |
| **P3** | `parity_burn_p` 0,5 → 0,25, puis → 0 | deux pilotes distincts, réglages de P2 conservés | à mesurer (étude : de 9,5 à 7,1 h pour C3 et C4, qui sont des bornes à 1 req/s et surestiment donc les réglages de P2 conservés) |

Le passage à `parity_burn_p` = 0 est en outre subordonné à une mesure des faux négatifs (point 6). P2 change à la fois le débit et la pause ; ce n'est pas un changement unique au sens de l'étude (une pause de 0,5 s à limiteur inchangé dépasse déjà 1 req/s en moyenne, d'où l'association). Ce choix est signalé aux questions ouvertes.

Pour chaque pilote :

- **Binaire et plan.** Binaire 1.1.0 sur tous les bords (A/A/A), ordre ABBA ou BAAB tiré par appel, comme aux pilotes précédents.
- **Échantillon.** Environ 600 appels, choisis par sessions entières, stratifiés par outil, graine fixée et notée au manifeste. Le harnais (hors dépôt) les tire avec `tools/sample-pilot.py` et les passe au mode pilote par `--ids-file` (le niveau 3 de `replay.py` refuse `--calls` et `--ids`). Le sur-échantillonnage de `fr_search`, `fr_resolve` et `fr_search_all`, où se trouve le bruit, avec pondération pour le taux global, est possible (`--boost`) mais désactivé par défaut. La graine, le boost et le nombre minimal de sessions (`--min-sessions`) se fixent avec le propriétaire avant P1 (question ouverte 7).
- **Copie figée du harnais.** Une copie hors dépôt, avec seulement les réglages de l'étage modifiés (donc un nouveau haché `prereg.json`). Les seuils ne bougent pas (point 5).
- **Conditions.** Après la publication de la 1.1.1 et la fusion de cet ADR, jamais pendant un autre rejeu, dans une seule journée de Paris (un rejeu qui chevauche minuit mêle les réponses de deux jours), départ le matin à l'heure de Paris, au plus tard à 24 h moins la durée prévue.
- **Critères d'arrêt**, immédiats, sans reprise aux mêmes réglages :
  1. **le premier refus 429** (`[rate_limited]`). Le harnais ne fait pas cela par défaut (`rate_limited_hard_stop` = 10, 5 reprises) : la copie figée du pilote active `rate_limited_stop_first` (arrêt dur, code 75, au premier refus, sans attente ni reprise), que `tools/prepare-pilot.py` impose ; le mainteneur dit qui surveille. Le binaire a déjà réessayé trois fois avant de rendre l'erreur. On revient alors au propriétaire avec le quota relu ;
  2. **plus de 10 % de lectures de la passe de base avec une reprise `upstream_error`**, sur une fenêtre glissante de 200 lectures (référence : 1,8 % aux pilotes 2 et 3). Les relectures, bien plus touchées (16,8 à 40,5 %), sont exclues de ce seuil ;
  3. **bruit démontré supérieur à la référence** : borne basse de l'intervalle de Wilson à 95 % au-dessus de 4,6 % après 200 appels (15 appels bruyants ou plus), 400 appels (27 ou plus) ou 600 appels (38 ou plus). Trois regards sur une même série ne sont pas corrigés : l'arrêt à tort arrive dans environ 7,3 % des cas si le bruit est inchangé ;
  4. toute erreur de configuration ou arrêt dur du harnais (code 75).
- **Critères de succès**, tous obligatoires :
  1. bruit mesuré (définition du README du harnais, `classify.py --pilot`) : **borne haute de Wilson à 95 % ≤ 8 %** (borne dure du propriétaire), soit 34 appels bruyants au plus sur 600. Les cas de 35 à 37 ne sont ni un succès ni un arrêt : l'étage n'est pas validé et le propriétaire tranche ;
  2. **0 faux INATTENDU** (en A/A/A, tout INATTENDU est faux) ;
  3. **auto-test 6.10 vert** sur les lectures du pilote (`python3 -I selftest_inject.py --src <copie du pilote> --harness-dir .`) ;
  4. **0 refus 429** ;
  5. un `tau` mesuré plus bas que celui de `tau.json`, ou une hausse de `total_rel_tol`, fait échouer l'étage, sauf décision écrite du propriétaire (critère proposé par l'étude, à confirmer : question ouverte 9).
- **Ce que ces critères ne prouvent pas.** Un pilote réussi prouve « bruit < 8 % sur environ 600 appels », pas l'absence d'effet du rythme. À 600 appels sa puissance est de 0,18 si le bruit vrai est de 6,0 %, et de 0,61 s'il est de 8,0 % (étude §6b ; les appels d'une même session ne sont pas indépendants, l'intervalle de Wilson par appel est donc optimiste et ces puissances probablement surestimées) : il ne détecte qu'une hausse d'au moins 3 points. Aucun des critères ne mesure les faux négatifs.

### 5. Seuils : jamais réglés pour faire passer un pilote

`tau.json`, `total_rel_tol`, `hard_bound_variabilite` (8 %), les couvertures `b_cover_*` et `fisher_p_block` sont des décisions du propriétaire. Ni un pilote ni un rejeu ne les modifie ; toute baisse de `tau` ou hausse de `total_rel_tol` après un changement de rythme est refusée sans décision explicite et écrite du propriétaire (plan de la 1.1.1, section 6.7).

### 6. Faux négatifs avant de retirer les burns

Avant tout pilote P3 à `parity_burn_p` < 0,5 il faut un témoin positif réel : lire en A/B (1.1.0 contre 1.1.1 ou 1.0.1) un petit lot de preuves à écarts connus (niveau 1, `proof-fix`) au nouveau rythme, détecter 100 % des écarts attendus, et comparer la fréquence du drapeau `B_SUPPORT_ETROIT` à l'ancien et au nouveau rythme. Sa faisabilité n'est pas vérifiée à ce jour (la liste des binaires autorisés du lanceur ne contient peut-être pas la 1.0.1) ; ce lot est une expérience hors du §1 : il exige l'accord écrit séparé du propriétaire, avec périmètre, nombre de requêtes et liste de binaires (question ouverte 10). Sans cette mesure, P3 ne commence pas.

### 7. Données des pilotes

Chaque pilote est copié (dossier `raw/`, `pilot.json`, `manifest.json`) dans un dossier durable **hors dépôt, hors CI, en 0700**, après un balayage des secrets (invariant I7 du plan de la 1.1.1). Jamais en fixtures (ADR-0024, point 4). Les données de `/var/tmp/lf-nr` du pilote 3 ont été perdues ; ce point évite que cela recommence. Les caches de l'étude (`cache-*.pkl`, environ 3 Mo de réponses de production) sont supprimés une fois l'étude close.

### 8. Relectures moins chères (levier 5)

72 % du coût des relectures sert à rejouer des préfixes de session pour 34 lectures utiles seulement. Toute économie sur ce poste touche `replay.py`, fichier haché : elle n'entre que **derrière un drapeau, désactivé par défaut**, la règle 2a restant la règle des rejeux de référence. Le drapeau n'est activé dans un rejeu qu'après un pilote qui le valide aux mêmes critères d'arrêt et de succès qu'au point 4, un seul changement à la fois. `code-reviewer` relit le changement de `replay.py`.

## Conséquences

- Le rejeu complet de la 1.1.2 dure de 14 h environ (P1 réussi) à environ 9 h (P2 réussi, extrapolé) et jusqu'à 7 h (P3 réussi, borne à 1 req/s) au lieu de 17 à 20 h. Ces durées sont des bornes de modèle, pas des promesses : l'étude n'a jamais rejoué 2 252 appels bout à bout, et le ratio des relectures en A/B réel est inconnu (0,51 à 2,2 fois la passe de base). À 25 h et plus, un rejeu ne tient pas dans une journée de Paris.
- Si un pilote échoue ou s'arrête, on reste au dernier étage validé. Sans aucun étage validé, la 1.1.2 se rejoue avec le harnais, `pause_s` et `parity_burn_p` de la 1.1.1, sous cet ADR (même rythme que le rejeu de la 1.1.1).
- Le budget du jour reste très en dessous du quota : un rejeu complet fait environ 28 800 requêtes hors jetons (33 800 avec) selon le modèle à relectures de 0,51 (l'estimation de 40 000 à 55 000 du Contexte est celle du rejeu réel mesuré ; les deux restent très en dessous de 250 000) ; un pilote de 600 appels environ 9 000 en passe de base. À 2 req/s sans arrêt pendant 24 h on atteindrait 172 800 requêtes ; la règle des 250 000 par jour s'applique de toute façon.
- Les changements de fichiers de l'étage (`harness.toml`, `est_seconds_per_call` recalé sur la mesure du pilote, binaires 1.1.2 dans `allowed-binaries.sha256`, textes de durée du plan) se décident par le propriétaire avec le pilote correspondant ; ils sont hors dépôt ou dans un plan à venir, pas dans cet ADR.
- Le débit instantané réel entre deux processus n'est pas mesuré (aucun horodatage de requête n'existe) : avec une pause de 0,5 s, deux requêtes de deux processus voisins peuvent partir à moins d'une demi-seconde l'une de l'autre. Le plafond absolu de 5 req/s absorbe ce risque ; le premier 429 arrête tout.
- Une réponse du propriétaire différente aux questions ci-dessous (par exemple si l'application lue est le bac à sable) change les quotas retenus : elle produit un nouvel ADR (ADR README §2).

## Questions ouvertes pour le propriétaire

1. **Quelle application a été lue** dans la console PISTE le 2026-11-06 : production ou bac à sable ? Les limites (20 req/s, 500 000 req/jour) ne valent pour les rejeux que si c'est l'application de production. Les quotas peuvent différer d'un environnement à l'autre (étude, recherche 05 §3.3).
2. **Portée des quotas et jetons** : par opération ou pour toute l'application ? Quota du point qui délivre les jetons OAuth ? Cet ADR raisonne au plus prudent (toute l'application, jetons comptés) tant que ce n'est pas connu.
3. **Lecture d'AM-88** (point 2) : plafond instantané par processus, un processus à la fois, jetons comptés au budget du jour. Elle est proposée, non arbitrée (« fais tout » ne la tranche pas) ; confirmer ou corriger à l'acceptation.
4. **P2 en un ou deux pas** : l'ordre fixé associe débit 2 req/s et pause 0,5 s. L'étude recommande un seul changement à la fois (par exemple S2, 2 req/s à pause 1,0 s, puis la pause à 0,5 s). À trancher avant P2.
5. **Option « 60 lectures sans burn »** (étude §6b, hors usages d'AM-88 et du point 1) : la lancer ou non, et si oui, avant ou après un pilote (jamais pendant). Aucun accord n'est présumé.
6. **Cas de 35 à 37 appels bruyants sur 600** : ni succès ni arrêt ; l'ADR dit « non validé, le propriétaire tranche ». Fixer une règle à l'avance ou garder cette décision au cas par cas.
7. **Sélection des 600 appels** : la graine (112 par défaut), le sur-échantillonnage (`--boost`, défaut 1,0) et un nombre minimal de sessions (`--min-sessions` : la graine 112 ne donne que 29 sessions pour 600 appels, contre 76 sessions pour 314 appels au pilote n° 2, ce qui rend l'intervalle de Wilson optimiste) ; un bras témoin à 2,0 s le même jour (modification de `replay.py`, donc pilote de plus) ou deux blocs consécutifs dans un ordre tiré au hasard.
8. **Surveillance d'un pilote** : l'arrêt au premier 429 est automatique (`rate_limited_stop_first`), mais les arrêts 2 et 3 du point 4 (reprises `upstream_error`, bruit démontré supérieur) ne sont calculés qu'à la fin, par `tools/pilot-verdict.py`. Faut-il un garde externe qui lise `progress.jsonl` pendant le pilote, et qui surveille ses 4 heures ?
9. **Critère de succès n° 5** (aucun `tau` plus bas, `total_rel_tol` non relevée) : proposé par l'étude, « à confirmer par lui, non établi ici ». Porte-t-il sur `tau` seul ou aussi sur `total_rel_tol` ? Confirmer ou corriger.
10. **Lot de preuves A/A/B du point 6** : l'autoriser ou non en production, avec quel périmètre (nombre de requêtes) et quels binaires (la 1.0.1 est-elle sur la liste autorisée du lanceur ?), avant P3.


## Alternatives écartées

| Alternative | Raison |
|---|---|
| Garder AM-88 telle quelle (1 req/s, pause 2,0 s) pour la 1.1.2 | Fiable mais 17 à 20 h par rejeu, soit une journée entière sans marge ; les quotas lus montrent que 1 req/s n'est pas une limite de PISTE. Reste le repli si aucun étage n'est validé. |
| Plusieurs serveurs en parallèle | Brouille l'ordre ABBA et la parité des répliques, donc le bruit ; multiplie les jetons. Refusé. |
| Relever tout d'un coup (débit 5 req/s, sans pause, sans burn : scénario S5, environ 3,2 h) | Trois changements à la fois et hors de toute donnée : en cas de bruit ou de 429, on ne saurait pas lequel est en cause. Le plafond reste 5 req/s. |
| Modifier `legifrance-run` pour accepter `LF_PISTE_RPS` | Perd la référence à 1 req/s, prouvable ; un second lanceur la garde intacte. |
| Régler `tau` ou `total_rel_tol` pour faire passer un pilote bruité | Interdit par le plan de la 1.1.1 (6.7) : seuils décidés par le propriétaire. |
| Laisser Claude relever le débit dès que le quota le permet | Le quota réel n'autorise pas ; AM-88 est une règle du propriétaire, qu'il relève par cet ADR. |
