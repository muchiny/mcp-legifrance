# Consignes de revue

Ce fichier dit au relecteur (Claude Code Review ou `/code-review`) ce qui compte ici.

## Toujours « Important »
- Un texte de loi, une référence ou une date rendus faux, tronqués ou attribués
  au mauvais article : ici, une réponse fausse est pire qu'une absence de réponse.
- Une donnée personnelle, un identifiant PISTE ou un domaine privé dans le code,
  les tests, les fixtures ou une skill.
- Une dépendance d'adaptateur ou d'I/O qui entre dans `lf-domain` ou
  `lf-application` (le cœur reste pur).
- Un changement de surface d'outils (nom, paramètre, enum, champ de sortie) sans
  mise à jour de `tests/tools.lock.json` ni rubrique « Tool surface » du CHANGELOG.
- Une skill de `plugin/skills/` qui sort des règles de CONTRIBUTING (chiffres de
  loi, première personne, jeton absent du verrou, plus de 150 lignes).
- Un test affaibli, supprimé ou contourné pour faire passer la CI, ou une
  exclusion de mutant sans preuve d'équivalence.

## Exigences de forme
- Toute affirmation sur un comportement cite un fichier et une ligne.
- Vérifier qu'un même schéma est traité partout (tous les adaptateurs, tous les
  outils), pas seulement à l'endroit modifié.

## Ignorer
- `Cargo.lock`, `THIRD_PARTY_LICENSES.md`, `mutants.out*`, `target/`, fichiers générés.

## Style
Le style est un « Nit ». En signaler cinq au plus par revue.
