use crate::data::{CellValue, DataTable};
use crate::formats::FormatReader;
use crate::formats::damage;
use crate::formats::json_reader::json_to_table;
use anyhow::Result;
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::LazyLock;

pub struct YamlReader;

impl FormatReader for YamlReader {
    fn name(&self) -> &str {
        "YAML"
    }

    fn extensions(&self) -> &[&str] {
        &["yaml", "yml"]
    }

    fn read_file(&self, path: &Path) -> Result<DataTable> {
        let (content, bad) = damage::read_text(path)?;
        let value: serde_yaml_ng::Value = serde_yaml_ng::from_str(&content)?;
        let json_value = yaml_to_json(&value);
        damage::marked(json_to_table(json_value, path, "YAML"), bad)
    }

    fn supports_write(&self) -> bool {
        true
    }

    fn write_file(&self, path: &Path, table: &DataTable) -> Result<()> {
        crate::formats::refuse_repeated_names(&table.columns, "a YAML")?;
        let content = to_yaml(table)?;
        crate::formats::write_atomically(path, |tmp| Ok(std::fs::write(tmp, content)?))
    }
}

/// Plain words a YAML 1.1 reader (PyYAML, SnakeYAML, Ruby, Go's yaml.v2) reads
/// as another type: `NO` (Norway) is false, `12:30` the number 750, `1_000`
/// is 1000, `2024-01-02` a date. Matching a little more than 1.1 does is
/// harmless, quotes never change what a text is.
static READ_OTHERWISE_BY_1_1: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"^(?:[yYnN]|yes|Yes|YES|no|No|NO|true|True|TRUE|false|False|FALSE",
        r"|on|On|ON|off|Off|OFF|~|null|Null|NULL|=|<<|\.(?:nan|NaN|NAN)",
        r"|[-+]?(?:0b[01_]+|0x[0-9a-fA-F_]+|\.(?:inf|Inf|INF)",
        r"|[0-9][0-9_]*(?::[0-5]?[0-9])*(?:\.[0-9_]*)?(?:[eE][-+]?[0-9]+)?",
        r"|\.[0-9_]+(?:[eE][-+]?[0-9]+)?)",
        r"|[0-9]{4}-[0-9]{1,2}-[0-9]{1,2}(?:(?:[Tt]|[ \t]+)[0-9]{1,2}:[0-9]{2}:[0-9]{2}",
        r"(?:\.[0-9]*)?(?:[ \t]*(?:Z|[-+][0-9]{1,2}(?::[0-9]{2})?))?)?)$",
    ))
    .expect("valid regex")
});

/// Texts serde_yaml_ng must write in a spelling of our choosing: it has no way
/// to ask for quotes, or for none, so each goes in as a placeholder no text of
/// the document holds and the spelling replaces it afterwards.
struct Held {
    stem: String,
    spellings: Vec<String>,
    seen: HashMap<String, usize>,
}

impl Held {
    /// `taken(stem)` says whether some text of the document holds `stem`.
    fn new(taken: impl Fn(&str) -> bool) -> Self {
        let mut stem = String::from("octaq");
        while taken(&stem) {
            stem.push('q');
        }
        Held {
            stem,
            spellings: Vec::new(),
            seen: HashMap::new(),
        }
    }

    fn hold(&mut self, spelling: String) -> String {
        let i = *self.seen.entry(spelling.clone()).or_insert_with(|| {
            self.spellings.push(spelling);
            self.spellings.len() - 1
        });
        format!("{}{i}z", self.stem)
    }

    fn put_back(&self, out: String) -> Result<String> {
        if self.spellings.is_empty() {
            return Ok(out);
        }
        let held = Regex::new(&format!("{}([0-9]+)z", regex::escape(&self.stem)))?;
        Ok(held
            .replace_all(&out, |c: &regex::Captures| {
                self.spellings[c[1].parse::<usize>().unwrap_or_default()].clone()
            })
            .into_owned())
    }
}

fn quoted(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// The table as YAML. serde_yaml_ng writes YAML 1.2, where the words above are
/// text, and leaves them plain, so a 1.1 reader got `false` for Norway. Such a
/// text name or cell is quoted, as PyYAML's own writer quotes it. Dates stay
/// plain: a 1.1 reader taking a date column as dates is right.
/// ponytail: text inside a nested column stays plain, quote it there if asked.
fn to_yaml(table: &DataTable) -> Result<String> {
    use serde_json::Value;
    let text = |cell: &CellValue| match cell {
        CellValue::String(s) => Some(s.clone()),
        CellValue::Time(_) | CellValue::Duration(_) => Some(cell.to_string()),
        _ => None,
    };
    let mut held = Held::new(|stem| {
        table.columns.iter().any(|c| c.name.contains(stem))
            || table
                .rows
                .iter()
                .flatten()
                .chain(table.edits.values())
                .any(|c| text(c).is_some_and(|s| s.contains(stem)))
    });
    let mut hold = |s: String| {
        if READ_OTHERWISE_BY_1_1.is_match(&s) {
            held.hold(quoted(&s))
        } else {
            s
        }
    };
    let keys: Vec<String> = table.columns.iter().map(|c| hold(c.name.clone())).collect();
    let mut records = Vec::with_capacity(table.row_count());
    for row in 0..table.row_count() {
        let mut obj = serde_json::Map::new();
        for (col, key) in keys.iter().enumerate() {
            let cell = table.get(row, col).cloned().unwrap_or(CellValue::Null);
            let value = match text(&cell) {
                Some(s) => Value::String(hold(s)),
                None => crate::formats::json_reader::cell_to_json_value(&cell),
            };
            obj.insert(key.clone(), value);
        }
        records.push(Value::Object(obj));
    }
    held.put_back(serde_yaml_ng::to_string(&Value::Array(records))?)
}

/// The document of the JSON/YAML tree and graph as YAML, after an edit there.
/// `before` is the text the document was read from. A text a YAML 1.1 reader
/// would read as another type is quoted, as [`to_yaml`] quotes it, except
/// where `before` wrote it bare: in an Ansible play `become: yes` means true,
/// and quoting it would make it text. So `'NO'` stays quoted and `yes` stays
/// bare. `renamed` is the (old, new) path of a key the edit renamed, so what
/// stood under it keeps its spelling.
/// ponytail: comments, anchors and tags of `before` are still lost, since the
/// whole document is written again; editing the text in place would keep them.
pub fn tree_to_yaml(
    value: &serde_json::Value,
    before: &str,
    renamed: Option<(&str, &str)>,
) -> Result<String> {
    let mut bare = bare_places(before);
    if let Some((old, new)) = renamed {
        for set in [&mut bare.keys, &mut bare.values] {
            *set = std::mem::take(set)
                .into_iter()
                .map(|p| match below(&p, old) {
                    Some(rest) => format!("{new}{rest}"),
                    None => p,
                })
                .collect();
        }
    }
    let mut held = Held::new(|stem| holds(value, stem));
    let spelled = spell(value, "", &bare, &mut held);
    held.put_back(serde_yaml_ng::to_string(&spelled)?)
}

/// Whether a key or text anywhere in `value` holds `stem`.
fn holds(value: &serde_json::Value, stem: &str) -> bool {
    match value {
        serde_json::Value::String(s) => s.contains(stem),
        serde_json::Value::Array(a) => a.iter().any(|v| holds(v, stem)),
        serde_json::Value::Object(m) => m.iter().any(|(k, v)| k.contains(stem) || holds(v, stem)),
        _ => false,
    }
}

/// `value` with every key and text a YAML 1.1 reader would retype held in the
/// spelling it gets: bare where the text read before had it bare, else quoted.
fn spell(value: &serde_json::Value, path: &str, bare: &Bare, held: &mut Held) -> serde_json::Value {
    use crate::data::json_util::{child_path, index_path};
    use serde_json::Value;
    match value {
        // A text bare where `before` had one stays bare only while it still
        // reads back as text, or an edit to `true` would become a boolean.
        Value::String(s) => Value::String(spell_text(
            s,
            bare.values.contains(path) && reads_as_text(s),
            held,
        )),
        Value::Array(a) => Value::Array(
            a.iter()
                .enumerate()
                .map(|(i, v)| spell(v, &index_path(path, i), bare, held))
                .collect(),
        ),
        // A key bare in `before` stays bare whatever it reads as: `200:` and
        // `true:` were a number and a boolean there.
        Value::Object(m) => Value::Object(
            m.iter()
                .map(|(k, v)| {
                    let p = child_path(path, k);
                    let key = spell_text(k, bare.keys.contains(&p), held);
                    (key, spell(v, &p, bare, held))
                })
                .collect(),
        ),
        other => other.clone(),
    }
}

fn spell_text(s: &str, stays_bare: bool, held: &mut Held) -> String {
    if !READ_OTHERWISE_BY_1_1.is_match(s) {
        return s.to_string();
    }
    held.hold(if stays_bare { s.to_string() } else { quoted(s) })
}

/// Whether `s` written bare reads back as the same text in YAML 1.2.
fn reads_as_text(s: &str) -> bool {
    matches!(serde_yaml_ng::from_str(s), Ok(serde_yaml_ng::Value::String(t)) if t == s)
}

/// The rest of `path` after `top` when `path` is `top` or lies below it.
fn below<'p>(path: &'p str, top: &str) -> Option<&'p str> {
    path.strip_prefix(top)
        .filter(|rest| rest.is_empty() || rest.starts_with(['.', '[']))
}

/// The places, by the tree's paths, where a text was written bare that a YAML
/// 1.1 reader takes for another type; keys apart from values, since a key and
/// its value share a path.
#[derive(Default)]
struct Bare {
    keys: HashSet<String>,
    values: HashSet<String>,
}

/// [`Bare`] for `content`. serde_yaml_ng keeps no quotes, so yaml-rust (in the
/// program already, for syntect) reads them. Empty when it cannot read
/// `content`: everything such is then quoted.
fn bare_places(content: &str) -> Bare {
    let mut walk = Walk::default();
    let mut parser = yaml_rust::parser::Parser::new(content.chars());
    match parser.load(&mut walk, false) {
        Ok(()) => walk.bare,
        Err(_) => Bare::default(),
    }
}

/// A key that is no plain text (a mapping, an alias): its place matches none
/// of the tree's.
const NO_KEY: &str = "\u{0}";

enum Frame {
    Map { path: String, key: Option<String> },
    Seq { path: String, next: usize },
}

#[derive(Default)]
struct Walk {
    stack: Vec<Frame>,
    bare: Bare,
    /// Where each anchored node stands, for the copies its aliases become.
    anchors: HashMap<usize, String>,
}

impl Walk {
    /// The path of the node that starts now; `None` when it is a key.
    fn place(&mut self) -> Option<String> {
        use crate::data::json_util::{child_path, index_path};
        match self.stack.last_mut() {
            None => Some(String::new()),
            Some(Frame::Seq { path, next }) => {
                *next += 1;
                Some(index_path(path, *next - 1))
            }
            Some(Frame::Map { path, key }) => key.take().map(|k| child_path(path, &k)),
        }
    }

    /// A key that is no plain text: give its value a place no path has.
    fn odd_key(&mut self) -> String {
        if let Some(Frame::Map { key, .. }) = self.stack.last_mut() {
            *key = Some(NO_KEY.to_string());
        }
        NO_KEY.to_string()
    }

    /// An alias becomes a copy of its anchor's node in the tree: its bare
    /// places are copied too.
    fn copy_anchor(&mut self, id: usize, to: &str) {
        let Some(from) = self.anchors.get(&id).filter(|f| !f.is_empty()) else {
            return;
        };
        for set in [&mut self.bare.keys, &mut self.bare.values] {
            let copies: Vec<String> = set
                .iter()
                .filter_map(|p| below(p, from).map(|rest| format!("{to}{rest}")))
                .collect();
            set.extend(copies);
        }
    }
}

impl yaml_rust::parser::MarkedEventReceiver for Walk {
    fn on_event(&mut self, event: yaml_rust::Event, _: yaml_rust::scanner::Marker) {
        use yaml_rust::Event;
        let bare_word = |style: yaml_rust::scanner::TScalarStyle, text: &str| {
            style == yaml_rust::scanner::TScalarStyle::Plain && READ_OTHERWISE_BY_1_1.is_match(text)
        };
        match event {
            Event::Scalar(text, style, anchor, _) => match self.place() {
                Some(path) => {
                    if bare_word(style, &text) {
                        self.bare.values.insert(path.clone());
                    }
                    if anchor > 0 {
                        self.anchors.insert(anchor, path);
                    }
                }
                None => {
                    if let Some(Frame::Map { path, key }) = self.stack.last_mut() {
                        if bare_word(style, &text) {
                            let place = crate::data::json_util::child_path(path, &text);
                            self.bare.keys.insert(place);
                        }
                        *key = Some(text);
                    }
                }
            },
            Event::MappingStart(anchor) | Event::SequenceStart(anchor) => {
                let path = self.place().unwrap_or_else(|| self.odd_key());
                if anchor > 0 {
                    self.anchors.insert(anchor, path.clone());
                }
                self.stack.push(if matches!(event, Event::MappingStart(_)) {
                    Frame::Map { path, key: None }
                } else {
                    Frame::Seq { path, next: 0 }
                });
            }
            Event::Alias(id) => match self.place() {
                Some(path) => self.copy_anchor(id, &path),
                None => {
                    self.odd_key();
                }
            },
            Event::MappingEnd | Event::SequenceEnd => {
                self.stack.pop();
            }
            _ => {}
        }
    }
}

pub fn yaml_to_json(value: &serde_yaml_ng::Value) -> serde_json::Value {
    match value {
        serde_yaml_ng::Value::Null => serde_json::Value::Null,
        serde_yaml_ng::Value::Bool(b) => serde_json::Value::Bool(*b),
        serde_yaml_ng::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                serde_json::json!(i)
            } else if let Some(f) = n.as_f64() {
                serde_json::json!(f)
            } else {
                serde_json::Value::String(n.to_string())
            }
        }
        serde_yaml_ng::Value::String(s) => serde_json::Value::String(s.clone()),
        serde_yaml_ng::Value::Sequence(seq) => {
            serde_json::Value::Array(seq.iter().map(yaml_to_json).collect())
        }
        serde_yaml_ng::Value::Mapping(map) => {
            let obj: serde_json::Map<String, serde_json::Value> = map
                .iter()
                .map(|(k, v)| {
                    // A key written as a number or a boolean is named by
                    // its text: `200:` is `200`, never `Number(200)`.
                    let key = match k {
                        serde_yaml_ng::Value::String(s) => s.clone(),
                        serde_yaml_ng::Value::Number(n) => n.to_string(),
                        serde_yaml_ng::Value::Bool(b) => b.to_string(),
                        serde_yaml_ng::Value::Null => "null".to_string(),
                        _ => format!("{:?}", k),
                    };
                    (key, yaml_to_json(v))
                })
                .collect();
            serde_json::Value::Object(obj)
        }
        serde_yaml_ng::Value::Tagged(tagged) => yaml_to_json(&tagged.value),
    }
}

#[cfg(test)]
#[path = "yaml_reader_tests.rs"]
mod tests;
