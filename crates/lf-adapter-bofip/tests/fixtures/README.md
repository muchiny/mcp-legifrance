# Réponses réelles du portail, enregistrées

Ces fichiers sont des réponses du jeu `bofip-vigueur`, enregistrées telles quelles (aucun octet
modifié) pour les tests de `lf-adapter-bofip`. Ils ne contiennent aucun secret : le portail est
ouvert, sans compte ni clé.

- Adresse : `https://data.economie.gouv.fr/api/explore/v2.1/catalog/datasets/bofip-vigueur/records` (réponses JSON) et `https://bofip.impots.gouv.fr/bofip/` (pages HTML historiques `site-*.html`, ADR-0042)
- Date de l'enregistrement : 2026-11-15 (JSON initiaux), 2026-11-16 (recherches mots exacts ADR-0031), 2026-12-08 (pages HTML `site-*.html` ADR-0042)
- Éditeur : Direction générale des finances publiques (DGFiP)
- Licence : Licence Ouverte 2.0 (Etalab). Mention : « Source : BOFiP-Impôts / DGFiP ».
- Débit de l'enregistrement : une requête par seconde. Quatorze requêtes le matin ; le soir, huit
  de plus pour les lectures, refaites avec le champ `contenu_html` (ADR-0030). Le 2026-11-16, deux
  recherches de plus, pour les mots exacts (ADR-0031).

Le portail change chaque semaine : ces fichiers sont une photographie du 2026-11-15 (du
2026-11-16 pour les deux recherches d'ADR-0031), pas l'état courant de la doctrine. Ne pas les
éditer à la main ; pour les refaire, rejouer les requêtes ci-dessous et mettre à jour les tailles. Le test `fixtures_are_listed_with_their_source` compare
cette liste (nom et taille en octets) au contenu du dossier.

## Fichiers

Recherche : `select=identifiant_juridique,titre,type,serie,debut_de_validite,permalien`. Lecture :
le même `select`, plus `division`, `contenu` et `contenu_html`, et `limit=10`. Dans `contenu_html`,
le portail double chaque guillemet double (`class=""x""`) : c'est ce qu'il sert, rien n'est corrigé
ici.

- `error-400-limit.json` (152 octets) : refus HTTP 400, `where=type = "Contenu"`, `limit=101` (au-delà du maximum du portail).
- `error-400-syntax.json` (178 octets) : refus HTTP 400, clause tronquée `where=search(contenu,`, `limit=1`.
- `get-double-same-date.json` (13967 octets) : lecture de `BOI-IF-TH-10-50-40`, deux publications de même date.
- `get-header.json` (3501 octets) : lecture de `ACTU-2020-00272`, actualité de 2020 dont le champ HTML est un document entier coupé aux deux bouts (il commence par `YPE html PUBLIC` et finit par `</head><`).
- `get-longest.json` (371626 octets) : lecture de `BOI-ANNX-000050`, la publication la plus longue du jeu.
- `get-no-text.json` (627 octets) : lecture de `BOI-LETTRE-000150`, publication sans texte (`contenu` nul, `contenu_html` fait de deux paragraphes vides).
- `get-recent-table.json` (10166 octets) : lecture de `BOI-IR-LIQ-20-10`, publication de 2026 : `contenu` sans aucun saut de ligne, avec un jeton `[node:date:…]` ; `contenu_html` avec la date et un tableau.
- `get-single.json` (77645 octets) : lecture de `BOI-ENR-DMTG-10-50-20`, une publication.
- `get-unknown.json` (33 octets) : lecture de `BOI-ZZ-INCONNU-99`, identifiant inconnu, aucun résultat.
- `get-wrapped.json` (8044 octets) : lecture de `BOI-PAT-IFI-40-10`, publication de 2018 dont les lignes de `contenu` sont coupées au milieu des phrases, avec deux tableaux.
- `search-all.json` (2080 octets) : `where=search(contenu, "donation")`, sans filtre de type, `limit=5`, `offset=0`.
- `search-approximate-misspelled.json` (4394 octets) : enregistrée le 2026-11-16, `where=search(contenu, "donnation abattement") and type = "Contenu"`, `limit=10`, `offset=0` : la recherche approchée, qui retrouve « donation » sous la faute de frappe (122 résultats). La même recherche en mots exacts (`… and contenu like "donnation abattement"`) ne trouve rien : sa réponse est, à l'octet près, celle de `search-empty.json`.
- `search-donation-page1.json` (4113 octets) : `where=search(contenu, "donation abattement") and type = "Contenu"`, `limit=10`, `offset=0`.
- `search-donation-page2.json` (4458 octets) : la même recherche, `offset=10`.
- `search-empty.json` (33 octets) : `where=search(contenu, "zzyzxqqw") and type = "Contenu"`, aucun résultat.
- `search-exact.json` (4261 octets) : enregistrée le 2026-11-16, `where=search(contenu, "donation abattement") and contenu like "donation abattement" and type = "Contenu"`, `limit=10`, `offset=0` : la recherche en mots exacts d'ADR-0031 (58 résultats, contre 433 pour `search-donation-page1.json`, la même recherche sans `like`, enregistrée la veille).
- `search-news.json` (2229 octets) : `where=search(contenu, "donation") and type = "Actualité"`, `limit=5`, `offset=0`.
- `search-serie-enr.json` (2013 octets) : `where=search(contenu, "déclaration de succession délai dépôt") and type = "Contenu" and serie = "ENR"`, `limit=5`, `offset=0`.
- `site-enr-dmtg-20130121.html` (93236 octets) : enregistrée le 2026-12-08 sur `https://bofip.impots.gouv.fr/bofip/3369-PGP.html/identifiant%3DBOI-ENR-DMTG-10-50-20-20130121`, version historique 2013–2023 de `BOI-ENR-DMTG-10-50-20` (appairée à `get-single.json`, 3 versions dans `block-affichageversionsboiblock`).
- `site-enr-dmtg-20230524.html` (98673 octets) : enregistrée le 2026-12-08 sur `https://bofip.impots.gouv.fr/bofip/3369-PGP.html/identifiant=BOI-ENR-DMTG-10-50-20-20230524`, version courante de `BOI-ENR-DMTG-10-50-20` (3 versions).
- `site-ir-liq-20180126.html` (58689 octets) : enregistrée le 2026-12-08 sur `https://bofip.impots.gouv.fr/bofip/2491-PGP.html/identifiant%3DBOI-IR-LIQ-20-10-20180126`, version historique 2018–2019 de `BOI-IR-LIQ-20-10` (appairée à `get-recent-table.json`, 15 versions 2012–2026).
- `site-ir-liq-20260407.html` (59023 octets) : enregistrée le 2026-12-08 sur `https://bofip.impots.gouv.fr/bofip/2491-PGP.html/identifiant=BOI-IR-LIQ-20-10-20260407`, version courante de `BOI-IR-LIQ-20-10` (15 versions 2012–2026).
- `site-pat-ifi-20180608.html` (57973 octets) : enregistrée le 2026-12-08 sur `https://bofip.impots.gouv.fr/bofip/11303-PGP.html/identifiant=BOI-PAT-IFI-20-20-10-20180608`, publication à version unique (1 lien sans case à cocher dans `block-affichageversionsboiblock`).
