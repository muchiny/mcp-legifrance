# Fixtures `lf-adapter-eu` (jalon MEU, ADR-0043, V-290 à V-292)

Réponses publiques brutes capturées le `2026-12-08` (≤ 1 req/s, 0 redirection, 0 appel PISTE, sans compte) pour éprouver hors ligne les parseurs CELLAR (`publications.europa.eu`) et HUDOC (`hudoc.echr.coe.int`).

| Fichier | Source | Contenu |
|---|---|---|
| `cellar-search-eurlex.json` | CELLAR SPARQL | Recherche `bif:contains` EUR-Lex FR (« protection » + « données »), 10 résultats (`REG`, `DEC`, `CONS_TEXT`) |
| `cellar-search-cjue.json` | CELLAR SPARQL | Recherche `bif:contains` CJUE FR (« Ruyter »), `JUDG` + `OPIN_AG`, `ECLI:EU:C:2015:123` |
| `cellar-get-celex.json` | CELLAR SPARQL | Lecture exacte CELEX `12012E063` (TFUE art. 63) et `32011D0833` (Décision 2011/833/UE) |
| `cellar-get-ecli.json` | CELLAR SPARQL | Lecture exacte `ECLI:EU:C:2020:559` (Schrems II) contenant `JUDG` et `ABSTRACT_JUR` |
| `cellar-get-cons.json` | CELLAR SPARQL | Lecture exacte texte consolidé `02006L0112-20250414` (directive TVA) |
| `cellar-tfue63.xhtml` | CELLAR XHTML | Article 63 TFUE (`12012E063`), 2,4 Kio, `HTTP 200` direct HTTPS |
| `cellar-2011-833.xhtml` | CELLAR XHTML | Décision 2011/833/UE (`32011D0833`), 51 Kio, `HTTP 200` direct HTTPS |
| `cellar-deruyter.xhtml` | CELLAR XHTML | Arrêt CJUE *De Ruyter* (`62013CJ0623` / `ECLI:EU:C:2015:123`), 58 Kio, `HTTP 200` direct HTTPS |
| `hudoc-search-fr.json` | HUDOC JSON | Recherche `CASELAW` FR sur `kpdate` 2025 (« impôt »), 3 résultats (`HFJUD`, `HFCOM`) |
| `hudoc-ecli-both.json` | HUDOC JSON | Lecture `ECLI:CE:ECHR:2014:0701JUD004383511` (*S.A.S. c. France*), versions `ENG` et `FRE` |
| `hudoc-itemid.json` | HUDOC JSON | Lecture `itemid:"001-253207"` (*Lauzeral c. France*) |
| `hudoc-body-fr.html` | HUDOC HTML | Corps HTML FR `001-253207` (*Lauzeral c. France*), 17 Kio, avec `<style>` en tête |
| `hudoc-body-en.html` | HUDOC HTML | Corps HTML EN `001-253452` (*Teymurazyan v. Armenia*), 38 Kio |

Conditions de réutilisation vérifiées verbatim le `2026-12-08` :
- **EUR-Lex / CJUE** : Décision de la Commission 2011/833/UE (art. 1 et 6, lue dans `cellar-2011-833.xhtml`) — réutilisation libre avec mention de la source (`© European Union, https://eur-lex.europa.eu/`).
- **CEDH / HUDOC** : mentions légales de la Cour (`https://www.echr.coe.int/en/web/echr/disclaimer`) — reproduction libre pour usage privé, d'information ou d'éducation gratuit sous mention `© ECHR-CEDH` (usage commercial soumis à autorisation écrite préalable).
