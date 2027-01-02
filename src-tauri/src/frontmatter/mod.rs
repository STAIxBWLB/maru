// Public API for editing frontmatter in markdown files while preserving
// YAML key order, comments, and surrounding whitespace. The line-by-line
// strategy in ops.rs is the load-bearing invariant — naive serde_yaml
// round-trip would alphabetize keys and drop comments.

mod ops;
#[cfg(test)]
mod ops_update_tests;
mod yaml;

use serde::de::{Deserializer, Error, IgnoredAny, MapAccess, Visitor};
use serde_yaml::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

pub use ops::update_frontmatter_content;
pub use yaml::{format_yaml_field, FrontmatterValue};

/// A header that `split_yaml` does not see, and what the person can do about it.
/// Without this check a write would put a second header above it.
pub(crate) fn unread_header(content: &str) -> Option<(&str, String)> {
    let text = content.trim_start_matches('\u{feff}');
    let (first, rest) = text.split_once('\n')?;
    if content.starts_with("---\n") || first.trim_end() != "---" {
        return None;
    }
    let line = first.trim_end_matches('\r');
    let causes = [
        (
            text.len() != content.len(),
            "it starts with a byte order mark; save it as UTF-8 without one",
        ),
        (
            line.len() != first.len(),
            "it has CRLF line endings; save it with LF line endings",
        ),
        (
            line != "---",
            "its first line has a space behind \"---\"; remove it and save it",
        ),
    ];
    let named = causes.iter().filter(|cause| cause.0).map(|cause| cause.1);
    let cause = named.collect::<Vec<_>>().join(". Also, ");
    Some((split_fence(rest).map_or(rest, |(header, _)| header), cause))
}

/// The header with its last line break, and what stands behind the line that closes it,
/// from its line break on. `text` starts below the first line; None when no `---` closes
/// the header. Only a line of its own closes it: `---custom: keep` is a property like
/// any other. White space behind the `---` belongs to that line, not to the body.
pub(crate) fn split_fence(text: &str) -> Option<(&str, &str)> {
    let mut end = 0;
    for line in text.split_inclusive('\n') {
        if line.trim_end() == "---" {
            let closing = line.trim_end_matches('\n').len();
            return Some((&text[..end], &text[end + closing..]));
        }
        end += line.len();
    }
    None
}

pub(crate) fn split_yaml(content: &str) -> Result<(&str, &str), &'static str> {
    let after_open = content.strip_prefix("---\n").ok_or("frontmatter_missing")?;
    split_fence(after_open).ok_or("frontmatter_unclosed")
}

pub(crate) fn parse_yaml_mapping(yaml: &str) -> Result<BTreeMap<String, Value>, serde_yaml::Error> {
    let meta = serde_yaml::from_str::<BTreeMap<String, Value>>(yaml)?;
    let mut meta: BTreeMap<_, _> = meta
        .into_iter()
        .map(|(key, value)| (key, json_safe_value(value)))
        .collect();
    for key in GOOGLE_ID_KEYS {
        if let Some(value @ Value::Number(_)) = meta.get_mut(key) {
            // It cannot be read as text when the property is there twice and one of
            // them is a list. The number then stays, so the rest of the header does too.
            if let Ok(spelled) =
                serde_yaml::Deserializer::from_str(yaml).deserialize_map(Spelling(key))
            {
                *value = Value::String(spelled);
            }
        }
    }
    Ok(meta)
}

/// The properties that hold an ID from Google, in both spellings.
const GOOGLE_ID_KEYS: [&str; 8] = [
    "googleTaskId",
    "google_task_id",
    "googleTaskListId",
    "google_task_list_id",
    "calendarEventId",
    "calendar_event_id",
    "calendarId",
    "calendar_id",
];

/// One of these properties is in the header twice. A parse keeps the last one, so an
/// empty line would hide the ID above it.
pub(crate) fn repeats_google_id(yaml: &str) -> bool {
    struct Keys;
    impl<'de> Visitor<'de> for Keys {
        type Value = bool;

        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a mapping")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<bool, A::Error> {
            let mut seen = Vec::new();
            let mut twice = false;
            while let Some((key, _)) = map.next_entry::<String, IgnoredAny>()? {
                if GOOGLE_ID_KEYS.contains(&key.as_str()) {
                    twice |= seen.contains(&key);
                    seen.push(key);
                }
            }
            Ok(twice)
        }
    }
    serde_yaml::Deserializer::from_str(yaml)
        .deserialize_map(Keys)
        .unwrap_or(false)
}

/// Reads one property as it is written. YAML takes an ID such as `0o123456` or
/// `1e5` without quotes for a number, and that number is another ID.
struct Spelling(&'static str);

impl<'de> Visitor<'de> for Spelling {
    type Value = String;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "a mapping with {}", self.0)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<String, A::Error> {
        let mut spelled = None;
        while let Some(key) = map.next_key::<String>()? {
            if key == self.0 {
                spelled = Some(map.next_value()?);
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        spelled.ok_or_else(|| A::Error::missing_field(self.0))
    }
}

/// YAML mappings may carry non-string keys — template placeholders like
/// `date: {{date}}` parse as a flow mapping keyed by another mapping. JSON
/// (the Tauri IPC wire format) requires string keys, so one such entry made
/// the whole `scan_vault` response fail with "key must be a string" and the
/// document list render empty. Coerce every mapping key to a string (and
/// unwrap tags) so frontmatter is always JSON-serializable.
fn json_safe_value(value: Value) -> Value {
    match value {
        Value::Mapping(map) => {
            let mut out = serde_yaml::Mapping::new();
            for (key, val) in map {
                let key = match key {
                    Value::String(s) => s,
                    Value::Bool(b) => b.to_string(),
                    Value::Number(n) => n.to_string(),
                    Value::Null => "null".to_string(),
                    other => serde_yaml::to_string(&other)
                        .unwrap_or_else(|_| "invalid-key".to_string())
                        .trim()
                        .to_string(),
                };
                out.insert(Value::String(key), json_safe_value(val));
            }
            Value::Mapping(out)
        }
        Value::Sequence(seq) => Value::Sequence(seq.into_iter().map(json_safe_value).collect()),
        Value::Tagged(tagged) => json_safe_value(tagged.value),
        other => other,
    }
}

/// Helper to read a file, apply a frontmatter transformation, and write back.
pub fn with_frontmatter<F>(path: &str, transform: F) -> Result<String, String>
where
    F: FnOnce(&str) -> Result<String, String>,
{
    let file_path = Path::new(path);
    if !file_path.exists() {
        return Err(format!("File does not exist: {}", path));
    }

    let content =
        fs::read_to_string(file_path).map_err(|e| format!("Failed to read {}: {}", path, e))?;

    let updated = transform(&content)?;

    fs::write(file_path, &updated).map_err(|e| format!("Failed to write {}: {}", path, e))?;

    Ok(updated)
}

/// Update a single frontmatter property in a markdown file.
#[allow(dead_code)]
pub fn update_frontmatter(
    path: &str,
    key: &str,
    value: FrontmatterValue,
) -> Result<String, String> {
    with_frontmatter(path, |content| {
        update_frontmatter_content(content, key, Some(value.clone()))
    })
}

/// Delete a frontmatter property from a markdown file.
#[allow(dead_code)]
pub fn delete_frontmatter_property(path: &str, key: &str) -> Result<String, String> {
    with_frontmatter(path, |content| {
        update_frontmatter_content(content, key, None)
    })
}

/// Build a complete document with frontmatter from an ordered list of
/// (key, value) pairs and a body. Preserves the authored key order — unlike
/// serde_yaml's BTreeMap serialization which alphabetizes keys. Use this
/// when creating brand new documents; for updates to existing documents
/// use `update_frontmatter_content`.
pub fn build_frontmatter(fields: &[(&str, FrontmatterValue)], body: &str) -> String {
    let mut lines = vec!["---".to_string()];
    for (key, value) in fields {
        lines.extend(format_yaml_field(key, value));
    }
    lines.push("---".to_string());
    let trimmed_body = body.trim_start_matches('\n');
    if trimmed_body.is_empty() {
        format!("{}\n", lines.join("\n"))
    } else {
        format!("{}\n{}", lines.join("\n"), trimmed_body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_with_frontmatter_file_not_found() {
        let result = with_frontmatter("/nonexistent/path/file.md", |c| Ok(c.to_string()));
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("does not exist"));
    }

    #[test]
    fn a_google_id_that_reads_as_a_number_keeps_its_spelling() {
        let yaml = "due: 1\ngoogleTaskId: 0o17 # synced\nnested: {googleTaskId: 5}\ncalendar_event_id: 1e5\ncalendarEventId: '0o17'\ngoogleTaskListId: 007\n";
        let meta = parse_yaml_mapping(yaml).unwrap();
        for (key, spelled) in [
            ("googleTaskId", "0o17"),
            ("calendar_event_id", "1e5"),
            ("calendarEventId", "0o17"),
            ("googleTaskListId", "007"),
        ] {
            assert_eq!(meta[key].as_str(), Some(spelled), "{key}");
        }
        assert_eq!(meta["due"].as_i64(), Some(1));
        let twice = parse_yaml_mapping("due: 1\ngoogleTaskId: [1]\ngoogleTaskId: 5\n").unwrap();
        assert_eq!(twice["due"].as_i64(), Some(1));
        assert_eq!(twice["googleTaskId"].as_i64(), Some(5));
    }

    #[test]
    fn a_google_id_that_is_there_twice_is_found() {
        for key in GOOGLE_ID_KEYS {
            assert!(repeats_google_id(&format!("{key}: a\ndue: 1\n'{key}':\n")));
        }
        for yaml in [
            "googleTaskId: a\ngoogle_task_id: a\n",
            "googleTaskId: a\nnested: {googleTaskId: a}\n",
            "due: 1\ndue: 2\n",
            "",
        ] {
            assert!(!repeats_google_id(yaml), "{yaml}");
        }
    }

    #[test]
    fn test_roundtrip_update_string() {
        let content = "---\nStatus: Draft\n---\n# Test\n";
        let updated = update_frontmatter_content(
            content,
            "Status",
            Some(FrontmatterValue::String("Active".to_string())),
        )
        .unwrap();
        assert!(updated.contains("Status: Active"));
        assert!(!updated.contains("Status: Draft"));
    }

    #[test]
    fn test_roundtrip_update_list() {
        let content = "---\nStatus: Draft\n---\n# Test\n";
        let updated = update_frontmatter_content(
            content,
            "aliases",
            Some(FrontmatterValue::List(vec![
                "A".to_string(),
                "B".to_string(),
            ])),
        )
        .unwrap();
        assert!(updated.contains("aliases:"));
        assert!(updated.contains("- \"A\""));
        assert!(updated.contains("- \"B\""));
    }

    #[test]
    fn test_roundtrip_add_then_delete() {
        let content = "---\nStatus: Draft\n---\n# Test\n";
        let with_owner = update_frontmatter_content(
            content,
            "Owner",
            Some(FrontmatterValue::String("Luca".to_string())),
        )
        .unwrap();
        assert!(with_owner.contains("Owner: Luca"));
        let without_owner = update_frontmatter_content(&with_owner, "Owner", None).unwrap();
        assert!(!without_owner.contains("Owner"));
        assert!(without_owner.contains("Status: Draft"));
    }

    #[test]
    fn test_update_frontmatter_empty_block() {
        let content = "---\n---\n\n# Test\n";
        let result = update_frontmatter_content(
            content,
            "title",
            Some(FrontmatterValue::String("New Title".to_string())),
        );
        assert!(result.is_ok());
        assert!(result.unwrap().contains("title: New Title"));
    }

    #[test]
    fn test_update_frontmatter_block_scalar_writes_and_rewrites() {
        let cases = [
            (
                "---\ntype: Type\n---\n# Project\n",
                "## Objective\n\n## Timeline",
                &["template: |", "  ## Objective", "type: Type"][..],
                &[][..],
            ),
            (
                "---\ntype: Type\ntemplate: |\n  ## Old\n  \n  ## Stuff\ncolor: green\n---\n# Project\n",
                "## New\n\n## Content",
                &["  ## New", "color: green"][..],
                &["## Old"][..],
            ),
        ];

        for (content, template, expected_present, expected_absent) in cases {
            let updated = update_frontmatter_content(
                content,
                "template",
                Some(FrontmatterValue::String(template.to_string())),
            )
            .unwrap();
            for expected in expected_present {
                assert!(updated.contains(expected));
            }
            for unexpected in expected_absent {
                assert!(!updated.contains(unexpected));
            }
        }
    }

    #[test]
    fn test_delete_frontmatter_block_scalar() {
        let content =
            "---\ntype: Type\ntemplate: |\n  ## Heading\n  \n  ## Body\ncolor: green\n---\n# Project\n";
        let updated = update_frontmatter_content(content, "template", None).unwrap();
        assert!(!updated.contains("template"));
        assert!(updated.contains("color: green"));
    }

    #[test]
    fn test_update_frontmatter_no_body_after_closing() {
        let content = "---\ntitle: Old\n---\n";
        let updated = update_frontmatter_content(
            content,
            "title",
            Some(FrontmatterValue::String("New".to_string())),
        )
        .unwrap();
        assert!(updated.contains("title: New"));
        assert!(!updated.contains("title: Old"));
    }

    /// Maru extension: real-world Korean + Chinese frontmatter must round-trip
    /// without alphabetizing keys or losing the trailing newline.
    #[test]
    fn test_roundtrip_korean_chinese_preserves_order() {
        let content = "---\ntitle: 제주한라대학교 RISE 2026\nstatus: 진행중\ntags:\n  - 행정\n  - 학사\nauthor: 이영준 (李永俊)\n---\n# 제주한라대학교\n\n본문 내용...\n";
        let updated = update_frontmatter_content(
            content,
            "status",
            Some(FrontmatterValue::String("완료".to_string())),
        )
        .unwrap();
        // Order preserved: title comes before status, status before tags, tags before author.
        let title_pos = updated.find("title:").unwrap();
        let status_pos = updated.find("status:").unwrap();
        let tags_pos = updated.find("tags:").unwrap();
        let author_pos = updated.find("author:").unwrap();
        assert!(title_pos < status_pos, "title must come before status");
        assert!(status_pos < tags_pos, "status must come before tags");
        assert!(tags_pos < author_pos, "tags must come before author");
        // Korean values intact.
        assert!(updated.contains("제주한라대학교 RISE 2026"));
        assert!(updated.contains("status: 완료"));
        assert!(updated.contains("이영준 (李永俊)"));
        // Body intact.
        assert!(updated.contains("# 제주한라대학교"));
        assert!(updated.contains("본문 내용..."));
        // Trailing newline preserved.
        assert!(updated.ends_with('\n'));
    }

    /// Maru extension: comments inside frontmatter must not be erased on update.
    #[test]
    fn test_roundtrip_preserves_comments() {
        let content = "---\n# Maru metadata block\ntitle: Doc\n# Internal — do not edit\nstatus: draft\n---\n# Doc\n";
        let updated = update_frontmatter_content(
            content,
            "status",
            Some(FrontmatterValue::String("active".to_string())),
        )
        .unwrap();
        assert!(updated.contains("# Maru metadata block"));
        assert!(updated.contains("# Internal — do not edit"));
        assert!(updated.contains("status: active"));
    }
}
