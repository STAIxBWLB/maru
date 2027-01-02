// Line-by-line frontmatter editor that preserves YAML key order, comments,
// and surrounding whitespace. This is the load-bearing invariant for
// editing existing markdown vaults (Obsidian, work/, vault/) without
// mangling on first save.

use super::yaml::{format_yaml_field, format_yaml_key, FrontmatterValue};
use serde::de::{Deserialize, Deserializer, MapAccess, Visitor};
use serde_yaml::Value;
use std::collections::HashSet;
use std::marker::PhantomData;

/// Neither blank nor a comment.
fn has_text(line: &str) -> bool {
    let line = line.trim_start();
    !line.is_empty() && !line.starts_with('#')
}

/// The indentation of the keys of the note itself.
fn root_indent<'a>(lines: &[FrontmatterLine<'a>]) -> &'a str {
    lines
        .iter()
        .find(|line| has_text(line.0))
        .map_or("", |line| {
            &line.0[..line.0.len() - line.0.trim_start_matches(' ').len()]
        })
}

/// Every property as YAML reads it, also one whose name is there twice. A map with
/// text keys would show two different headers as the same one.
struct Properties<K>(PhantomData<K>);

impl<'de, K: Deserialize<'de>> Visitor<'de> for Properties<K> {
    type Value = Vec<(K, Value)>;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("the properties of a note")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut all = Vec::new();
        while let Some(property) = map.next_entry()? {
            all.push(property);
        }
        Ok(all)
    }
}

/// The key as the person sees it, the key as YAML reads it, and the value. A number
/// and its text look the same but are two keys.
type Property = (String, Value, Value);

#[cfg(test)]
thread_local! {
    pub(super) static HEADER_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// None when YAML cannot read the header.
fn properties(header: &str) -> Option<Vec<Property>> {
    #[cfg(test)]
    HEADER_READS.with(|reads| reads.set(reads.get() + 1));
    if !header.lines().any(has_text) {
        return Some(Vec::new());
    }
    fn read<K: serde::de::DeserializeOwned>(header: &str) -> Option<Vec<(K, Value)>> {
        let header = serde_yaml::Deserializer::from_str(header);
        header.deserialize_map(Properties(PhantomData)).ok()
    }
    let names = read::<String>(header)?.into_iter();
    let all = names.zip(read::<Value>(header)?);
    Some(
        all.map(|((name, _), (key, value))| (name, key, value))
            .collect(),
    )
}

/// Take the property out and return its keys: none when it is not there, two when it
/// is there twice.
fn take(all: &mut Vec<Property>, name: &str) -> Vec<Value> {
    let (taken, kept) = std::mem::take(all)
        .into_iter()
        .partition(|property| property.0 == name);
    *all = kept;
    let taken: Vec<Property> = taken;
    taken.into_iter().map(|(_, key, _)| key).collect()
}

/// Check if a line continues the previous key's value (list item, deeper line,
/// block scalar content, or blank line inside a block scalar).
fn is_value_continuation(line: FrontmatterLine<'_>, indent: &str) -> bool {
    let Some(line) = line.0.strip_prefix(indent) else {
        return line.0.trim().is_empty();
    };
    line.is_empty() || line.starts_with([' ', '\t']) || line == "-" || line.starts_with("- ")
}

/// Also a comment line that stands further out, when the value goes on below it.
fn continues_value(lines: &[FrontmatterLine<'_>], at: usize, indent: &str) -> bool {
    is_value_continuation(lines[at], indent)
        || lines[at].0.trim_start().starts_with('#')
            && lines[at..]
                .iter()
                .find(|line| has_text(line.0))
                .is_some_and(|line| is_value_continuation(*line, indent))
}

/// The comment on each line: from its first `#` that is not part of a name or a value.
/// In a block scalar or a quoted text it is. None when YAML does not tell.
fn comments<'a>(lines: &[FrontmatterLine<'a>]) -> Option<Vec<Option<&'a str>>> {
    let header: Vec<&str> = lines.iter().map(|line| line.0).collect();
    let header = header.join("\n") + "\n";
    // A number behind each `#`, so that one read answers for all of them. The letter in
    // front of it is neither in the header nor in what YAML makes of it: a quoted text
    // can spell a letter as an escape.
    let plain = format!("{:?}", properties(&header)?);
    let mark = ('가'..='힣').find(|mark| !header.contains(*mark) && !plain.contains(*mark))?;
    let mut marked = String::new();
    for (i, part) in header.split('#').enumerate() {
        if i > 0 {
            marked += &format!("#{mark}{i}_");
        }
        marked += part;
    }
    let read = format!("{:?}", properties(&marked)?);
    let in_text: HashSet<&str> = read
        .split(mark)
        .skip(1)
        .filter_map(|text| text.split('_').next())
        .collect();
    let mut i = 0;
    let of_line = lines.iter().map(|line| {
        let mut comment = None;
        for (start, _) in line.0.match_indices('#') {
            i += 1;
            if comment.is_none() && !in_text.contains(i.to_string().as_str()) {
                comment = Some(&line.0[start..]);
            }
        }
        comment
    });
    Some(of_line.collect())
}

#[derive(Clone, Copy)]
enum SystemKey {
    Icon,
    Order,
    SidebarLabel,
    Sort,
}

impl SystemKey {
    fn canonical(self) -> &'static str {
        match self {
            Self::Icon => "_icon",
            Self::Order => "_order",
            Self::SidebarLabel => "_sidebar_label",
            Self::Sort => "_sort",
        }
    }

    fn legacy_aliases(self) -> &'static [&'static str] {
        match self {
            Self::Icon => &["icon"],
            Self::Order => &["order"],
            Self::SidebarLabel => &["sidebar_label", "sidebar label"],
            Self::Sort => &["sort"],
        }
    }
}

#[derive(Clone, Copy)]
struct DocumentText<'a>(&'a str);

#[derive(Clone, Copy)]
struct FrontmatterLine<'a>(&'a str);

#[derive(Clone, Copy)]
struct PropertyKey<'a>(&'a str);

impl<'a> PropertyKey<'a> {
    fn as_str(self) -> &'a str {
        self.0
    }
}

#[derive(Clone, Copy)]
struct FieldUpdate<'a> {
    key: PropertyKey<'a>,
    value: Option<&'a FrontmatterValue>,
}

impl<'a> FieldUpdate<'a> {
    /// Only a key of the note itself, which stands at `indent`. A deeper line
    /// belongs to the value above it.
    fn matches_line(self, line: FrontmatterLine<'_>, indent: &str) -> bool {
        let key = self.key.as_str();
        let Some(line) = line.0.strip_prefix(indent) else {
            return false;
        };
        let quoted = [format!("\"{key}\""), format!("'{key}'")];
        [key.to_string(), format_yaml_key(key)]
            .iter()
            .chain(&quoted)
            .filter_map(|key| {
                line.strip_prefix(key.as_str())?
                    .trim_start()
                    .strip_prefix(':')
            })
            .any(|value| value.is_empty() || value.starts_with([' ', '\t']))
    }

    fn lines_at(self, indent: &str, value: &FrontmatterValue) -> Vec<String> {
        let field = format_yaml_field(self.key.as_str(), value).join("\n");
        let at = |line: &str| match line {
            "" => String::new(),
            line => format!("{indent}{line}"),
        };
        field.split('\n').map(at).collect()
    }

    fn prepend_to(self, content: DocumentText<'_>) -> String {
        let field_lines =
            format_yaml_field(self.key.as_str(), self.value.expect("value must exist"));
        format!("---\n{}\n---\n{}", field_lines.join("\n"), content.0)
    }

    /// The new header, and whether the key was found. A key that the lines do not
    /// have is added at the end. Other lines keep the line ending of `raw`.
    fn apply_to_lines(
        self,
        lines: &[FrontmatterLine<'_>],
        raw: &[&str],
        comments: Option<&[Option<&str>]>,
    ) -> (String, bool) {
        let indent = root_indent(lines);
        let mut new_lines: Vec<String> = Vec::new();
        let mut found_key = false;
        let mut i = 0;

        while i < lines.len() {
            let Some(comments) = comments.filter(|_| self.matches_line(lines[i], indent)) else {
                new_lines.push(raw[i].to_string());
                i += 1;
                continue;
            };

            found_key = true;
            // A comment that stays keeps the line ending of its line.
            let kept_from = |at: usize| {
                let ending = if raw[at].ends_with("\r\n") {
                    "\r\n"
                } else {
                    "\n"
                };
                comments[at].map(|text| (text, ending))
            };
            let mut behind = kept_from(i);
            i += 1;
            let mut below = Vec::new();
            while i < lines.len() && continues_value(lines, i, indent) {
                below.extend(kept_from(i));
                i += 1;
            }
            if let Some(v) = self.value {
                let mut field = self.lines_at(indent, v);
                if let Some((text, _)) = behind.take() {
                    field[0] = format!("{} {text}", field[0].trim_end());
                }
                new_lines.extend(field.iter().map(|line| format!("{line}\n")));
            }
            // Any deeper, a comment could become text of the value above it.
            let kept = behind.into_iter().chain(below);
            new_lines.extend(kept.map(|(text, ending)| format!("{indent}{text}{ending}")));
        }

        if let (false, Some(v)) = (found_key, self.value) {
            let field = self.lines_at(indent, v);
            new_lines.extend(field.iter().map(|line| format!("{line}\n")));
        }

        (new_lines.concat(), found_key)
    }

    fn apply_to_content(self, content: DocumentText<'_>) -> Result<String, String> {
        let key = self.key.as_str();
        if let Some((header, cause)) = super::unread_header(content.0) {
            if self.value.is_none() && !header.contains(key) {
                return Ok(content.0.to_string());
            }
            return Err(format!("header_unsafe: Maru cannot read the header of this note, so \"{key}\" was not changed and nothing was saved: {cause}. Then try again"));
        }
        if !content.0.starts_with("---\n") {
            return match self.value {
                Some(_) => Ok(self.prepend_to(content)),
                None => Ok(content.0.to_string()),
            };
        }

        let (fm_content, _) = super::split_yaml(content.0)
            .map_err(|_| "Malformed frontmatter: no closing ---".to_string())?;
        // One empty line is what the last property left behind; see the end.
        let lines: Vec<FrontmatterLine<'_>> = match fm_content {
            "\n" => Vec::new(),
            _ => fm_content.lines().map(FrontmatterLine).collect(),
        };
        // The lines are edited, but YAML says what they mean.
        let Some(mut before) = properties(fm_content) else {
            if self.value.is_none() && !fm_content.contains(key) {
                return Ok(content.0.to_string());
            }
            return Err(format!("header_unsafe: the header of this note is not valid YAML, so Maru cannot change \"{key}\" without a risk for the other properties, and nothing was saved. Correct the header, with one \"key: value\" on each line, then try again"));
        };
        let taken = take(&mut before, key);
        if taken.iter().any(|other| *other != taken[0]) {
            return Err(format!("header_unsafe: the header of this note has \"{key}\" as a number and as a text, so Maru cannot say which one to change, and nothing was saved. Rename one of them, then try again"));
        }
        let known = !taken.is_empty();
        if !known && self.value.is_none() {
            return Ok(content.0.to_string());
        }
        let raw: Vec<&str> = fm_content.split_inclusive('\n').collect();
        let comments = known.then(|| comments(&lines));
        let unclear = comments == Some(None);
        let (new_fm, found) = self.apply_to_lines(&lines, &raw, comments.flatten().as_deref());
        let safe = !unclear
            && properties(&new_fm).is_some_and(|mut after| {
                take(&mut after, key).is_empty() == self.value.is_none() && after == before
            });
        if !safe || found != known {
            return Err(format!("header_unsafe: Maru cannot change \"{key}\" in the header of this note without damage to another property, so nothing was saved. Write the header with one \"key: value\" on each line, then try again"));
        }
        // Not every reader of a header takes a second line `---` for its end.
        let gap = if new_fm.is_empty() { "\n" } else { "" };
        let closing_and_body = &content.0["---\n".len() + fm_content.len()..];
        Ok(format!("---\n{new_fm}{gap}{closing_and_body}"))
    }
}

fn canonical_system_key(key: PropertyKey<'_>) -> Option<SystemKey> {
    match key
        .as_str()
        .trim()
        .to_ascii_lowercase()
        .replace(' ', "_")
        .as_str()
    {
        "_icon" | "icon" => Some(SystemKey::Icon),
        "_order" | "order" => Some(SystemKey::Order),
        "_sidebar_label" | "sidebar_label" | "sidebar label" => Some(SystemKey::SidebarLabel),
        "_sort" | "sort" => Some(SystemKey::Sort),
        _ => None,
    }
}

/// Internal function to update frontmatter content
pub fn update_frontmatter_content(
    content: &str,
    key: &str,
    value: Option<FrontmatterValue>,
) -> Result<String, String> {
    let update = FieldUpdate {
        key: PropertyKey(key),
        value: value.as_ref(),
    };
    let Some(system_key) = canonical_system_key(update.key) else {
        return update.apply_to_content(DocumentText(content));
    };

    let mut updated = content.to_string();
    for alias in system_key.legacy_aliases() {
        updated = FieldUpdate {
            key: PropertyKey(alias),
            value: None,
        }
        .apply_to_content(DocumentText(&updated))?;
    }

    FieldUpdate {
        key: PropertyKey(system_key.canonical()),
        value: update.value,
    }
    .apply_to_content(DocumentText(&updated))
}
