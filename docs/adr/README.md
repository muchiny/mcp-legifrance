# Décisions d'architecture (ADR) — `mcp-legifrance`

> Index et mode d'emploi des *Architecture Decision Records* du projet `mcp-legifrance`. Il s'agit de la réécriture en Rust, en architecture hexagonale, du serveur MCP Python « fr-eli-mcp » (API Légifrance via PISTE). Les ADR s'adressent à des développeurs, humains ou agents, qui n'ont pas eu accès aux échanges qui ont mené aux décisions.

## 1. Rôle des ADR

- [00-decisions.md](../plan/00-decisions.md) est **normatif** (révision 2 du 2026-10-15, amendements AM-01 à AM-43 journalisés en 00 §14, avec les corrections du contrôle final du 2026-10-16, puis la réconciliation avec le livré du 2026-10-16 : décisions C1 à C7, 00 §11.1 et §14). Il fixe ce qui est décidé : noms, crates, ports, outils, erreurs, protocole, jalons M0 à M9, questions Q1 à Q17 (00 §13 ; contexte, options et réponses : 09 §3). Un ADR dit **pourquoi** : le contexte sourcé, les options écartées et le prix à payer. Il ne contredit jamais 00. Si une source semble justifier un autre choix, l'ADR applique la décision et signale l'écart (section « À surveiller » ou « Alternatives »).
- Les documents du plan ([02-architecture.md](../plan/02-architecture.md) à [09-risques-et-questions.md](../plan/09-risques-et-questions.md), annexes A à D) détaillent la mise en œuvre et renvoient aux ADR par leur numéro (`ADR-00NN`).
- Un ADR est **requis** (06 §13.2, [06-qualite.md](../plan/06-qualite.md)) pour :
  - toute modification d'une décision de 00 ;
  - toute nouvelle dépendance structurante : SDK, TLS, base de données, crate de validation de jetons en M8 ;
  - tout changement de protocole servi ;
  - tout changement de posture de sécurité : mode d'audit, empreinte salée, mode HTTP partagé.

## 2. Cycle de vie

```mermaid
stateDiagram-v2
    state "Proposé" as Propose
    state "Accepté" as Accepte
    state "Rejeté" as Rejete
    state "Déprécié" as Deprecie
    state "Remplacé par ADR-NNNN" as Remplace
    [*] --> Propose
    Propose --> Accepte: revue humaine, questions liées tranchées ou proposition par défaut adoptée
    Propose --> Rejete: alternative retenue
    Accepte --> Deprecie: décision devenue sans objet
    Accepte --> Remplace: nouvel ADR qui le remplace
```

| Statut | Sens | Règle |
|---|---|---|
| **Proposé** | décision rédigée dont le contenu attend encore une condition (question Q, spike, mesure) qui le complétera | peut encore être modifié sur le fond ; le code qui l'applique peut exister derrière une configuration par défaut prudente |
| **Accepté** | décision en vigueur, éventuellement sur la proposition adoptée par défaut d'une question encore à confirmer | doit être accepté **avant** la fusion du code qui l'applique ; n'est plus modifié sur le fond : on le remplace |
| **Déprécié** | décision sans objet (fonction retirée) | reste dans l'index |
| **Remplacé par ADR-NNNN** | une décision plus récente le remplace | lien dans les deux sens |
| Rejeté | proposition abandonnée | conservé pour mémoire |

Corrections admises sur un ADR accepté : coquilles, liens, ajout d'une référence. Tout le reste passe par un nouvel ADR. Dans la même PR, on coche la case « Décision de 00 ou d'un ADR modifiée ? » du modèle de PR (06 §13.1) et on met à jour 00-decisions.md.

Exception datée : lors de la réconciliation du 2026-10-16 (décisions C1 à C7), les ADR 0003, 0004, 0008, 0009, 0011, 0012, 0015 et 0016 ont été amendés en place (jalons, échéance du spike, MSRV, commentaire de code, contrat de citation, etc. ; amendements de forme ou d'alignement sur le M0-M1 livré), les ADR 0009 et 0011 portant en plus une note datée en tête (les amendements des autres ADR figurent dans leur corps, sans note de tête ; 0015 et 0016 n'ont en tête que leur note de renumérotation), parce que le plan complet fusionné devait être aligné sur le M0-M1 livré et qu'aucun code n'appliquait encore ces décisions amendées. À partir de cette date, la règle ci-dessus s'applique de nouveau sans exception.

**Questions adoptées par défaut.** Chaque question ouverte parmi Q1 à Q17 porte une proposition adoptée par défaut, appliquée dans 00 et dans le plan jusqu'à la réponse de l'utilisateur (00 §13) ; Q1 (nom `mcp-legifrance`) et Q2 (Apache-2.0) sont décidées depuis le 2026-10-16. Un ADR peut être accepté sur cette proposition : la question reste « à confirmer » et figure au §5. Une réponse conforme est consignée dans 09 §3 et ajoutée à l'ADR comme référence (correction admise) ; une réponse contraire produit un nouvel ADR qui remplace l'ancien (09 §3). De même, un spike ou une mesure qui invalide un ADR accepté produit un nouvel ADR (par exemple le repli `Parameters<T>` d'ADR-0008). Un ADR reste « Proposé » quand une partie de son contenu n'est pas encore écrite : choix TLS d'ADR-0013, défaut et mesures d'ADR-0014.

**Révision du 2026-10-15.** Avant l'ouverture de M0, aucun code n'appliquait ces ADR. La revue du plan les a donc alignés en place sur 00 révision 2, au lieu de les remplacer. Chaque ADR modifié porte, sous son en-tête, une ligne « Révisé le 2026-10-15 (revue) : … » qui résume les changements et cite les amendements. Les alignements du contrôle final du 2026-10-16 (00 §14, sans nouvel amendement) sont ajoutés à la fin de cette même ligne, après « contrôle final du 2026-10-16 : ». Depuis la réconciliation du 2026-10-16 (exception ci-dessus), la règle s'applique sans exception.

## 3. Conventions

- Fichier `docs/adr/NNNN-titre-en-kebab-case.md`, numéro sur 4 chiffres. Les ADR 0001 et 0002 ont été livrés avec M0 ; ce plan crée les ADR 0003 à 0016 (0015 et 0016 sont les ex-0001 et ex-0002 du plan, renumérotés le 2026-10-16) ; la numérotation continue à **0019** (0017 : réessais sans `backon`, plan 2c ; 0018 : dépendances de la fin du projet ; 0019 : `DilaCorpus`, M9), puis 0020 à 0024 (correctifs 1.0.1 à 1.1.1) 0026 (montée de `rmcp`), 0027 (montée de `tantivy` et marque de version de l'index), 0028 (BOFiP, port `TaxDoctrine`), 0029 (BOFiP, précisions après la mesure du jeu), 0030 (BOFiP, texte lu dans le champ HTML), 0031 et 0032 (BOFiP, recherche en mots exacts, articles cités) 0033 (Service-Public, port `PublicGuidance`), 0035 (Judilibre, port `JudicialOpenData` ; 0034 est réservé, voir plus bas), 0036 (Judilibre, recherche élargie et lecture des parties), 0037 (skills de base), 0038 (Service-Public, liens loi dans les deux sens), 0039 (force des sources, champ `authority` et quatre skills enrichies), 0040 (calcul des délais, `fr_compute_deadline` et skill `calculer-un-delai`), 0041 (surface Journal officiel `JORF`), 0042 (BOFiP historique et citations `BOI-…`/annexes CGI) et 0043 (droit européen : EUR-Lex, CJUE, CEDH), et un numéro n'est **jamais** réutilisé (06 §13.2).
- Langue : français ; identifiants techniques tels quels.
- Longueur : 40 à 120 lignes. Un ADR est court ; le détail est dans le plan, vers lequel il renvoie.
- Sources : chaque fait non trivial est sourcé, par exemple (recherche 03 §4), (référence `citations.py:309`), (fixture `consult_juri_cetat.json`) ou une URL. Les défauts de la référence sont cités `D-01…D-47` ([recherche 02](../recherche/02-defauts.md)), les points de parité `P-xxx` et les écarts `E-xx` ([recherche 01](../recherche/01-parite.md)).
- Ce qui n'est pas vérifié est marqué **NON VÉRIFIÉ** et suivi d'une étiquette `[V-xx · étiquette]`. Les étiquettes sont reprises dans le registre V-xx de [09-risques-et-questions.md](../plan/09-risques-et-questions.md). Un ADR emploie l'étiquette de référence, jamais un alias (09 §2.1, index §2.19) ; le marqueur prend la forme finale de 09 §2.19.
- Les versions de crates citées (par exemple moka 0.12.16, fs4 1.1, chrono-tz 0.10.4) sont des **versions de référence** relevées les 2026-10-15 et 2026-10-16, pas des planchers : `[workspace.dependencies]` écrit l'exigence au niveau mineur, sauf `rmcp` et `rmcp-macros`, épinglés exactement (`"=3.5.1"` à l'origine, `"=3.9.0"` depuis ADR-0026), et le verrou retient la plus haute version éligible à la règle d'âge (00 §2).
- Tout extrait de code Rust est « non compilé, à valider au jalon qui l'implémente ».

## 4. Modèle

```markdown
# ADR-00NN — Titre court à l'infinitif ou nominal

- **Statut** : Proposé | Accepté | Déprécié | Remplacé par ADR-NNNN
- **Date** : AAAA-MM-JJ
- **Jalons concernés** : M…
- **Questions liées** : Q… (préciser « adoptée par défaut, à confirmer » tant que l'utilisateur n'a pas répondu)
- Révisé le AAAA-MM-JJ (motif) : … (une ligne par révision de fond d'un ADR proposé, ou pour la révision du 2026-10-15 décrite au §2)

## Contexte
Faits sourcés (D-xx, P-xxx, E-xx, rapports de recherche, URL), contraintes, ce qui n'est pas vérifié.

## Décision
Ce qui est décidé, sous forme de règles vérifiables ; renvoi à 00-decisions.md et au document du plan qui détaille.

## Conséquences
### Positives
### Négatives
### À surveiller
Points NON VÉRIFIÉS [V-xx · étiquette], mesures à faire, conditions de révision.
### Tests qui la gardent

## Alternatives envisagées
| Option | Raison du rejet |

## Références et sources
Documents du plan, rapports de recherche, référence Python, URL.
```

## 5. Index

Toutes les questions de la colonne « Questions » sont adoptées par défaut et restent à confirmer, sauf Q1 et Q2 (décidées le 2026-10-16) et Q16 (décidée le 2026-10-15) (00 §13, 09 §3) ; « Révisé » renvoie à la révision du 2026-10-15 (§2).

| ADR | Titre | Statut | Jalons | Questions | Documents principaux |
|---|---|---|---|---|---|
| [ADR-0001](0001-architecture-hexagonale.md) | Architecture hexagonale en workspace de crates | **Remplacé par ADR-0016** | M0 (livré) | — | [02-architecture](../plan/02-architecture.md) |
| [ADR-0002](0002-portes-qualite.md) | Tests unitaires, couverture et mutation au maximum | Accepté | M0, tous | — | [00-decisions](../plan/00-decisions.md) §10, [06-qualite](../plan/06-qualite.md) |
| [ADR-0003](0003-mcp-2026-07-28-dual-era-rmcp.md) | MCP 2026-07-28 en dual-era avec `rmcp =3.5.1` | Accepté (révisé ; épinglage `=3.9.0` depuis ADR-0026) | spike rmcp, M4, M7, M8 | Q4, Q7, Q8, Q14 | [annexe D](../plan/annexes/D-mcp-2026-07-28.md), [05-outils-mcp](../plan/05-outils-mcp.md) |
| [ADR-0004](0004-piste-puis-dila.md) | PISTE d'abord, DILA ensuite derrière le même port | Accepté (révisé) | M2, M9 | Q3, Q6, Q15 | [04-adapter-piste](../plan/04-adapter-piste.md), [annexe C](../plan/annexes/C-api-legifrance.md) |
| [ADR-0005](0005-pas-de-configuration-distante.md) | Aucune configuration distante ni télémétrie | Accepté (révisé) | M2, M4 | — | [02-architecture](../plan/02-architecture.md) §8.2, [08-distribution](../plan/08-distribution.md) §1.4 |
| [ADR-0006](0006-sortie-compacte-retour-progressif.md) | Sortie compacte via `structuredContent` et retour progressif | Accepté (révisé) | M4, M5 | Q11 | [05-outils-mcp](../plan/05-outils-mcp.md) §1, §6 |
| [ADR-0007](0007-cache-memoire-port.md) | Cache mémoire au niveau du port | Accepté (révisé) | M3, M9 | — | [02-architecture](../plan/02-architecture.md) §7.2 |
| [ADR-0008](0008-audit-decorateur-strict.md) | Audit obligatoire en décorateur, strict par défaut | Accepté (révisé) | M3, M4, M7 | Q9 | [02-architecture](../plan/02-architecture.md) §7.1, [06-qualite](../plan/06-qualite.md) §11 |
| [ADR-0009](0009-contrat-de-citation-v2.md) | Contrat de citation v2 et corrections typographiques (implémentation : tête de M2) | Accepté (révisé) | M2 (tête), M4, M6 | Q12, Q16, Q17 | [03-domaine](../plan/03-domaine.md) §5 |
| [ADR-0010](0010-erreurs-in-band.md) | Erreurs métier in-band `[code]` | Accepté (révisé) | M2, M3, M4 | — | [02-architecture](../plan/02-architecture.md) §9, [05-outils-mcp](../plan/05-outils-mcp.md) §7 |
| [ADR-0011](0011-dates-chrono-paris.md) | Dates : `CivilDate` dans le domaine, chrono hors domaine, Europe/Paris, sentinelles (amendé 2026-10-16) | Accepté (révisé) | M1 (livré), M2, M3 | — | [03-domaine](../plan/03-domaine.md) §6, [04-adapter-piste](../plan/04-adapter-piste.md) §6.3 |
| [ADR-0012](0012-ports-async-rpitit.md) | Ports en async natif (RPITIT) et génériques | Accepté (révisé) | spike rmcp, M3, M9 | — | [02-architecture](../plan/02-architecture.md) §5, §7.1, §10 |
| [ADR-0013](0013-distribution.md) | Distribution : cargo-dist, MCPB, OCI, signature | **Proposé** (révisé ; Q5, Q13, décision TLS provisoire A (plan 2c), matrice à déclencher ; Q1 décidée le 2026-10-16) | M2, M4, transverse dès v0.1.0, v1.0.0 | Q1 (décidée), Q2 (décidée), Q5, Q13, Q15 | [08-distribution](../plan/08-distribution.md) |
| [ADR-0014](0014-recherche-mode-pagination.md) | Recherche : mode par défaut et pagination | **Proposé** (révisé ; Q10 avant le verrou de M4, mesures M5) | M2, M3, M4, M5 | Q10 | [05-outils-mcp](../plan/05-outils-mcp.md) §5.1, [04-adapter-piste](../plan/04-adapter-piste.md) §6 |
| [ADR-0015](0015-reecriture-en-rust.md) | Réécriture en Rust (ex-0001 du plan) | Accepté (révisé) | M0 → M9 | Q1 (décidée), Q2 (décidée), Q6 | [01-existant](../plan/01-existant.md), [A-parite](../plan/annexes/A-parite.md) |
| [ADR-0016](0016-hexagonal-workspace.md) | Architecture hexagonale en workspace multi-crates (ex-0002 du plan ; remplace ADR-0001) | Accepté (révisé) | M0 (livré), M3 | Q1 (décidée), Q13 | [02-architecture](../plan/02-architecture.md) |
| [ADR-0017](0017-reessais-sans-backon.md) | Réessais sans backon : boucle maison | **Proposé** (accepté à la fusion de la PR du plan 2c) | M2 | — | [00-decisions](../plan/00-decisions.md) §8, [04-adapter-piste](../plan/04-adapter-piste.md) §5.2 |
| [ADR-0018](0018-dependances-fin-de-projet.md) | Dépendances de la fin du projet : déclarées en une fois, par la vague 0 | **Proposé** (accepté à la fusion de la PR unique du plan fin-du-projet) | M3 à M9 | — | [00-decisions](../plan/00-decisions.md) §2, §11.1, [02-architecture](../plan/02-architecture.md) §3.0.1, §4.3 |
| [ADR-0019](0019-dilacorpus-hors-ligne.md) | `DilaCorpus` : le port `LegalCorpus` hors ligne, sur un index tantivy des dumps LEGI | **Proposé** (accepté à la fusion de la PR unique du plan fin-du-projet) | M9 | Q6 | [00-decisions](../plan/00-decisions.md) §5, [02-architecture](../plan/02-architecture.md) §8.5, [ADR-0004](0004-piste-puis-dila.md) |
| [ADR-0020](0020-extrait-strict.md) | Règle d'extrait stricte pour `fr_verify_citations` | Accepté | 1.0.1 | Q5 | [00-decisions](../plan/00-decisions.md) §7, §14 (AM-67), [B-citations](../plan/annexes/B-citations.md) §7.9 |
| [ADR-0021](0021-nettoyages-de-schema-correctifs.md) | Nettoyages de schéma classés en correctif par le verrou des descripteurs | Accepté | 1.0.1 | A14 (plan de correction) | [05-outils-mcp](../plan/05-outils-mcp.md) §9.5, [00-decisions](../plan/00-decisions.md) §14 (AM-71) |
| [ADR-0022](0022-dispositif-cnil-et-seuil-de-similarite.md) | Règle de dispositif de la CNIL et seuil de similarité de `fr_diff_article` | Accepté (2026-11-02, fusion de la PR #63) | 1.1.0 | D-09, D-06 (plan de correction) | [03-domaine](../plan/03-domaine.md) §7.9, [05-outils-mcp](../plan/05-outils-mcp.md) §5.12, [00-decisions](../plan/00-decisions.md) §14 (AM-74, AM-75) |
| [ADR-0023](0023-article-entier-et-plafond-tools-list.md) | Article entier jusqu'à 2 000 caractères en mode résumé et plafond de `tools/list` de la 1.1.0 | Accepté (2026-11-02, fusion de la PR #63 ; recalcul du plafond confirmé par le propriétaire à l'acceptation du plan 1.1.1) | 1.1.0 | Q20 (décidée : B), Q27 (décidée : A) | [03-domaine](../plan/03-domaine.md) §7.9, [05-outils-mcp](../plan/05-outils-mcp.md) §5.3, §6.6, [00-decisions](../plan/00-decisions.md) §14 (AM-63, AM-72, AM-73) |
| [ADR-0024](0024-correctifs-1-1-1.md) | Correctifs de la 1.1.1 et rejeu de non-régression en production | **Accepté** (AM-88 le 2026-11-03, AM-78 à AM-87 le 2026-11-04) | 1.1.1 | Q3 | [00-decisions](../plan/00-decisions.md) §10, §14 (AM-88) |
| [ADR-0026](0026-montee-de-rmcp-3-9-0.md) | Montée de rmcp à 3.9.0 (correctif de sécurité ; révise l'épinglage d'ADR-0003) | **Accepté** (2026-11-11) | 1.1.1 | — | [00-decisions](../plan/00-decisions.md) §2, §6, §14 (AM-90), [annexe D](../plan/annexes/D-mcp-2026-07-28.md) §9 |
| [ADR-0027](0027-montee-de-tantivy-0-27-0.md) | Montée de tantivy à 0.27.0 et marque de version de l'index DILA (refus d'un index d'un autre analyseur) | **Accepté** (2026-11-11) | M9, 1.2.0 (non publiée ; livrée par la 1.3.0, AM-96) | — | [00-decisions](../plan/00-decisions.md) §2, §5, §14 (AM-91), [ADR-0019](0019-dilacorpus-hors-ligne.md), [02-architecture](../plan/02-architecture.md) §8.5 |
| [ADR-0028](0028-bofip-doctrine-fiscale.md) | BOFiP : la doctrine fiscale derrière un port distinct (`TaxDoctrine`), lue en direct sur le jeu ouvert de la DGFiP | **Accepté** (2026-11-15, fusion de la PR #83 ; Q28 à Q31 décidées le 2026-11-15 : A ; révisé en partie par ADR-0029 et ADR-0030) | 1.3.0 | Q28, Q29, Q30, Q31 | [00-decisions](../plan/00-decisions.md) §1, §2, §3, §7, §14 (AM-92), [ADR-0004](0004-piste-puis-dila.md) décision 7, [09-risques-et-questions](../plan/09-risques-et-questions.md) §2.22 |
| [ADR-0029](0029-bofip-precisions-apres-mesure.md) | BOFiP : précisions et corrections d'ADR-0028 après la mesure du jeu entier (départage par `publication_id`, filtre `kind`, quota du jour, `LF_BOFIP` en échec fermé, couverture, instructions à 3 700 caractères) | **Accepté** (2026-11-15, fusion de la PR #84 ; Q32 à Q34 décidées le 2026-11-15 : A ; décision 3 révisée par ADR-0031) | MB, 1.3.0 | Q32, Q33, Q34 | [00-decisions](../plan/00-decisions.md) §1, §2, §3, §6, §7, §14 (AM-93), [ADR-0028](0028-bofip-doctrine-fiscale.md), [ADR-0006](0006-sortie-compacte-retour-progressif.md) décision 7, [05-outils-mcp](../plan/05-outils-mcp.md) §5.14, §5.15, [07-feuille-de-route](../plan/07-feuille-de-route.md) §2.11 |
| [ADR-0030](0030-bofip-texte-lu-dans-le-html.md) | BOFiP : le texte des publications lu dans le champ HTML du jeu (`contenu_html`), par le lecteur HTML du domaine ; le texte brut en secours | **Accepté** (2026-11-15, fusion de la PR #87 ; Q35 décidée le 2026-11-15 : A ; révise la décision 4 d'ADR-0028 ; précisé avec le code, PR #88) | MB, 1.3.1 | Q35 | [00-decisions](../plan/00-decisions.md) §2, §14 (AM-97), [ADR-0028](0028-bofip-doctrine-fiscale.md) décisions 4 et 5, [ADR-0029](0029-bofip-precisions-apres-mesure.md) décision 4, [03-domaine](../plan/03-domaine.md) §7.2, §7.4, [07-feuille-de-route](../plan/07-feuille-de-route.md) §2.11 |
| [ADR-0031](0031-bofip-recherche-mots-exacts.md) | BOFiP : la recherche demande les mots exacts (`contenu like`) ; la recherche approchée du portail en secours, quand aucune publication ne porte tous les mots | **Accepté** (2026-11-16, fusion de la PR #90 ; Q36 décidée le 2026-11-16 : A ; révise la décision 3 d'ADR-0029 ; précisé avec le code, PR #91) | MB, correctif après la 1.3.1, soit la 1.3.2 | Q36 | [00-decisions](../plan/00-decisions.md) §2, §14 (AM-98), [ADR-0029](0029-bofip-precisions-apres-mesure.md) décisions 3 et 7, [05-outils-mcp](../plan/05-outils-mcp.md) §5.14, [07-feuille-de-route](../plan/07-feuille-de-route.md) §2.11, [09-risques-et-questions](../plan/09-risques-et-questions.md) §2.22 (V-227) |
| [ADR-0032](0032-bofip-articles-cites.md) | BOFiP : la lecture d'une publication liste les articles de code qu'elle cite (`cited_articles`) et dit comment les vérifier ; la vérification reste à l'appelant | **Accepté** (2026-11-16, fusion de la PR #94 ; Q37 décidée le 2026-11-16 : 1 ; complète la décision 6 d'ADR-0028 ; précisé avec le code, PR #95) | MB, ajout après la 1.3.2, soit la 1.4.0 | Q37 | [00-decisions](../plan/00-decisions.md) §7, §14 (AM-99), [ADR-0028](0028-bofip-doctrine-fiscale.md) décision 6, [05-outils-mcp](../plan/05-outils-mcp.md) §5.9, §5.12, §5.15, [07-feuille-de-route](../plan/07-feuille-de-route.md) §2.11, [09-risques-et-questions](../plan/09-risques-et-questions.md) §2.22 (V-228) |
| [ADR-0033](0033-service-public-fiches-pratiques.md) | Service-Public : les fiches pratiques derrière un port distinct (`PublicGuidance`), lues dans l'archive du jour gardée en mémoire, cherchées sur leurs titres et résumés sans que rien ne quitte la machine ; de la fiche vers la loi par `legal_references` | **Accepté** (2026-11-24, fusion de la PR #103 ; Q38 à Q40 décidées le 2026-11-23 : A ; Q38 révisée en B le 2026-11-24) | MS, version mineure après la 1.4.1 : 1.5.0 | Q38, Q39, Q40 | [00-decisions](../plan/00-decisions.md) §1, §2, §3, §6, §7, §11, §14 (AM-100), [ADR-0004](0004-piste-puis-dila.md) décision 7, [ADR-0028](0028-bofip-doctrine-fiscale.md), [09-risques-et-questions](../plan/09-risques-et-questions.md) §2.23 |
| [ADR-0035](0035-judilibre-jurisprudence-judiciaire.md) | Judilibre : la jurisprudence judiciaire en open data derrière un port distinct (`JudicialOpenData`), lue par l'adapter PISTE avec le même jeton et le même débit ; mentions des CGU à chaque décision, aucun outil qui permette d'étudier un juge | **Accepté** (2026-11-27, fusion de la PR #116 ; Q42 à Q45 décidées le 2026-11-27 : A) | MJ, version mineure après la 1.5.0 : 1.6.0 | Q42, Q43, Q44, Q45 | [00-decisions](../plan/00-decisions.md) §1, §2, §3, §6, §7, §8, §11, §14 (AM-103), [ADR-0004](0004-piste-puis-dila.md) décision 7, [ADR-0033](0033-service-public-fiches-pratiques.md), [09-risques-et-questions](../plan/09-risques-et-questions.md) §2.24, [annexe C](../plan/annexes/C-api-legifrance.md) §6 |
| [ADR-0036](0036-judilibre-recherche-elargie-et-lecture-des-parties.md) | Judilibre : une recherche `all` ou `exact` élargie par l'API faute de résultat (`relaxed`) est rendue vide, avec une note ; une partie demandée se lit en texte, et un début de texte le dit | **Accepté** (2026-11-29, fusion de la PR #123 ; choix du propriétaire du même jour : A pour V-243 et V-244) | MJ, correctif après la 1.6.1 : 1.6.2 | — | [00-decisions](../plan/00-decisions.md) §2, §14 (AM-104), [ADR-0035](0035-judilibre-jurisprudence-judiciaire.md) décisions 4 et 5, [05-outils-mcp](../plan/05-outils-mcp.md) §5.0.2, §5.18, §5.19, [09-risques-et-questions](../plan/09-risques-et-questions.md) §2.24 |
| [ADR-0037](0037-skills-de-base.md) | Skills de base : six méthodes de lecture écrites une fois dans `plugin/skills/`, livrées par un plugin Claude Code puis servies par le serveur (extension `io.modelcontextprotocol/skills`, `rmcp` 3.9.0) ; instructions et descripteurs d'outils inchangés | **Accepté** (2026-12-01, fusion de la PR #127 ; Q46 et Q47 décidées le même jour : 1) | MK, version mineure après la 1.6.2 : 1.7.0 | Q46, Q47 | [00-decisions](../plan/00-decisions.md) §6, §14 (AM-105), [ADR-0026](0026-montee-de-rmcp-3-9-0.md), [05-outils-mcp](../plan/05-outils-mcp.md) §2.2, §8.5, §9, [07-feuille-de-route](../plan/07-feuille-de-route.md) §2.14, [09-risques-et-questions](../plan/09-risques-et-questions.md) §2.25, [annexe D](../plan/annexes/D-mcp-2026-07-28.md) C-18 |
| [ADR-0038](0038-service-public-liens-loi.md) | Service-Public : relier les fiches aux articles de loi dans les deux sens (`complement`, `cited_articles`, plages `code_first`, index inverse paresseux 100 % local), sans appel à PISTE | **Accepté** (2026-12-02, fusion de la PR #131 ; précisé le 2026-12-02, PR 1 ML : V-259 à V-261 et V-263 levées, **B1 confirmée**) | ML, version mineure visée : 1.8.0 (regroupable avec MA) | Q54, Q55, Q56, Q57 | [00-decisions](../plan/00-decisions.md) §0, §6, §7, §11, §14 (AM-106), [ADR-0032](0032-bofip-articles-cites.md), [ADR-0033](0033-service-public-fiches-pratiques.md), [05-outils-mcp](../plan/05-outils-mcp.md) §5.16, §5.17, §9.5, [07-feuille-de-route](../plan/07-feuille-de-route.md) §2.18, [09-risques-et-questions](../plan/09-risques-et-questions.md) §2.27 |
| [ADR-0039](0039-force-des-sources.md) | Force des sources : champ optionnel conservateur `authority` sur les neuf `fr_get_*` (sous-énumérations par outil, omission si ambigu, `ordinance` distincte), notes harmonisées et quatre skills existantes enrichies ; instructions serveur inchangées | **Accepté** (2026-12-02, fusion de la PR #131 ; précisé le 2026-12-03 : V-271, V-272, V-274 et V-275 levées sur fixtures/code/budgets, BOFiP `kind: "news"` omis ; Q61 = C, Q62 = omission + `ordinance`, Q63 = enrichir les 4 skills) | MA, version mineure visée : 1.8.0 (groupée avec ML) | Q61, Q62, Q63 | [00-decisions](../plan/00-decisions.md) §0, §6, §7, §11, §14 (AM-107), [ADR-0037](0037-skills-de-base.md), [05-outils-mcp](../plan/05-outils-mcp.md) §5, §6.6, §8.5, §9.5, [07-feuille-de-route](../plan/07-feuille-de-route.md) §2.19, [09-risques-et-questions](../plan/09-risques-et-questions.md) §2.28 |
| [ADR-0040](0040-calcul-des-delais.md) | Calcul des délais : outil calendrier déterministe pur `fr_compute_deadline` dans `lf-domain` (zéro durée légale en dur, 5 modes, 9 `territory`, horloge par `Clock`, `openWorldHint: false`) et septième skill `calculer-un-delai` ; compression ciblée d'`INSTRUCTIONS_V03` à `3 977 / 4 000` caractères | **Accepté** (2026-12-03 ; Q58 = C, Q59 = métropole + `territory`, Q60 = Oui dès la v1 ; V-266 à V-269 levées et arbitrages A1–A5 + `openWorldHint: false` validés le 2026-12-03) | MT, version mineure visée : 1.9.0 | Q58, Q59, Q60 | [00-decisions](../plan/00-decisions.md) §0, §6, §7, §11, §14 (AM-108), [ADR-0011](0011-dates-chrono-paris.md), [ADR-0037](0037-skills-de-base.md), [05-outils-mcp](../plan/05-outils-mcp.md) §4.2, §5, §6.6, §8.6, §9.5, [07-feuille-de-route](../plan/07-feuille-de-route.md) §2.20, [09-risques-et-questions](../plan/09-risques-et-questions.md) §2.29 |
| [ADR-0041](0041-surface-jorf.md) | Surface Journal officiel (`JORF`) : 9ᵉ valeur `Fond::Jorf` (`fr_search`, `fr_search_all`), lecture d'un `JORFTEXT` via `fr_get_act` (`/consult/jorf`), résolution sans version consolidée, garde `inap`/`dereferenced` et levée de `FR-007` (0 nouvel outil ; révise AM-65) | **Proposé** (2026-12-07 ; Q67 et Q68 décidées le 2026-12-07 ; accepté à la fusion de cette PR de documents) | MJO, version mineure visée : 1.10.0 | Q67, Q68 | [00-decisions](../plan/00-decisions.md) §0, §4, §7, §8, §11, §14 (AM-65, AM-109), [annexe C](../plan/annexes/C-api-legifrance.md), [07-feuille-de-route](../plan/07-feuille-de-route.md) §2.21, [09-risques-et-questions](../plan/09-risques-et-questions.md) §2.30 |
| [ADR-0042](0042-bofip-historique-et-citations.md) | BOFiP historique et citations : paramètre `version_date?` sur `fr_get_bofip` via `bofip.impots.gouv.fr` (0 requête sans `version_date`), reconnaissance `BOI-…` dans `fr_resolve`/`fr_verify_citations`, annexes CGI longues, `art. 757 b`, `N° de pourvoi :` et dates à tirets (0 nouvel outil ; révise ADR-0028 décisions 4 et 11) | **Proposé** (2026-12-07 ; Q67 et Q69 décidées le 2026-12-07 ; accepté à la fusion de cette PR de documents) | MBH, version mineure visée : 1.11.0 | Q31, Q67, Q69 | [00-decisions](../plan/00-decisions.md) §0–§4, §7, §11, §14 (AM-85, AM-92, AM-110), [ADR-0028](0028-bofip-doctrine-fiscale.md), [07-feuille-de-route](../plan/07-feuille-de-route.md) §2.22, [08-distribution](../plan/08-distribution.md) §1.4, [09-risques-et-questions](../plan/09-risques-et-questions.md) §2.31 |
| [ADR-0043](0043-droit-europeen-eurlex-cjue-cedh.md) | Droit européen (`EUR-Lex`, `CJUE`, `CEDH`) : port `EuropeanLaw`, crate `lf-adapter-eu` (CELLAR `publications.europa.eu` + HUDOC `hudoc.echr.coe.int`, 0 compte, 0 nouvelle crate), deux outils unifiés `fr_search_eu` et `fr_get_eu`, variable `LF_EU_LAW` et mise à jour de `FR-009` | **Proposé** (2026-12-07 ; Q67 et Q70 décidées le 2026-12-07 ; accepté à la fusion de cette PR de documents) | MEU, version mineure visée : 1.12.0 | Q67, Q70 | [00-decisions](../plan/00-decisions.md) §0–§4, §6, §7, §11, §14 (AM-111), [ADR-0004](0004-piste-puis-dila.md), [ADR-0039](0039-force-des-sources.md), [07-feuille-de-route](../plan/07-feuille-de-route.md) §2.23, [08-distribution](../plan/08-distribution.md) §1.4, §4.3, [09-risques-et-questions](../plan/09-risques-et-questions.md) §2.32 |

Prochain numéro libre : **0044**. **0034 est réservé** par la montée de `rmcp` à 3.11 (branche locale `build/deps-2026-11-26`, non commitée le 2026-11-27) : ne pas l'utiliser. **0025 est réservé** (et AM-89 aussi, côté 00 §14) par la branche locale `docs/debit-rejeux-1.1.2` (rejeux de production accélérés, prévus « en 1.1.2 » avant que la 1.2.0 ne suive la 1.1.1 : numéro à revoir), non fusionnée : ne pas l'utiliser. Un numéro n'est jamais réutilisé : les ex-0001 et ex-0002 du plan ont été renumérotés 0015 et 0016 parce que 0001 et 0002 étaient déjà livrés.

Conditions d'acceptation des ADR proposés :

- [ ] **ADR-0013** : réponse à Q5 (proposition par défaut : Azure Artifact Signing si éligible, sinon SSL.com eSigner ; compte Apple Developer pour `codesign` et `notarytool` ; bundle MCPB unique), avant v0.1.0 ; réponse à Q13 (proposition par défaut : `cargo install --git` en v0.x, sans crates.io ; la publication crates.io n'est pas tranchée avant M5, C6), avant v0.1.0 ; Q1 est décidée le 2026-10-16 (nom `mcp-legifrance`) ; résultat du spike TLS (aws-lc ou ring) provisoirement consigné dans l'ADR (§7, plan 2c) ; définitif après la matrice.
- [ ] **ADR-0017** : acceptation à la fusion de la PR du plan 2c.
- [ ] **ADR-0018** : acceptation à la fusion de la PR unique du plan fin-du-projet.
- [x] **ADR-0027** : accepté à la fusion de la PR #80 (2026-11-11) ; version 1.2.0 (numéro décidé par le propriétaire le 2026-11-13). La 1.2.0 n'a pas été publiée : la 1.3.0 la reprend (AM-96, 2026-11-15).
- [x] **ADR-0028** : accepté à la fusion de la PR #83 (2026-11-15), avec AM-92 et les textes de 00 §1, §2, §3 et §7 ; Q28 à Q31 décidées par le propriétaire le 2026-11-15 (A pour chacune) ; V-221, V-222 et V-224 levées, V-219, V-223 et V-225 partielles (09 §2.20).
- [x] **ADR-0029** : accepté à la fusion de la PR #84 (2026-11-15), avec AM-93 et les textes de 00 §1, §2, §3, §6 et §7 ; Q32 à Q34 décidées par le propriétaire le 2026-11-15 (A pour chacune) ; code livré au jalon MB (branche `feat/bofip`) ; V-223 levée avec réserve ; V-225 levée le 2026-11-15 (article L. 80 A du livre des procédures fiscales relu dans Légifrance, phrase gardée ; 09 §2.20).
- [x] **ADR-0030** : accepté à la fusion de la PR #87 (2026-11-15), avec AM-97 et le texte de 00 §2 ; Q35 décidée par le propriétaire le 2026-11-15 (A) ; code et précisions des décisions 3 à 5 dans la PR #88, après la mesure du jeu entier avec le code de la branche (T-MB-54) ; version 1.3.1 (numéro décidé par le propriétaire le 2026-11-15) ; V-226 ouverte, non bloquante (09 §2.22).
- [x] **ADR-0031** : accepté à la fusion de la PR #90 (2026-11-16), avec AM-98 et le texte de 00 §2 ; Q36 décidée par le propriétaire le 2026-11-16 (A) ; V-227 ouverte, non bloquante, suivie par deux tests en direct (09 §2.22) ; code et précisions dans la PR #91, fusionnée le 2026-11-16, après la mesure avec le binaire de la branche (T-MB-63) ; version 1.3.2 (numéro décidé par le propriétaire le 2026-11-16).
- [x] **ADR-0032** : accepté à la fusion de la PR #94 (2026-11-16), avec AM-99 et le texte de 00 §7 ; Q37 décidée par le propriétaire le 2026-11-16 (1) ; V-228 ouverte, non bloquante (09 §2.22) ; code et précisions dans la PR #95, fusionnée le 2026-11-17, après la mesure avec le code de la branche (T-MB-71) ; version 1.4.0 (numéro décidé par le propriétaire le 2026-11-17).
- [x] **ADR-0033** : accepté à la fusion de la PR #103 (2026-11-24), avec AM-100 et les textes de 00 §1, §2, §3, §6, §7 et §11 ; Q38 à Q40 décidées par le propriétaire le 2026-11-23 (A pour chacune), Q38 révisée en B le 2026-11-24 après la mesure de T-MS-03 ; Q41 décidée le 2026-11-24 (chemin dans le site, AM-101) ; code et précisions dans la PR #105, fusionnée le 2026-11-25 ; V-229 confirmée (T-MS-46 : 18 sur 20) ; V-230 et V-232 lues le 2026-11-23 et consignées avec leurs réserves (T-MS-04, 09 §2.23).
- [x] **ADR-0035** : accepté à la fusion de la PR #116 (2026-11-27), avec AM-103 et les textes de 00 §1, §2, §3, §6, §7, §8 et §11 ; Q42 à Q45 décidées par le propriétaire le 2026-11-27 (A pour chacune) ; V-182, V-183, V-237 et V-238 levées par les sondes du 2026-11-27 (production, lancées par le propriétaire), V-181 par la lecture des CGU ; code dans la PR #117, fusionnée le 2026-11-28 (version 1.6.0) ; V-241 levée le 2026-11-28 (PR #119, version 1.6.1), V-242 le même jour par la relecture des CGU ; V-240 consignée le 2026-11-29 par la mesure d'apport, qui ouvre V-243 et V-244 ; V-236, V-239, V-243 et V-244 ouvertes (09 §2.24).
- [x] **ADR-0036** : accepté à la fusion de la PR #123 (2026-11-29), avec AM-104 et les textes de 00 §2, 05 §5.18 et §5.19 ; choix du propriétaire du 2026-11-29 : A pour V-243 et V-244, toutes deux levées par la PR (V-243 après une recherche du propriétaire en production) ; en 1.6.2.
- [x] **ADR-0037** : accepté à la fusion de sa PR de documents (#127, 2026-12-01), avec AM-105 et les textes de 00 §6 et de 05 §2.2 ; Q46 et Q47 décidées par le propriétaire le 2026-12-01 (1 pour chacune) ; V-245, V-246 et V-247 ouvertes (09 §2.25), V-245 et V-246 levées par l'essai réel entre les deux PR de code ; version 1.7.0 à la seconde PR. PR 1 (#128) et PR 2 (#129) fusionnées le 2026-12-01 ; V-245, V-246 et V-247 levées le même jour (09 §2.20).
- [x] **ADR-0038** : accepté à la fusion de la PR #131 (2026-12-02), avec AM-106 ; Q54 à Q57 décidées par le propriétaire le 2026-12-01 (B, B1, Oui, bornes et plage simple) ; V-259, V-260, V-261 et V-263 levées le 2026-12-02 (PR 1 ML : variante **B1 confirmée**, `tools_list_bytes = 58 163 / 59 000` o, 0 car. dans `INSTRUCTIONS_V03`, plafonds figés) ; V-262 et V-265 non bloquantes, V-264 sans objet sous Q54 = B (09 §2.27) ; version mineure visée 1.8.0.
- [x] **ADR-0039** : accepté à la fusion de la PR #131 (2026-12-02), avec AM-107 ; Q61 à Q63 décidées par le propriétaire le 2026-12-01 (Option C, omission + `ordinance`, enrichir les 4 skills existantes) ; V-271, V-272, V-274 et V-275 levées le 2026-12-03 sur fixtures/code/budgets (omission stricte sur BOFiP `kind: "news"`, plafond AM-63 à `61 400` o sur `59 603` o mesurés ; textes externes notés `NON VÉRIFIÉ VERBATIM`), V-273 consignée (09 §2.28) ; version mineure 1.8.0 (groupée avec ML).
- [x] **ADR-0040** : accepté le 2026-12-03 (PR `docs/mt-verifications`, avec AM-108 ; Q58 à Q60 décidées le 2026-12-01 ; V-266 à V-269 levées et arbitrages A1–A5 + `openWorldHint: false` validés le 2026-12-03 ; V-270 en recette ; version mineure visée `1.9.0`).
- [ ] **ADR-0041** : acceptation à la fusion de la PR de documents (`docs/plan-trois-sources`, avec AM-109 ; Q67 et Q68 décidées le 2026-12-07) ; V-280 à V-284 à lever avant le code de `MJO` (version mineure visée `1.10.0`).
- [ ] **ADR-0042** : acceptation à la fusion de la PR de documents (`docs/plan-trois-sources`, avec AM-110 ; Q67 et Q69 décidées le 2026-12-07) ; V-285, V-286, V-288 et V-289 à lever avant le code de `MBH` (version mineure visée `1.11.0`).
- [ ] **ADR-0043** : acceptation à la fusion de la PR de documents (`docs/plan-trois-sources`, avec AM-111 ; Q67 et Q70 décidées le 2026-12-07) ; V-290 à V-293 à lever avant le code de `MEU` (version mineure visée `1.12.0`).
- [ ] **ADR-0019** : acceptation à la fusion de la PR unique du plan fin-du-projet ; Q6 (réseau de construction de l'index) et V-189 (licence par fonds) restent à confirmer.
- [x] **ADR-0022** : acceptation à la fusion de la PR 2 de la 1.1.0, #63, le 2026-11-02 (AM-74 et AM-75 avec lui) ; le seuil de similarité reste provisoire côté amendements (condition de réexamen dans l'ADR).
- [x] **ADR-0023** : acceptation à la fusion de la PR 2 de la 1.1.0, #63, le 2026-11-02 (AM-72 et AM-73 avec lui) ; le propriétaire a confirmé à l'acceptation du plan 1.1.1 (2026-11-02) le recalcul du plafond de `tools/list` (36 500 octets, règle d'AM-63 appliquée à la mesure de 35 424 octets).
- [ ] **ADR-0014** : réponse à Q10 (proposition par défaut : `any` jusqu'à V-79, puis `all` si V-79 confirme la sémantique et un rappel acceptable sur les 9 scénarios de la référence), consignée avant le verrou des descripteurs de M4 ; mesures de M5 sur la pagination profonde (V-83) et sur `typePagination` en page 2 (V-82), **réussies en sandbox le 2026-10-29** (06 §5.4) : reste la réponse à Q10, V-79 n'étant que partielle.

Questions et vérifications à confirmer des ADR acceptés (une réponse contraire produit un nouvel ADR, §2) :

- [ ] **ADR-0015** : Q6 (réseau de construction) ; Q1 et Q2 sont décidées le 2026-10-16.
- [ ] **ADR-0016** : Q13 (canal `cargo install`), avant v0.1.0, la publication des crates étant réexaminée à v1.0.0 ; Q1 (paquet `mcp-legifrance`) est décidée le 2026-10-16.
- [ ] **ADR-0003** : spikes V-28 et V-29 avant la conception des ports de M3 ; Q7 et Q14 avant M4 ; Q8 en M4 (listes) et M7 (resources) ; V-34 et V-35 en M4 ; Q4 avant M8.
- [ ] **ADR-0004** : Q3 (sandbox avant M2, production avant v0.1.0) ; Q15 avant v0.1.0 ; Q6 (DILA) avant M9.
- [ ] **ADR-0006** : Q11 (V-53), avant v0.1.0.
- [ ] **ADR-0008** : Q9 avant M3 ; spike V-28 (`JsonObject`) avant la conception des ports de M3.
- [ ] **ADR-0009** : Q12 en M2, avant T-M2-10 (génération des golden) ; Q17 (V-140, V-141, V-142) en M2.

## 6. Dépendances entre décisions

```mermaid
graph LR
    A15[0015 Rust] --> A16[0016 hexagonal]
    A01[0001 hexagonale livré] -. remplacé par .-> A16
    A02[0002 portes qualité]
    A16 --> A12[0012 RPITIT]
    A16 --> A7[0007 cache]
    A16 --> A8[0008 audit]
    A15 --> A3[0003 MCP dual-era]
    A3 --> A6[0006 sortie compacte]
    A3 --> A10[0010 erreurs in-band]
    A6 --> A14[0014 recherche]
    A6 --> A9[0009 citation v2]
    A12 --> A4[0004 PISTE puis DILA]
    A4 --> A19[0019 DilaCorpus]
    A4 --> A28[0028 BOFiP]
    A28 --> A29[0029 BOFiP, mesures]
    A29 --> A30[0030 BOFiP, texte HTML]
    A4 --> A33[0033 Service-Public]
    A28 -. même forme .-> A33
    A4 --> A35[0035 Judilibre]
    A35 --> A36[0036 Judilibre, recherche élargie et parties]
    A26[0026 rmcp 3.9.0] --> A37[0037 skills de base]
    A33 -. même forme .-> A35
    A11[0011 dates] --> A7
    A5[0005 pas de config distante] --> A13[0013 distribution]
    A8 --> A10
    A33 --> A38[0038 Service-Public liens loi]
    A32[0032 BOFiP articles cités] -. même discipline .-> A38
    A37 --> A39[0039 force des sources]
    A38 -. synergie .-> A39
    A11 --> A40[0040 calcul des délais]
    A37 --> A40
    A4 --> A41[0041 surface JORF]
    A39 -. autorité .-> A41
    A28 --> A42[0042 BOFiP historique & citations]
    A30 --> A42
    A4 --> A43[0043 droit européen UE/CEDH]
    A39 -. autorité .-> A43
```

## 7. Sources

- [00-decisions.md](../plan/00-decisions.md) (normatif, révision 2), §0 à §14 (le §10 Qualité fonde l'ADR-0002 ; ancien §9 du brouillon livré).
- [06-qualite.md](../plan/06-qualite.md) §13.1 (modèle de PR, revue renforcée) et §13.2 (gabarit, numérotation, règle « accepté avant la fusion »).
- [02-architecture.md](../plan/02-architecture.md) §13 (décisions, alternatives écartées et renvois aux ADR) et §13.1 (divergences entre sources).
- [09-risques-et-questions.md](../plan/09-risques-et-questions.md) (registres R-xx, V-xx dont les étiquettes des ADR, questions Q1 à Q17 et leurs réponses au §3).
- Rapports de recherche : [README](../recherche/README.md) et rapports 01 à 09.
- Michael Nygard, « Documenting Architecture Decisions » (2011) : https://cognitect.com/blog/2011/11/15/documenting-architecture-decisions — origine du format.
