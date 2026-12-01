//! Surface MCP observée par les sessions : normalisation et égalité des ères (05 §9.2 points 4 et 5).
//!
//! Une [`Capture`] est ce qu'une session a lu sur le binaire. La [`Surface`] en est la forme
//! normalisée : champs hors périmètre retirés, éléments indexés par leur clé, pages aplaties.
//! Trois captures (moderne, 2025-11-25, 2025-06-18) se réduisent à une seule surface ou font
//! échouer la commande.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use super::json::{changed_paths, reject_floats};

/// Nom que le serveur doit annoncer (`serverInfo.name`, 05 §2.2).
pub(crate) const SERVER_NAME: &str = "mcp-legifrance";

/// Champs d'un résultat ou d'un descripteur hors du périmètre du verrou (05 §9.1).
const OUT_OF_SCOPE: [&str; 4] = ["resultType", "ttlMs", "cacheScope", "nextCursor"];

/// Clé de `_meta` qui porte `serverInfo` (annexe D §3.2) : vérifiée à part, jamais verrouillée.
const SERVER_INFO_META: &str = "io.modelcontextprotocol/serverInfo";

/// Ce qu'une session a lu sur le serveur, avant normalisation.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Capture {
    /// Nom de la session dans les messages (« discover 2026-07-28 »).
    pub label: String,
    pub server_name: String,
    pub server_version: String,
    /// `supportedVersions` de `server/discover` ; absent des sessions legacy.
    pub supported_versions: Option<Vec<String>>,
    pub capabilities: Value,
    pub instructions: Option<String>,
    pub tools: Vec<Value>,
    pub prompts: Vec<Value>,
    pub resources: Vec<Value>,
    pub resource_templates: Vec<Value>,
    /// Entrées de `skills/list`, telles que lues ; vide si l'extension n'est pas déclarée.
    pub skills: Vec<Value>,
}

/// Surface normalisée du serveur : tout ce que couvre le verrou.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Surface {
    pub server_name: String,
    pub server_version: String,
    pub protocol_versions: Vec<String>,
    pub capabilities: Value,
    pub instructions: Option<String>,
    /// Descripteurs par nom d'outil.
    pub tools: BTreeMap<String, Value>,
    /// Descripteurs par nom de prompt.
    pub prompts: BTreeMap<String, Value>,
    /// Descripteurs par `uri`.
    pub resources: BTreeMap<String, Value>,
    /// Descripteurs par `uriTemplate`.
    pub resource_templates: BTreeMap<String, Value>,
    /// Descripteurs de skills par `name` ; vide pour un serveur sans skill (verrou d'avant 1.7.0).
    pub skills: BTreeMap<String, Value>,
}

/// Descripteur sans les champs hors périmètre (point 4 de 05 §9.2). `_meta` disparaît s'il ne
/// portait que `serverInfo`.
fn normalize_descriptor(descriptor: &Value) -> Value {
    let Value::Object(map) = descriptor else {
        return descriptor.clone();
    };
    let mut map = map.clone();
    for key in OUT_OF_SCOPE {
        map.remove(key);
    }
    if let Some(Value::Object(meta)) = map.get_mut("_meta")
        && meta.remove(SERVER_INFO_META).is_some()
        && meta.is_empty()
    {
        map.remove("_meta");
    }
    Value::Object(map)
}

/// Descripteurs normalisés, indexés par la chaîne `key_field`.
fn keyed(items: &[Value], key_field: &str, what: &str) -> Result<BTreeMap<String, Value>, String> {
    let mut out = BTreeMap::new();
    for item in items {
        let key = item
            .get(key_field)
            .and_then(Value::as_str)
            .ok_or_else(|| format!("{what} without a string `{key_field}`: {item}"))?;
        if out.insert(key.to_owned(), normalize_descriptor(item)).is_some() {
            return Err(format!("duplicate {what} `{key}`"));
        }
    }
    Ok(out)
}

/// Identifiant de l'extension « skills » dans `capabilities.extensions` (SEP-2640).
pub(crate) const SKILLS_EXTENSION: &str = "io.modelcontextprotocol/skills";

/// Fichier d'entrée d'une skill, dernier segment de son URI.
const SKILL_FILE: &str = "SKILL.md";

/// Chaîne `field` de `value`, ou l'erreur qui la nomme.
fn skill_text<'a>(value: &'a Value, field: &str) -> Result<&'a str, String> {
    value.get(field).and_then(Value::as_str).ok_or_else(|| format!("`{field}` is not a string"))
}

/// Empreinte hexadécimale d'un `digest` `sha256:<64 hexadécimaux minuscules>`.
fn skill_digest(digest: &str) -> Result<&str, String> {
    digest
        .strip_prefix("sha256:")
        .filter(|hex| {
            hex.len() == 64 && hex.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        })
        .ok_or_else(|| {
            format!(
                "digest `{digest}` is not `sha256:` followed by 64 lowercase hexadecimal digits"
            )
        })
}

/// Chemin sans segment vide, `.` ni `..` : il ne peut pas sortir de son dossier.
fn is_clean_path(path: &str) -> bool {
    path.split('/').all(|segment| !matches!(segment, "" | "." | ".."))
}

/// Fichier `{sha256, size}` d'un manifeste, indexé par son chemin relatif au dossier de la skill.
fn skill_file(directory: &str, resource: &Value) -> Result<(String, Value), String> {
    let uri = skill_text(resource, "uri").map_err(|error| format!("a file: {error}"))?;
    let relative = uri
        .strip_prefix(directory)
        .and_then(|rest| rest.strip_prefix('/'))
        .filter(|path| is_clean_path(path))
        .ok_or_else(|| format!("file `{uri}` is outside the skill directory `{directory}`"))?;
    let digest =
        skill_text(resource, "digest").map_err(|error| format!("file `{uri}`: {error}"))?;
    let size = resource
        .get("size")
        .and_then(Value::as_u64)
        .ok_or_else(|| format!("file `{uri}`: `size` is not an unsigned integer"))?;
    let sha256 = skill_digest(digest).map_err(|error| format!("file `{uri}`: {error}"))?;
    Ok((relative.to_owned(), json!({"sha256": sha256, "size": size})))
}

/// Descripteur normalisé d'une entrée de `skills/list` (05 §9.3) : `name` et `description` du
/// `frontmatter`, `files` indexé par le chemin relatif au dossier de la skill, empreintes sans le
/// préfixe `sha256:`. Rend `(name, descripteur)`.
fn skill_descriptor(entry: &Value) -> Result<(String, Value), String> {
    let uri = skill_text(entry, "uri").map_err(|error| format!("skill: {error}"))?;
    let context = |error: String| format!("skill `{uri}`: {error}");
    let directory = uri
        .strip_suffix("/SKILL.md")
        .filter(|directory| directory.strip_prefix("skill://").is_some_and(is_clean_path))
        .ok_or_else(|| context(format!("the URI is not `skill://<name>/{SKILL_FILE}`")))?;
    let frontmatter =
        entry.get("frontmatter").ok_or_else(|| context("`frontmatter` is missing".into()))?;
    let name = skill_text(frontmatter, "name")
        .map_err(|error| context(format!("frontmatter: {error}")))?;
    let description = skill_text(frontmatter, "description")
        .map_err(|error| context(format!("frontmatter: {error}")))?;
    if directory.rsplit('/').next() != Some(name) {
        return Err(context(format!("the name `{name}` is not the last segment of the URI")));
    }
    let resources = entry
        .get("resources")
        .and_then(Value::as_array)
        .ok_or_else(|| context("`resources` is not a list of files".into()))?;
    let mut files = Map::new();
    for resource in resources {
        let (path, file) = skill_file(directory, resource).map_err(context)?;
        if files.insert(path.clone(), file).is_some() {
            return Err(context(format!("file `{path}` is listed twice")));
        }
    }
    if !files.contains_key(SKILL_FILE) {
        return Err(context(format!("the manifest has no `{SKILL_FILE}`")));
    }
    Ok((
        name.to_owned(),
        json!({"name": name, "uri": uri, "description": description, "files": files}),
    ))
}

/// Descripteurs des skills, indexés par `name`.
fn skills_by_name(entries: &[Value]) -> Result<BTreeMap<String, Value>, String> {
    let mut out = BTreeMap::new();
    for entry in entries {
        let (name, descriptor) = skill_descriptor(entry)?;
        if out.insert(name.clone(), descriptor).is_some() {
            return Err(format!("duplicate skill `{name}`"));
        }
    }
    Ok(out)
}

impl Surface {
    /// Surface d'une session.
    ///
    /// # Errors
    ///
    /// Un descripteur sans clé, ou deux descripteurs de même clé.
    pub(crate) fn from_capture(capture: &Capture) -> Result<Self, String> {
        let label = &capture.label;
        let context = |error: String| format!("{label}: {error}");
        Ok(Self {
            server_name: capture.server_name.clone(),
            server_version: capture.server_version.clone(),
            protocol_versions: capture.supported_versions.clone().unwrap_or_default(),
            capabilities: capture.capabilities.clone(),
            instructions: capture.instructions.clone(),
            tools: keyed(&capture.tools, "name", "tool").map_err(context)?,
            prompts: keyed(&capture.prompts, "name", "prompt").map_err(context)?,
            resources: keyed(&capture.resources, "uri", "resource").map_err(context)?,
            resource_templates: keyed(&capture.resource_templates, "uriTemplate", "template")
                .map_err(context)?,
            skills: skills_by_name(&capture.skills).map_err(context)?,
        })
    }

    /// Réduit les sessions à une surface unique (point 5 de 05 §9.2). Les versions de protocole
    /// viennent de la session qui les annonce (`server/discover`).
    ///
    /// # Errors
    ///
    /// Aucune session, une session illisible, aucune annonce de versions, ou la liste des chemins
    /// JSON qui diffèrent entre deux sessions.
    #[expect(
        clippy::indexing_slicing,
        reason = "`split_first` a réussi : `captures` n'est pas vide"
    )]
    pub(crate) fn from_captures(captures: &[Capture]) -> Result<Self, String> {
        let surfaces = captures.iter().map(Self::from_capture).collect::<Result<Vec<_>, _>>()?;
        let (first, others) = surfaces.split_first().ok_or("no session was captured")?;
        let mut merged = first.clone();
        for (surface, capture) in others.iter().zip(&captures[1..]) {
            let paths = changed_paths(&first.comparable(), &surface.comparable());
            if !paths.is_empty() {
                return Err(format!(
                    "eras differ: `{}` is not identical to `{}` at {}",
                    capture.label,
                    captures[0].label,
                    paths.join(", ")
                ));
            }
        }
        if let Some(announced) =
            surfaces.iter().find(|surface| !surface.protocol_versions.is_empty())
        {
            merged.protocol_versions.clone_from(&announced.protocol_versions);
        }
        if merged.protocol_versions.is_empty() {
            return Err("no session announced supportedVersions (server/discover)".to_owned());
        }
        Ok(merged)
    }

    /// Refuse un nombre flottant dans les capacités ou les descripteurs (05 §9.2 point 6) : à
    /// appeler avant de calculer une empreinte ou une taille.
    ///
    /// # Errors
    ///
    /// Le pointeur JSON du premier nombre flottant.
    pub(crate) fn reject_floats(&self) -> Result<(), String> {
        reject_floats(&self.comparable())
    }

    /// Ce que les ères doivent partager : tout sauf les versions annoncées.
    fn comparable(&self) -> Value {
        json!({
            "server_info": {"name": self.server_name, "version": self.server_version},
            "capabilities": self.capabilities,
            "instructions": self.instructions,
            "tools": self.tools,
            "prompts": self.prompts,
            "resources": self.resources,
            "resource_templates": self.resource_templates,
            "skills": self.skills,
        })
    }

    /// Surface relue dans un fichier de verrou (`tests/tools.lock.json`).
    ///
    /// # Errors
    ///
    /// Le premier champ absent ou mal typé.
    pub(crate) fn from_lock(lock: &Value) -> Result<Self, String> {
        let field = |name: &str| lock.get(name).ok_or_else(|| format!("lock: `{name}` is missing"));
        let text = |name: &str| {
            field(name)?
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| format!("lock: `{name}` is not a string"))
        };
        let descriptors = |name: &str| -> Result<BTreeMap<String, Value>, String> {
            let entries = field(name)?
                .as_object()
                .ok_or_else(|| format!("lock: `{name}` is not an object"))?;
            entries
                .iter()
                .map(|(key, entry)| {
                    entry
                        .get("descriptor")
                        .map(|descriptor| (key.clone(), descriptor.clone()))
                        .ok_or_else(|| format!("lock: `{name}.{key}` has no `descriptor`"))
                })
                .collect()
        };
        let versions = field("protocol_versions")?
            .as_array()
            .ok_or("lock: `protocol_versions` is not an array")?
            .iter()
            .map(|version| version.as_str().map(str::to_owned))
            .collect::<Option<Vec<_>>>()
            .ok_or("lock: `protocol_versions` holds a non-string")?;
        let instructions = field("instructions")?
            .get("text")
            .and_then(Value::as_str)
            .ok_or("lock: `instructions.text` is missing")?
            .to_owned();
        Ok(Self {
            server_name: SERVER_NAME.to_owned(),
            server_version: text("server_version")?,
            protocol_versions: versions,
            capabilities: field("capabilities")?.clone(),
            instructions: Some(instructions),
            tools: descriptors("tools")?,
            prompts: descriptors("prompts")?,
            resources: descriptors("resources")?,
            resource_templates: descriptors("resource_templates")?,
            // Un verrou d'avant 1.7.0 n'a pas la section : base valable, sans skill.
            skills: if lock.get("skills").is_some() {
                descriptors("skills")?
            } else {
                BTreeMap::new()
            },
        })
    }
}

/// Table `clé -> descripteur` en objet JSON.
pub(crate) fn as_object(items: &BTreeMap<String, Value>) -> Value {
    Value::Object(
        items.iter().map(|(key, item)| (key.clone(), item.clone())).collect::<Map<_, _>>(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lock_descriptors::fixtures::{capture, skill, skill_text, tool};
    use crate::lock_descriptors::sha256;
    use pretty_assertions::assert_eq;

    #[test]
    fn descriptors_lose_the_out_of_scope_fields_and_are_keyed_by_name() {
        let mut noisy = tool("fr_search");
        noisy["resultType"] = json!("complete");
        noisy["ttlMs"] = json!(3_600_000);
        noisy["cacheScope"] = json!("public");
        noisy["_meta"] = json!({SERVER_INFO_META: {"name": "x"}});
        let mut kept = tool("fr_coverage");
        kept["_meta"] = json!({SERVER_INFO_META: {"name": "x"}, "vendor/key": 1});
        let surface = Surface::from_capture(&capture("s", &[noisy, kept])).unwrap();
        assert_eq!(surface.tools["fr_search"], tool("fr_search"));
        let mut expected = tool("fr_coverage");
        expected["_meta"] = json!({"vendor/key": 1});
        assert_eq!(surface.tools["fr_coverage"], expected);
        assert_eq!(surface.tools.keys().collect::<Vec<_>>(), ["fr_coverage", "fr_search"]);
    }

    #[test]
    fn descriptors_without_a_key_or_with_a_duplicate_are_refused() {
        let mut nameless = tool("fr_search");
        nameless.as_object_mut().unwrap().remove("name");
        let error = Surface::from_capture(&capture("s", &[nameless])).unwrap_err();
        assert!(error.starts_with("s: tool without a string `name`"), "{error}");
        let error =
            Surface::from_capture(&capture("s", &[tool("fr_a"), tool("fr_a")])).unwrap_err();
        assert_eq!(error, "s: duplicate tool `fr_a`");
        let mut with_prompts = capture("s", &[tool("fr_a")]);
        with_prompts.prompts = vec![json!({"name": "p"}), json!({"name": "p"})];
        assert_eq!(Surface::from_capture(&with_prompts).unwrap_err(), "s: duplicate prompt `p`");
        let mut with_resources = capture("s", &[tool("fr_a")]);
        with_resources.resources = vec![json!({"uri": "u"}), json!({"name": "n"})];
        let error = Surface::from_capture(&with_resources).unwrap_err();
        assert!(error.contains("resource without a string `uri`"), "{error}");
        let mut with_templates = capture("s", &[tool("fr_a")]);
        with_templates.resource_templates = vec![json!({"name": "n"})];
        let error = Surface::from_capture(&with_templates).unwrap_err();
        assert!(error.contains("template without a string `uriTemplate`"), "{error}");
    }

    #[test]
    fn identical_eras_merge_into_one_surface_with_the_announced_versions() {
        let mut modern = capture("discover 2026-07-28", &[tool("fr_b"), tool("fr_a")]);
        modern.supported_versions = Some(vec!["2026-07-28".into(), "2025-11-25".into()]);
        let legacy = capture("initialize 2025-11-25", &[tool("fr_a"), tool("fr_b")]);
        // Une session legacy qui précède la moderne ne change pas le résultat.
        let merged = Surface::from_captures(&[legacy.clone(), modern.clone()]).unwrap();
        assert_eq!(merged.protocol_versions, ["2026-07-28", "2025-11-25"]);
        assert_eq!(merged, Surface::from_captures(&[modern, legacy]).unwrap());
    }

    #[test]
    fn eras_that_differ_fail_with_the_changed_paths() {
        let mut modern = capture("discover 2026-07-28", &[tool("fr_a")]);
        modern.supported_versions = Some(vec!["2026-07-28".into()]);
        let mut legacy = capture("initialize 2025-11-25", &[tool("fr_a")]);
        legacy.tools[0]["description"] = json!("Another text.");
        legacy.instructions = Some("other".into());
        let error = Surface::from_captures(&[modern.clone(), legacy]).unwrap_err();
        assert_eq!(
            error,
            "eras differ: `initialize 2025-11-25` is not identical to `discover 2026-07-28` at \
             /instructions, /tools/fr_a/description"
        );
        let mut missing = capture("initialize 2025-06-18", &[]);
        missing.server_version = "9.9.9".into();
        let error = Surface::from_captures(&[modern, missing]).unwrap_err();
        assert!(error.contains("/server_info/version") && error.contains("/tools/fr_a"), "{error}");
    }

    #[test]
    fn no_session_or_no_announced_versions_is_an_error() {
        assert_eq!(Surface::from_captures(&[]).unwrap_err(), "no session was captured");
        let legacy = capture("initialize 2025-11-25", &[tool("fr_a")]);
        let error = Surface::from_captures(&[legacy]).unwrap_err();
        assert!(error.contains("no session announced supportedVersions"), "{error}");
        let mut broken = capture("s", &[tool("fr_a"), tool("fr_a")]);
        broken.supported_versions = Some(vec!["v".into()]);
        assert!(Surface::from_captures(&[broken]).is_err());
    }

    #[test]
    fn from_lock_reads_each_field_and_names_the_missing_one() {
        let lock = json!({
            "server_version": "0.1.0",
            "protocol_versions": ["2026-07-28"],
            "capabilities": {"tools": {}},
            "instructions": {"text": "hello", "chars": 5, "sha256": "x"},
            "tools": {"fr_a": {"sha256": "x", "descriptor": {"name": "fr_a"}}},
            "prompts": {}, "resources": {}, "resource_templates": {},
        });
        let surface = Surface::from_lock(&lock).unwrap();
        assert_eq!(surface.server_version, "0.1.0");
        assert_eq!(surface.instructions.as_deref(), Some("hello"));
        assert_eq!(surface.tools["fr_a"], json!({"name": "fr_a"}));
        assert_eq!(as_object(&surface.tools), json!({"fr_a": {"name": "fr_a"}}));
        let broken = |patch: Value| {
            let mut copy = lock.clone();
            copy.as_object_mut().unwrap().extend(patch.as_object().unwrap().clone());
            Surface::from_lock(&copy).unwrap_err()
        };
        assert_eq!(broken(json!({"server_version": 1})), "lock: `server_version` is not a string");
        assert_eq!(broken(json!({"tools": []})), "lock: `tools` is not an object");
        assert_eq!(broken(json!({"tools": {"a": {}}})), "lock: `tools.a` has no `descriptor`");
        assert_eq!(
            broken(json!({"protocol_versions": 1})),
            "lock: `protocol_versions` is not an array"
        );
        assert_eq!(
            broken(json!({"protocol_versions": [1]})),
            "lock: `protocol_versions` holds a non-string"
        );
        assert_eq!(broken(json!({"instructions": {}})), "lock: `instructions.text` is missing");
        for name in [
            "server_version",
            "protocol_versions",
            "capabilities",
            "instructions",
            "tools",
            "prompts",
            "resources",
            "resource_templates",
        ] {
            let mut absent = lock.clone();
            absent.as_object_mut().unwrap().remove(name);
            assert_eq!(
                Surface::from_lock(&absent).unwrap_err(),
                format!("lock: `{name}` is missing")
            );
        }
        for name in ["prompts", "resources", "resource_templates"] {
            let mut patch = Map::new();
            patch.insert(name.to_owned(), json!([]));
            assert_eq!(broken(Value::Object(patch)), format!("lock: `{name}` is not an object"));
        }
    }

    /// Entrée de `skills/list` modifiée par `patch`.
    fn skill_with(patch: impl FnOnce(&mut Value)) -> Value {
        let mut entry = skill("droit-a-une-date");
        patch(&mut entry);
        entry
    }

    fn skill_error(entry: &Value) -> String {
        let mut with_skills = capture("s", &[tool("fr_a")]);
        with_skills.skills = vec![entry.clone()];
        Surface::from_capture(&with_skills).unwrap_err()
    }

    #[test]
    fn a_skill_is_normalized_from_its_skills_list_entry() {
        let text = skill_text("droit-a-une-date");
        let digest = sha256::hex(&sha256::sha256(text.as_bytes()));
        let mut with_skills = capture("s", &[tool("fr_a")]);
        with_skills.skills = vec![skill("verifier-des-citations"), skill("droit-a-une-date")];
        let surface = Surface::from_capture(&with_skills).unwrap();
        assert_eq!(
            surface.skills.keys().collect::<Vec<_>>(),
            ["droit-a-une-date", "verifier-des-citations"]
        );
        assert_eq!(
            surface.skills["droit-a-une-date"],
            json!({
                "name": "droit-a-une-date",
                "uri": "skill://droit-a-une-date/SKILL.md",
                "description": "Use droit-a-une-date.",
                "files": {"SKILL.md": {"sha256": digest, "size": text.len()}},
            })
        );
        // Une skill dans un dossier imbriqué : le nom est le dernier segment.
        let mut nested = skill("lois");
        nested["uri"] = json!("skill://droit/lois/SKILL.md");
        nested["resources"][0]["uri"] = json!("skill://droit/lois/SKILL.md");
        let mut with_nested = capture("s", &[tool("fr_a")]);
        with_nested.skills = vec![nested];
        assert_eq!(
            Surface::from_capture(&with_nested).unwrap().skills["lois"]["uri"],
            "skill://droit/lois/SKILL.md"
        );
    }

    #[test]
    fn a_skill_with_other_files_keeps_their_path_relative_to_its_folder() {
        let entry = skill_with(|entry| {
            let digest = format!("sha256:{}", "ab".repeat(32));
            entry["resources"].as_array_mut().unwrap().push(json!({
                "uri": "skill://droit-a-une-date/references/a.md", "digest": digest, "size": 7,
            }));
        });
        let mut with_files = capture("s", &[tool("fr_a")]);
        with_files.skills = vec![entry];
        let files =
            &Surface::from_capture(&with_files).unwrap().skills["droit-a-une-date"]["files"];
        assert_eq!(files["references/a.md"], json!({"sha256": "ab".repeat(32), "size": 7}));
        assert_eq!(files.as_object().unwrap().len(), 2);
    }

    #[test]
    fn a_skill_digest_must_be_sha256_prefixed_lowercase_hex() {
        let uri = "skill `skill://droit-a-une-date/SKILL.md`";
        let bad_digest = |digest: &str| {
            skill_error(&skill_with(|entry| entry["resources"][0]["digest"] = json!(digest)))
        };
        let upper = format!("sha256:{}", "AB".repeat(32));
        let short = format!("sha256:{}", "ab".repeat(31));
        let bare = "ab".repeat(32);
        for digest in [upper, short, bare, "sha256:".to_owned()] {
            let error = bad_digest(&digest);
            assert_eq!(
                error,
                format!(
                    "s: {uri}: file `skill://droit-a-une-date/SKILL.md`: digest `{digest}` is not \
                     `sha256:` followed by 64 lowercase hexadecimal digits"
                )
            );
        }
    }

    #[test]
    fn malformed_skills_are_refused_with_a_clear_message() {
        let uri = "skill `skill://droit-a-une-date/SKILL.md`";
        let escaping = "skill://droit-a-une-date/../SKILL.md";
        let cases: [(Value, String); 14] = [
            (json!("nope"), "s: skill: `uri` is not a string".into()),
            (
                skill_with(|e| e["uri"] = json!("https://x/droit-a-une-date/SKILL.md")),
                "s: skill `https://x/droit-a-une-date/SKILL.md`: the URI is not \
                 `skill://<name>/SKILL.md`"
                    .into(),
            ),
            (
                skill_with(|e| e["uri"] = json!("skill://droit-a-une-date/README.md")),
                "s: skill `skill://droit-a-une-date/README.md`: the URI is not \
                 `skill://<name>/SKILL.md`"
                    .into(),
            ),
            (
                skill_with(|e| e["uri"] = json!("skill:///SKILL.md")),
                "s: skill `skill:///SKILL.md`: the URI is not `skill://<name>/SKILL.md`".into(),
            ),
            (
                skill_with(|e| e["uri"] = json!("skill://a/../b/SKILL.md")),
                "s: skill `skill://a/../b/SKILL.md`: the URI is not `skill://<name>/SKILL.md`"
                    .into(),
            ),
            (
                skill_with(|e| {
                    e.as_object_mut().unwrap().remove("frontmatter");
                }),
                format!("s: {uri}: `frontmatter` is missing"),
            ),
            (
                skill_with(|e| e["frontmatter"]["name"] = json!(3)),
                format!("s: {uri}: frontmatter: `name` is not a string"),
            ),
            (
                skill_with(|e| e["frontmatter"]["description"] = json!(null)),
                format!("s: {uri}: frontmatter: `description` is not a string"),
            ),
            (
                skill_with(|e| e["frontmatter"]["name"] = json!("autre")),
                format!("s: {uri}: the name `autre` is not the last segment of the URI"),
            ),
            (
                skill_with(|e| e["resources"] = json!({"directory": "skill://x/"})),
                format!("s: {uri}: `resources` is not a list of files"),
            ),
            (
                skill_with(|e| e["resources"][0]["uri"] = json!("skill://autre/SKILL.md")),
                format!(
                    "s: {uri}: file `skill://autre/SKILL.md` is outside the skill directory \
                     `skill://droit-a-une-date`"
                ),
            ),
            (
                skill_with(|e| e["resources"][0]["uri"] = json!(escaping)),
                format!(
                    "s: {uri}: file `skill://droit-a-une-date/../SKILL.md` is outside the skill \
                     directory `skill://droit-a-une-date`"
                ),
            ),
            (
                skill_with(|e| e["resources"][0]["size"] = json!(-1)),
                format!(
                    "s: {uri}: file `skill://droit-a-une-date/SKILL.md`: `size` is not an unsigned integer"
                ),
            ),
            (
                skill_with(|e| e["resources"] = json!([])),
                format!("s: {uri}: the manifest has no `SKILL.md`"),
            ),
        ];
        for (entry, expected) in cases {
            assert_eq!(skill_error(&entry), expected);
        }
        let file_errors: [(Value, &str); 2] = [
            (json!({"digest": "x", "size": 1}), "a file: `uri` is not a string"),
            (
                json!({"uri": "skill://droit-a-une-date/SKILL.md", "size": 1}),
                "file `skill://droit-a-une-date/SKILL.md`: `digest` is not a string",
            ),
        ];
        for (resource, expected) in file_errors {
            let entry = skill_with(|e| e["resources"] = json!([resource]));
            assert_eq!(skill_error(&entry), format!("s: {uri}: {expected}"));
        }
        let twice = skill_with(|e| {
            let first = e["resources"][0].clone();
            e["resources"].as_array_mut().unwrap().push(first);
        });
        assert_eq!(skill_error(&twice), format!("s: {uri}: file `SKILL.md` is listed twice"));
        let mut duplicated = capture("s", &[tool("fr_a")]);
        duplicated.skills = vec![skill("a"), skill("a")];
        assert_eq!(Surface::from_capture(&duplicated).unwrap_err(), "s: duplicate skill `a`");
    }

    #[test]
    fn eras_that_differ_on_skills_fail_with_the_changed_paths() {
        let mut modern = capture("discover 2026-07-28", &[tool("fr_a")]);
        modern.supported_versions = Some(vec!["2026-07-28".into()]);
        modern.skills = vec![skill("a")];
        let legacy = capture("initialize 2025-11-25", &[tool("fr_a")]);
        let error = Surface::from_captures(&[modern, legacy]).unwrap_err();
        assert!(error.ends_with("at /skills/a"), "{error}");
    }

    #[test]
    fn from_lock_reads_the_skills_when_the_key_exists() {
        let mut lock = json!({
            "server_version": "0.1.0",
            "protocol_versions": ["2026-07-28"],
            "capabilities": {"tools": {}},
            "instructions": {"text": "hello", "chars": 5, "sha256": "x"},
            "tools": {"fr_a": {"sha256": "x", "descriptor": {"name": "fr_a"}}},
            "prompts": {}, "resources": {}, "resource_templates": {},
        });
        assert!(Surface::from_lock(&lock).unwrap().skills.is_empty());
        lock["skills"] = json!({"a": {"sha256": "x", "descriptor": {"name": "a"}}});
        assert_eq!(Surface::from_lock(&lock).unwrap().skills["a"], json!({"name": "a"}));
        lock["skills"] = json!([]);
        assert_eq!(Surface::from_lock(&lock).unwrap_err(), "lock: `skills` is not an object");
        lock["skills"] = json!({"a": {}});
        assert_eq!(Surface::from_lock(&lock).unwrap_err(), "lock: `skills.a` has no `descriptor`");
    }

    #[test]
    fn a_descriptor_that_is_not_an_object_is_kept_as_is() {
        assert_eq!(normalize_descriptor(&json!("not an object")), json!("not an object"));
    }
}
