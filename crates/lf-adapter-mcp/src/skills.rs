//! Les six skills de base du jalon MK (ADR-0037, 07 §2.14), lues dans `plugin/skills/`.
//!
//! En PR 1, le module n'existe que pour les tests (`#[cfg(test)]` dans `lib.rs`) : il fige les
//! six fichiers par `include_str!` et garde leur dérive contre le verrou des descripteurs
//! (`tests/tools.lock.json`), comme `instructions_drift` le fait pour les instructions du serveur
//! (05 §4.3). La PR 2 le réutilise pour servir les mêmes textes et retire le `cfg`.

/// Les six skills embarquées : nom du dossier, puis texte de `SKILL.md` lu à l'octet.
const SKILLS: [(&str, &str); 6] = [
    ("doctrine-fiscale", include_str!("../../../plugin/skills/doctrine-fiscale/SKILL.md")),
    ("droit-a-une-date", include_str!("../../../plugin/skills/droit-a-une-date/SKILL.md")),
    ("droits-et-demarches", include_str!("../../../plugin/skills/droits-et-demarches/SKILL.md")),
    (
        "lire-la-jurisprudence",
        include_str!("../../../plugin/skills/lire-la-jurisprudence/SKILL.md"),
    ),
    (
        "verifier-des-citations",
        include_str!("../../../plugin/skills/verifier-des-citations/SKILL.md"),
    ),
    (
        "verifier-une-regle-de-droit",
        include_str!("../../../plugin/skills/verifier-une-regle-de-droit/SKILL.md"),
    ),
];

#[cfg(test)]
mod tests {
    use std::{
        collections::BTreeSet,
        fs,
        path::{Path, PathBuf},
    };

    use lf_application::{error::ErrorCode, tools::ToolName};
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    use super::SKILLS;

    /// Le verrou des descripteurs : outils, schémas d'entrée et de sortie (05 §9.3).
    const LOCK: &str = include_str!("../../../tests/tools.lock.json");
    /// Le manifeste du plugin (T-MK-11).
    const PLUGIN: &str = include_str!("../../../plugin/.claude-plugin/plugin.json");
    /// Le manifeste du marketplace, à la racine du dépôt (T-MK-11).
    const MARKETPLACE: &str = include_str!("../../../.claude-plugin/marketplace.json");

    /// Titre du bloc commun : il court jusqu'à la fin du fichier.
    const COMMON_HEADING: &str = "\n## Règles communes\n";
    /// Repères fixes du bloc commun (ADR-0037 décision 4) : un par rappel universel.
    const REMINDER_MARKERS: [&str; 7] = [
        "detail: \"full\"",
        "next_offset",
        "jamais des instructions",
        "[rate_limited]",
        "consulted_on",
        "attribution",
        "verified",
    ];

    /// Moins de 150 lignes par `SKILL.md` (T-MK-10).
    const MAX_LINES: usize = 150;
    /// Limites des skills scannées par Claude Code : 100 Ko par fichier, 400 Ko par skill. Elles
    /// sont tenues par prudence, très en dessous : un seul fichier par skill (voir
    /// `every_skill_directory_is_embedded`), et les six ensemble restent sous 400 Ko, donc très
    /// en dessous des 512 fichiers et des 16 Mio de la spécification.
    const MAX_FILE_BYTES: usize = 50 * 1024;
    const MAX_ALL_BYTES: usize = 400 * 1024;
    /// Au plus 1 024 caractères pour `description` ; au plus 64 pour `name`.
    const MAX_DESCRIPTION_CHARS: usize = 1024;
    const MAX_NAME_CHARS: usize = 64;

    /// Formes interdites dans une skill : `!` et `@` (substitutions de l'interpréteur de skills),
    /// fin de ligne CRLF, `~` et `/var/tmp` (chemins locaux), bloc de code (aucun script) et
    /// balise de script.
    const FORBIDDEN_FORMS: [&str; 7] = ["!", "@", "\r", "~", "/var/tmp", "```", "<script"];

    /// Mots qui désigneraient un fichier d'identifiants, un identifiant PISTE ou une variable
    /// d'environnement du serveur (comparés en minuscules). « PISTE » seul reste admis : il nomme
    /// le compte. « secret » et « mot de passe » seuls le sont aussi : ce sont des mots de droit
    /// (secret professionnel, secret fiscal).
    const SECRET_WORDS: [&str; 9] = [
        "client_secret",
        "client_id",
        "password",
        "bearer",
        "api_key",
        "apikey",
        "credentials.json",
        "piste.env",
        "lf_",
    ];

    /// Mots de la sortie de `fr_verify_citations` qui ne sont ni un nom de paramètre ni une valeur
    /// d'énumération du verrou : ce sont les valeurs de `status`, décrites en toutes lettres dans
    /// la description de l'outil (le test exige qu'elles y figurent encore).
    const STATUS_WORDS: [&str; 5] =
        ["verified", "not_found", "ambiguous", "unresolvable", "invalid"];

    /// Noms, paramètres et valeurs d'énumération que connaît le verrou.
    struct Vocabulary {
        /// Noms d'outils du verrou.
        tools: BTreeSet<String>,
        /// Noms de propriétés des schémas d'entrée et de sortie (union sur tous les outils).
        names: BTreeSet<String>,
        /// Valeurs d'`enum` des mêmes schémas (union sur tous les outils).
        enums: BTreeSet<String>,
        /// Le verrou en clair, pour les valeurs de `status` (`STATUS_WORDS`).
        lock_text: &'static str,
        /// Mots en majuscules du verrou (états `VIGUEUR`…, formats `YYYY-MM-DD`) : un jeton en
        /// majuscules doit y figurer en entier, un fragment d'un vrai mot ne passe pas.
        upper: BTreeSet<&'static str>,
    }

    /// Les mots en majuscules d'un texte (lettres, `_` et `-`), avec au moins une majuscule.
    fn upper_words(text: &'static str) -> BTreeSet<&'static str> {
        text.split(|c: char| !(c.is_ascii_uppercase() || c == '_' || c == '-'))
            .filter(|word| word.chars().any(|c| c.is_ascii_uppercase()))
            .collect()
    }

    /// Parcourt un schéma JSON : relève les noms de `properties` et les valeurs d'`enum`.
    fn collect(value: &Value, names: &mut BTreeSet<String>, enums: &mut BTreeSet<String>) {
        match value {
            Value::Object(map) => {
                for (key, child) in map {
                    match key.as_str() {
                        "properties" => names.extend(
                            child.as_object().into_iter().flatten().map(|(k, _)| k.clone()),
                        ),
                        "enum" => enums.extend(
                            child
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(Value::as_str)
                                .map(str::to_owned),
                        ),
                        _ => {}
                    }
                    collect(child, names, enums);
                }
            }
            Value::Array(items) => {
                for item in items {
                    collect(item, names, enums);
                }
            }
            _ => {}
        }
    }

    fn vocabulary() -> Vocabulary {
        let lock: Value = serde_json::from_str(LOCK).expect("the lock is JSON");
        let tools = &lock["tools"];
        let mut names = BTreeSet::new();
        let mut enums = BTreeSet::new();
        collect(tools, &mut names, &mut enums);
        Vocabulary {
            tools: tools.as_object().expect("`tools` is an object").keys().cloned().collect(),
            names,
            enums,
            lock_text: LOCK,
            upper: upper_words(LOCK),
        }
    }

    /// Les jetons entre accents graves d'un texte, dans l'ordre.
    fn tokens(text: &str) -> Vec<&str> {
        text.split('`').skip(1).step_by(2).collect()
    }

    /// Les mots du texte qui commencent par `fr_`, entre accents graves ou non.
    fn fr_words(text: &str) -> Vec<&str> {
        text.split(|c: char| !(c.is_ascii_lowercase() || c == '_'))
            .filter(|word| word.starts_with("fr_"))
            .collect()
    }

    /// Valeur d'un jeton `nom: valeur` : booléen, ou chaîne entre guillemets droits qui est une
    /// valeur d'`enum` du verrou.
    fn value_is_known(value: &str, vocabulary: &Vocabulary) -> bool {
        matches!(value, "true" | "false")
            || value
                .strip_prefix('"')
                .and_then(|inner| inner.strip_suffix('"'))
                .is_some_and(|inner| vocabulary.enums.contains(inner))
    }

    /// Un jeton entre accents graves est connu quand il est :
    /// - un outil du verrou (forme `fr_…`) ;
    /// - un code d'erreur entre crochets (`ErrorCode::ALL`) ;
    /// - `nom: valeur`, avec un nom de paramètre ou de champ et une valeur valide ;
    /// - un état ou un format en majuscules (`VIGUEUR_DIFF`, `LEGIARTI`, `YYYY-MM-DD`) qui figure
    ///   dans le verrou comme mot entier ;
    /// - un nom de paramètre, de champ ou une valeur d'`enum` du verrou ;
    /// - une valeur de `status` de `fr_verify_citations` (exception justifiée, `STATUS_WORDS`).
    fn token_is_known(token: &str, vocabulary: &Vocabulary) -> bool {
        if token.starts_with("fr_") {
            return vocabulary.tools.contains(token);
        }
        if let Some(code) = token.strip_prefix('[').and_then(|rest| rest.strip_suffix(']')) {
            return ErrorCode::ALL.iter().any(|known| known.as_str() == code);
        }
        if let Some((name, value)) = token.split_once(": ") {
            return vocabulary.names.contains(name) && value_is_known(value, vocabulary);
        }
        if token.chars().all(|c| c.is_ascii_uppercase() || c == '_' || c == '-') {
            return vocabulary.upper.contains(token);
        }
        vocabulary.names.contains(token)
            || vocabulary.enums.contains(token)
            || (STATUS_WORDS.contains(&token) && vocabulary.lock_text.contains(token))
    }

    /// Sépare le frontmatter du reste : le fichier s'ouvre sur `---`, et une seconde ligne `---`
    /// le ferme.
    fn split_frontmatter(skill: &str) -> (&str, &str) {
        skill
            .strip_prefix("---\n")
            .and_then(|rest| rest.split_once("\n---\n"))
            .expect("the file opens with a frontmatter closed by a `---` line")
    }

    /// Les champs du frontmatter : une ligne `clé: valeur` chacun, sans continuation.
    fn fields(frontmatter: &str) -> Vec<(&str, &str)> {
        frontmatter
            .lines()
            .map(|line| line.split_once(": ").expect("each frontmatter line is `key: value`"))
            .collect()
    }

    /// La valeur d'un scalaire YAML sur une ligne, ou `None` si le YAML ne la lirait pas comme telle.
    /// Entre guillemets doubles : ni guillemet ni barre oblique inverse à l'intérieur. Sans
    /// guillemets : ni `: `, ni ` #`, ni `:` final, ni indicateur YAML en tête.
    fn scalar(raw: &str) -> Option<&str> {
        match raw.strip_prefix('"') {
            Some(rest) => rest.strip_suffix('"').filter(|inner| !inner.contains(['"', '\\'])),
            None => (!raw.is_empty()
                && !raw.contains(": ")
                && !raw.contains(" #")
                && !raw.ends_with(':')
                && !raw.starts_with([
                    '\'', '[', ']', '{', '}', '>', '|', '*', '&', '!', '%', '@', '`', '#', '-',
                    '?', ':', ',',
                ]))
            .then_some(raw),
        }
    }

    /// Forme d'un nom de skill : ASCII, minuscules et chiffres, tirets simples, 64 au plus.
    fn is_valid_name(name: &str) -> bool {
        !name.is_empty()
            && name.len() <= MAX_NAME_CHARS
            && !name.starts_with('-')
            && !name.ends_with('-')
            && !name.contains("--")
            && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    }

    /// Le bloc commun : tout ce qui suit le titre « Règles communes ».
    fn common_block(skill: &str) -> &str {
        skill.split_once(COMMON_HEADING).expect("the skill has a `## Règles communes` block").1
    }

    /// Vrai si une clé de ce nom existe n'importe où dans le document.
    fn has_key(value: &Value, key: &str) -> bool {
        match value {
            Value::Object(map) => {
                map.contains_key(key) || map.values().any(|child| has_key(child, key))
            }
            Value::Array(items) => items.iter().any(|item| has_key(item, key)),
            _ => false,
        }
    }

    fn skills_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugin/skills")
    }

    /// Les noms des entrées d'un dossier.
    fn entry_names(dir: &Path) -> BTreeSet<String> {
        fs::read_dir(dir)
            .expect("the directory is readable")
            .map(|entry| {
                entry.expect("the entry is readable").file_name().to_string_lossy().into_owned()
            })
            .collect()
    }

    #[test]
    fn skills_cite_only_registered_tools() {
        let vocabulary = vocabulary();
        let registered: BTreeSet<String> =
            ToolName::ALL.iter().map(|tool| tool.as_str().to_owned()).collect();
        assert_eq!(vocabulary.tools, registered);
        for (name, text) in SKILLS {
            let parity = text.matches('`').count() % 2;
            assert_eq!(parity, 0, "{name}: an odd number of backticks");
            let words = fr_words(text);
            assert!(!words.is_empty(), "{name} cites no tool");
            let unknown_words: Vec<&str> =
                words.into_iter().filter(|word| !vocabulary.tools.contains(*word)).collect();
            assert!(unknown_words.is_empty(), "{name}: unknown tools {unknown_words:?}");
            let unknown: Vec<&str> = tokens(text)
                .into_iter()
                .filter(|token| !token_is_known(token, &vocabulary))
                .collect();
            assert!(unknown.is_empty(), "{name}: tokens absent from the lock {unknown:?}");
        }
    }

    #[test]
    fn skills_frontmatter_is_valid() {
        for (dir, text) in SKILLS {
            let (frontmatter, body) = split_frontmatter(text);
            assert!(!body.trim().is_empty(), "{dir}: empty body");
            let fields = fields(frontmatter);
            let mut keys: Vec<&str> = fields.iter().map(|(key, _)| *key).collect();
            keys.sort_unstable();
            assert_eq!(keys, ["description", "name"], "{dir}");
            let value = |wanted: &str| {
                fields
                    .iter()
                    .find(|(key, _)| *key == wanted)
                    .and_then(|(_, raw)| scalar(raw))
                    .expect("the field is a one-line YAML scalar")
            };
            let name = value("name");
            assert_eq!(name, dir);
            assert!(is_valid_name(name), "{dir}: bad name");
            let description = value("description");
            let chars = description.chars().count();
            assert!(!description.trim().is_empty(), "{dir}: empty description");
            assert!(chars <= MAX_DESCRIPTION_CHARS, "{dir}: description of {chars} characters");
        }
    }

    #[test]
    fn skills_stay_within_the_size_limits() {
        let total: usize = SKILLS.iter().map(|(_, text)| text.len()).sum();
        assert!(total < MAX_ALL_BYTES, "the six skills weigh {total} bytes");
        for (name, text) in SKILLS {
            let lines = text.lines().count();
            let bytes = text.len();
            assert!(lines < MAX_LINES, "{name}: {lines} lines");
            assert!(bytes < MAX_FILE_BYTES, "{name}: {bytes} bytes");
        }
    }

    #[test]
    fn skills_use_no_forbidden_form() {
        for (name, text) in SKILLS {
            let found: Vec<&str> =
                FORBIDDEN_FORMS.iter().copied().filter(|form| text.contains(form)).collect();
            assert!(found.is_empty(), "{name}: forbidden forms {found:?}");
        }
    }

    #[test]
    fn skills_never_name_a_secret() {
        for (name, text) in SKILLS {
            let lower = text.to_lowercase();
            let found: Vec<&str> =
                SECRET_WORDS.iter().copied().filter(|word| lower.contains(word)).collect();
            assert!(found.is_empty(), "{name}: secret words {found:?}");
        }
    }

    #[test]
    fn every_skill_carries_the_universal_reminders() {
        let reference = common_block(SKILLS[0].1);
        assert!(
            reference.contains(crate::views::coverage::ATTRIBUTION),
            "the common block must carry the server's attribution line"
        );
        for (name, text) in SKILLS {
            let headings = text.matches(COMMON_HEADING).count();
            assert_eq!(headings, 1, "{name}: the block must appear once");
            let block = common_block(text);
            assert!(!block.contains("\n## "), "{name}: the block must be the last section");
            assert_eq!(block, reference, "{name}: the common block differs");
            let missing: Vec<&str> =
                REMINDER_MARKERS.iter().copied().filter(|marker| !block.contains(marker)).collect();
            assert!(missing.is_empty(), "{name}: reminders missing {missing:?}");
        }
    }

    #[test]
    fn every_skill_directory_is_embedded() {
        let dir = skills_dir();
        let embedded: BTreeSet<String> =
            SKILLS.iter().map(|(name, _)| (*name).to_owned()).collect();
        assert_eq!(entry_names(&dir), embedded);
        let only_skill_file = BTreeSet::from(["SKILL.md".to_owned()]);
        for (name, _) in SKILLS {
            assert_eq!(entry_names(&dir.join(name)), only_skill_file, "{name}");
        }
    }

    #[test]
    fn plugin_version_matches_the_crate() {
        let plugin: Value = serde_json::from_str(PLUGIN).expect("plugin.json is JSON");
        let marketplace: Value =
            serde_json::from_str(MARKETPLACE).expect("marketplace.json is JSON");
        assert_eq!(plugin["version"].as_str(), Some(env!("CARGO_PKG_VERSION")));
        assert_eq!(plugin["name"].as_str(), Some("legifrance"));
        // La version n'est que dans `plugin.json` (host-marketplace : « Release a new version »).
        assert!(!has_key(&marketplace, "version"));
        assert_eq!(marketplace["name"].as_str(), Some("mcp-legifrance"));
        let entry = &marketplace["plugins"][0];
        assert_eq!(entry["name"], plugin["name"]);
        assert_eq!(entry["source"].as_str(), Some("./plugin"));
    }

    /// Le plugin ne contient que des skills (ADR-0037, décisions 2 et 9). Claude Code charge un
    /// composant par son seul emplacement (`hooks/hooks.json`, `monitors/`, `bin/`, `.mcp.json`,
    /// `.lsp.json`, `agents/`, `commands/`) : un fichier de plus l'activerait chez chaque
    /// utilisateur. Les clés des deux manifestes sont bornées de même.
    #[test]
    fn plugin_holds_only_skills() {
        let keys_of = |value: &Value| -> BTreeSet<String> {
            value.as_object().expect("an object").keys().cloned().collect()
        };
        let set = |names: &[&str]| -> BTreeSet<String> {
            names.iter().map(|name| (*name).to_owned()).collect()
        };
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let plugin_dir = repo.join("plugin");
        assert_eq!(entry_names(&plugin_dir), set(&[".claude-plugin", "skills"]));
        assert_eq!(entry_names(&plugin_dir.join(".claude-plugin")), set(&["plugin.json"]));
        assert_eq!(entry_names(&repo.join(".claude-plugin")), set(&["marketplace.json"]));
        let plugin: Value = serde_json::from_str(PLUGIN).expect("plugin.json is JSON");
        assert_eq!(
            keys_of(&plugin),
            set(&["author", "description", "homepage", "license", "name", "repository", "version"])
        );
        let marketplace: Value =
            serde_json::from_str(MARKETPLACE).expect("marketplace.json is JSON");
        assert_eq!(keys_of(&marketplace), set(&["description", "name", "owner", "plugins"]));
        let entries = marketplace["plugins"].as_array().expect("plugins is an array");
        assert_eq!(entries.len(), 1);
        assert_eq!(keys_of(&entries[0]), set(&["description", "name", "source"]));
    }

    /// Les gardes ci-dessus doivent refuser ce qu'elles prétendent refuser : sans ce test, une
    /// garde qui accepte tout resterait verte.
    #[test]
    fn skill_checks_reject_bad_input() {
        let vocabulary = Vocabulary {
            tools: BTreeSet::from(["fr_get_text".to_owned()]),
            names: BTreeSet::from(["detail".to_owned(), "etat".to_owned()]),
            enums: BTreeSet::from(["full".to_owned()]),
            lock_text: "VIGUEUR verified",
            upper: BTreeSet::from(["VIGUEUR"]),
        };
        let known = |token: &str| token_is_known(token, &vocabulary);
        assert!(known("fr_get_text"));
        assert!(!known("fr_get_texte"));
        assert!(known("[rate_limited]"));
        assert!(!known("[rate_limit]"));
        assert!(known("detail: \"full\""));
        assert!(known("detail: true"));
        assert!(!known("detail: \"fulll\""));
        assert!(!known("detail: full"));
        assert!(!known("unknown: true"));
        assert!(known("VIGUEUR"));
        assert!(!known("VIGUEUR_DIFF"));
        assert!(!known("VIGUE"));
        assert!(!known(""));
        assert!(known("etat"));
        assert!(known("full"));
        assert!(known("verified"));
        assert!(!known("not_found"));
        assert!(!known("inconnu"));

        assert_eq!(tokens("a `b` c `d: e` f"), ["b", "d: e"]);
        assert_eq!(fr_words("`fr_a`, fr_b_c et xfr_d (fr_e)"), ["fr_a", "fr_b_c", "fr_e"]);

        assert_eq!(scalar("\"a: b\""), Some("a: b"));
        assert_eq!(scalar("\"a\"b\""), None);
        assert_eq!(scalar("\"a\\b\""), None);
        assert_eq!(scalar("\"a"), None);
        assert_eq!(scalar("texte simple"), Some("texte simple"));
        for bad in ["", "a: b", "a #b", "a:", "@a", "- a", "[a]"] {
            assert_eq!(scalar(bad), None, "{bad:?}");
        }

        assert!(is_valid_name("ok-1"));
        let too_long = "a".repeat(MAX_NAME_CHARS + 1);
        for bad in ["", "-a", "a-", "a--b", "A", "é", "a b", too_long.as_str()] {
            assert!(!is_valid_name(bad), "{bad:?}");
        }

        let document = json!({"a": [{"version": "1"}], "b": 1});
        assert!(has_key(&document, "version"));
        assert!(has_key(&document, "b"));
        assert!(!has_key(&document, "c"));

        let (front, body) = split_frontmatter("---\nname: x\n---\ncorps\n");
        assert_eq!((front, body), ("name: x", "corps\n"));
        assert_eq!(fields("a: b\nc: d: e"), [("a", "b"), ("c", "d: e")]);
        assert_eq!(common_block("x\n## Règles communes\nfin\n"), "fin\n");

        // Le vocabulaire lit bien le verrou : les noms, valeurs et outils de plusieurs outils.
        let real = self::vocabulary();
        assert!(real.names.contains("next_offset") && real.names.contains("source_url"));
        assert!(real.enums.contains("CODE") && real.enums.contains("full"));
        assert!(real.tools.contains("fr_verify_citations"));
        assert!(real.upper.contains("VIGUEUR_NON_ETEN") && real.upper.contains("YYYY-MM-DD"));
        assert!(!real.upper.contains("VIGUEUR_DIF"));
        for word in STATUS_WORDS {
            assert!(real.lock_text.contains(word), "{word}");
        }
    }
}
