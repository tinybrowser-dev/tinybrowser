use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::services;
use crate::wrapper::Wrapper;

pub use wpt_report::Kind;

#[derive(Clone, Debug)]
pub struct TestCase {
    pub relative: String,
    pub kind: Kind,
    pub long_timeout: bool,
    pub refs: Vec<Reference>,
    pub fuzzy: Option<Fuzzy>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reference {
    pub relative: String,
    pub source: String,
    pub relation: Relation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Relation {
    Match,
    Mismatch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fuzzy {
    pub max_difference: u8,
    pub total_pixels: u64,
}

impl TestCase {
    #[must_use]
    pub fn id(&self) -> String {
        format!("/{}", self.relative)
    }
}

pub struct Selection {
    pub offset: usize,
    pub limit: usize,
    pub shard: Option<(usize, usize)>,
    pub exclude: Vec<String>,
}

pub fn select(root: &Path, paths: &[String], selection: &Selection) -> io::Result<Vec<TestCase>> {
    let manifest = read_manifest(root)?;
    let mut selected: Vec<Item> = Vec::new();
    for kind in ["testharness", "crashtest", "reftest"] {
        let Some(tree) = manifest.get("items").and_then(|items| items.get(kind)) else {
            continue;
        };
        walk(tree, "", &mut |path, leaf| {
            if kind == "reftest" {
                collect_reftest(root, path, leaf, paths, &mut selected);
            } else {
                collect_leaf(root, path, leaf, kind, paths, &mut selected);
            }
        });
    }
    selected.sort_by(|left, right| left.relative.cmp(&right.relative));
    selected.dedup_by(|left, right| left.relative == right.relative);
    if let Some((index, count)) = selection.shard {
        selected.retain(|item| chunk_of_source(&item.source, count) == index);
    }
    selected.retain(|item| item.kind != Kind::Testdriver);
    if selected.is_empty() {
        return Err(io::Error::other(format!(
            "no manifest test matches {}",
            paths.join(", ")
        )));
    }
    if !selection.exclude.is_empty() {
        selected.retain(|item| !excluded(&item.relative, &selection.exclude));
    }
    let mut cases = Vec::new();
    for item in selected
        .into_iter()
        .skip(selection.offset)
        .take(selection.limit)
    {
        cases.push(item.materialize());
    }
    Ok(cases)
}

fn excluded(relative: &str, prefixes: &[String]) -> bool {
    prefixes.iter().any(|prefix| {
        let prefix = prefix.trim_matches('/');
        relative == prefix || relative.starts_with(&format!("{prefix}/"))
    })
}

fn chunk_of_source(source: &str, count: usize) -> usize {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in source.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    usize::try_from(hash % u64::try_from(count).unwrap_or(u64::MAX)).unwrap_or(0)
}

struct Item {
    relative: String,
    source: String,
    kind: Kind,
    long_timeout: bool,
    refs: Vec<Reference>,
    fuzzy: Option<Fuzzy>,
}

impl Item {
    fn materialize(self) -> TestCase {
        TestCase {
            relative: self.relative,
            kind: self.kind,
            long_timeout: self.long_timeout,
            refs: self.refs,
            fuzzy: self.fuzzy,
        }
    }
}

fn read_manifest(root: &Path) -> io::Result<Value> {
    let path = root.join("MANIFEST.json");
    let bytes = fs::read(&path).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!(
                "cannot read {}: {error} (run `cli.py manifest` to build it)",
                path.display()
            ),
        )
    })?;
    serde_json::from_slice(&bytes).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{}: {error}", path.display()),
        )
    })
}

fn walk(node: &Value, prefix: &str, visit: &mut impl FnMut(&str, &Value)) {
    let Some(entries) = node.as_object() else {
        return;
    };
    for (name, value) in entries {
        let path = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        if value.is_object() {
            walk(value, &path, visit);
        } else {
            visit(&path, value);
        }
    }
}

fn collect_leaf(
    root: &Path,
    path: &str,
    leaf: &Value,
    kind: &str,
    paths: &[String],
    selected: &mut Vec<Item>,
) {
    let Some(entries) = leaf.as_array() else {
        return;
    };
    for entry in entries.iter().skip(1) {
        let Some(entry) = entry.as_array() else {
            continue;
        };
        if entry.len() < 2 {
            continue;
        }
        let empty = Map::new();
        let props = entry.last().and_then(Value::as_object).unwrap_or(&empty);
        if props.contains_key("jsshell") {
            continue;
        }
        let url = entry[0].as_str().unwrap_or(path);
        if services::needs_websocket_h3(url) {
            continue;
        }
        let url_path = url.split('?').next().unwrap_or(url);
        let source = match Wrapper::for_url(url_path) {
            Some((_wrapper, source)) => source,
            None => url_path.trim_start_matches('/').to_owned(),
        };
        if !matches_requested(paths, &source, url_path) {
            continue;
        }
        if !root.join(&source).is_file() {
            continue;
        }
        let kind = match kind {
            "crashtest" => Kind::Crashtest,
            _ if props.get("testdriver").and_then(Value::as_bool) == Some(true) => Kind::Testdriver,
            _ => Kind::Testharness,
        };
        selected.push(Item {
            relative: url.trim_start_matches('/').to_owned(),
            source,
            kind,
            long_timeout: props.get("timeout").and_then(Value::as_str) == Some("long"),
            refs: Vec::new(),
            fuzzy: None,
        });
    }
}

// https://web-platform-tests.org/writing-tests/reftests.html
fn collect_reftest(
    root: &Path,
    path: &str,
    leaf: &Value,
    paths: &[String],
    selected: &mut Vec<Item>,
) {
    let Some(entries) = leaf.as_array() else {
        return;
    };
    for entry in entries.iter().skip(1) {
        let Some(entry) = entry.as_array() else {
            continue;
        };
        if entry.len() < 2 {
            continue;
        }
        let extras = entry.get(2).and_then(Value::as_object);
        let long_timeout = entry.first().and_then(Value::as_str) == Some("long")
            || extras
                .and_then(|extras| extras.get("timeout"))
                .and_then(Value::as_str)
                == Some("long");
        let mut refs = Vec::new();
        for pair in entry[1].as_array().into_iter().flatten() {
            let Some(pair) = pair.as_array() else {
                continue;
            };
            if pair.len() < 2 {
                continue;
            }
            let Some(url) = pair[0].as_str() else {
                continue;
            };
            let Some(relation) = pair[1].as_str().and_then(|relation| match relation {
                "==" => Some(Relation::Match),
                "!=" => Some(Relation::Mismatch),
                _ => None,
            }) else {
                continue;
            };
            let source = url.trim_start_matches('/').to_owned();
            refs.push(Reference {
                relative: source.clone(),
                source,
                relation,
            });
        }
        if refs.is_empty() {
            continue;
        }
        if !matches_requested(paths, path, path) || !root.join(path).is_file() {
            continue;
        }
        let kind = if extras
            .and_then(|extras| extras.get("testdriver"))
            .and_then(Value::as_bool)
            == Some(true)
        {
            Kind::Testdriver
        } else {
            Kind::Reftest
        };
        selected.push(Item {
            relative: path.to_owned(),
            source: path.to_owned(),
            kind,
            long_timeout,
            refs,
            fuzzy: extras.and_then(parse_fuzzy),
        });
    }
}

fn parse_fuzzy(extras: &Map<String, Value>) -> Option<Fuzzy> {
    for entry in extras.get("fuzzy")?.as_array()? {
        let Some(pair) = entry.as_array() else {
            continue;
        };
        if pair.len() < 2 || !pair[0].is_null() {
            continue;
        }
        let Some(ranges) = pair[1].as_array() else {
            continue;
        };
        if ranges.len() < 2 {
            continue;
        }
        let max_difference = u8::try_from(range_max(&ranges[0])?.min(255)).ok()?;
        return Some(Fuzzy {
            max_difference,
            total_pixels: range_max(&ranges[1])?,
        });
    }
    None
}

fn range_max(value: &Value) -> Option<u64> {
    match value {
        Value::Number(number) => number.as_u64(),
        Value::Array(items) => items.last().and_then(Value::as_u64),
        _ => None,
    }
}

fn matches_requested(paths: &[String], source: &str, url_path: &str) -> bool {
    let url_path = url_path.trim_start_matches('/');
    paths.iter().any(|request| {
        let request = request
            .trim_start_matches('/')
            .split('?')
            .next()
            .unwrap_or("")
            .trim_end_matches('/');
        request.is_empty()
            || [source, url_path].iter().any(|candidate| {
                *candidate == request || candidate.starts_with(&format!("{request}/"))
            })
    })
}

#[must_use]
pub fn default_root() -> PathBuf {
    PathBuf::from("third_party/wpt")
}
