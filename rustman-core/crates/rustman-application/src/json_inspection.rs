//! Bounded read-only JSON structure using upstream serde parsing, never floating-point conversion.
use serde::{
    Deserialize, Deserializer, Serialize,
    de::{MapAccess, Visitor},
};
use serde_json::value::RawValue;
use std::{collections::BTreeMap, fmt};

const MAX_BYTES: usize = 64 * 1024;
const MAX_NODES: usize = 4096;
const MAX_DEPTH: usize = 32;

#[derive(Clone, Serialize)]
#[serde(untagged)]
enum Node {
    Object(BTreeMap<String, Node>),
    Array(Vec<Node>),
    String(String),
    Scalar(Box<RawValue>),
}

struct Object<'a>(Vec<(String, &'a RawValue)>);
impl<'de> Deserialize<'de> for Object<'de> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Entries;
        impl<'de> Visitor<'de> for Entries {
            type Value = Object<'de>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a JSON object")
            }
            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
                let mut entries = Vec::new();
                while let Some(entry) = map.next_entry::<String, &'de RawValue>()? {
                    entries.push(entry);
                }
                Ok(Object(entries))
            }
        }
        deserializer.deserialize_map(Entries)
    }
}

fn node(raw: &RawValue, depth: usize, remaining: &mut usize) -> Result<Node, &'static str> {
    if depth > MAX_DEPTH || *remaining == 0 {
        return Err("JSON exceeds 32 levels or 4096 nodes; use exact text instead");
    }
    *remaining -= 1;
    Ok(match raw.get().as_bytes().first() {
        Some(b'{') => {
            let Object(entries) =
                serde_json::from_str(raw.get()).map_err(|_| "Invalid JSON object")?;
            let mut object = BTreeMap::new();
            for (key, raw) in entries {
                if object.contains_key(&key) {
                    return Err("Duplicate JSON object keys are ambiguous; use exact text instead");
                }
                object.insert(key, node(raw, depth + 1, remaining)?);
            }
            Node::Object(object)
        }
        Some(b'[') => {
            let items: Vec<&RawValue> =
                serde_json::from_str(raw.get()).map_err(|_| "Invalid JSON array")?;
            Node::Array(
                items
                    .into_iter()
                    .map(|item| node(item, depth + 1, remaining))
                    .collect::<Result<_, _>>()?,
            )
        }
        Some(b'"') => {
            Node::String(serde_json::from_str(raw.get()).map_err(|_| "Invalid JSON string")?)
        }
        _ => Node::Scalar(raw.to_owned()),
    })
}

fn tokens(pointer: &str) -> Result<Vec<String>, &'static str> {
    if pointer.len() > 512 {
        return Err("JSON Pointer exceeds 512 bytes");
    }
    if pointer.is_empty() {
        return Ok(Vec::new());
    }
    let Some(pointer) = pointer.strip_prefix('/') else {
        return Err("JSON Pointer must be empty (root) or start with /");
    };
    pointer
        .split('/')
        .map(|part| {
            let mut chars = part.chars();
            let mut decoded = String::new();
            while let Some(ch) = chars.next() {
                if ch == '~' {
                    decoded.push(match chars.next() {
                        Some('0') => '~',
                        Some('1') => '/',
                        _ => return Err("Invalid JSON Pointer escape; use ~0 or ~1"),
                    });
                } else {
                    decoded.push(ch);
                }
            }
            Ok(decoded)
        })
        .collect()
}
fn array_index(token: &str) -> Option<usize> {
    if token.is_empty()
        || (token.len() > 1 && token.starts_with('0'))
        || !token.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    token.parse().ok()
}
fn at_mut<'a>(mut current: &'a mut Node, tokens: &[String]) -> Option<&'a mut Node> {
    for token in tokens {
        current = match current {
            Node::Object(items) => items.get_mut(token)?,
            Node::Array(items) => items.get_mut(array_index(token)?)?,
            _ => return None,
        };
    }
    Some(current)
}

#[derive(Clone)]
pub struct JsonDocument {
    root: Node,
}
pub struct JsonLocation {
    pub pointer: String,
    pub kind: &'static str,
}
pub struct JsonLocations {
    pub entries: Vec<JsonLocation>,
    pub limited: bool,
}

/// Bounded presentation data; the complete exact document remains separate.
pub struct JsonTreeNode {
    pub pointer: String,
    pub label: String,
    pub children: Vec<JsonTreeNode>,
}

pub struct JsonTree {
    pub root: JsonTreeNode,
    pub limited: bool,
}

impl JsonDocument {
    pub fn tree(&self) -> JsonTree {
        fn visit(node: &Node, path: String, name: &str, left: &mut usize,
            bytes: &mut usize, limited: &mut bool) -> Option<JsonTreeNode> {
            if *left == 0 || path.len() > 512 || *bytes + path.len() > 128 * 1024 {
                *limited = true;
                return None;
            }
            *left -= 1;
            *bytes += path.len();
            let summary = match node {
                Node::Object(items) => format!("Object ({} fields)", items.len()),
                Node::Array(items) => format!("Array ({} items)", items.len()),
                Node::String(value) => serde_json::to_string(&value.chars().take(80).collect::<String>()).unwrap_or_default(),
                Node::Scalar(value) => value.get().chars().take(80).collect(),
            };
            let name = serde_json::to_string(&name.chars().take(80).collect::<String>()).unwrap_or_default();
            let label = format!("{name}: {summary}");
            let mut children = Vec::new();
            match node {
                Node::Object(items) => for (key, value) in items {
                    if let Some(child) = visit(value, format!("{path}/{}", key.replace('~', "~0").replace('/', "~1")), key, left, bytes, limited) {
                        children.push(child);
                    }
                },
                Node::Array(items) => for (index, value) in items.iter().enumerate() {
                    if let Some(child) = visit(value, format!("{path}/{index}"), &index.to_string(), left, bytes, limited) {
                        children.push(child);
                    }
                },
                _ => {},
            }
            Some(JsonTreeNode { pointer: path, label, children })
        }
        let mut limited = false;
        let root = visit(&self.root, String::new(), "(root)", &mut 1000, &mut 0, &mut limited)
            .expect("The empty root fits the tree budget");
        JsonTree { root, limited }
    }

    pub fn parse(input: &str) -> Result<Self, &'static str> {
        if input.len() > MAX_BYTES {
            return Err("JSON inspection supports complete text up to 64 KiB");
        }
        let raw: &RawValue = serde_json::from_str(input)
            .map_err(|_| "Invalid or overly nested JSON; use exact text instead")?;
        let mut remaining = MAX_NODES;
        Ok(Self {
            root: node(raw, 0, &mut remaining)?,
        })
    }

    pub fn inspect(&self, pointer: &str) -> Result<String, &'static str> {
        serde_json::to_string_pretty(self.at(pointer)?).map_err(|_| "Cannot render JSON selection")
    }

    /// Strings are decoded once; numeric spellings never pass through floating point.
    pub fn scalar_value(&self, pointer: &str) -> Result<String, &'static str> {
        let value = match self.at(pointer)? {
            Node::String(value) => value.clone(),
            Node::Scalar(value) => value.get().to_string(),
            _ => return Err("Select a string, number, boolean or null; objects and arrays are not variables"),
        };
        if value.len() > 16 * 1024 { return Err("A captured variable is limited to 16 KiB"); }
        Ok(value)
    }

    fn at(&self, pointer: &str) -> Result<&Node, &'static str> {
        let tokens = tokens(pointer)?;
        let mut current = &self.root;
        for token in tokens {
            current = match current {
                Node::Object(items) => items.get(&token),
                Node::Array(items) => array_index(&token).and_then(|index| items.get(index)),
                _ => None,
            }
            .ok_or("JSON Pointer does not exist in this frozen response")?;
        }
        Ok(current)
    }

    pub fn locations(&self) -> JsonLocations {
        fn visit(node: &Node, path: String, bytes: &mut usize, out: &mut JsonLocations) {
            if out.entries.len() >= 1000 || *bytes + path.len() > 128 * 1024 {
                out.limited = true;
                return;
            }
            *bytes += path.len();
            let kind = match node {
                Node::Object(_) => "Object",
                Node::Array(_) => "Array",
                Node::String(_) => "String",
                Node::Scalar(_) => "Scalar",
            };
            out.entries.push(JsonLocation {
                pointer: path.clone(),
                kind,
            });
            match node {
                Node::Object(items) => {
                    for (key, value) in items {
                        visit(
                            value,
                            format!("{path}/{}", key.replace('~', "~0").replace('/', "~1")),
                            bytes,
                            out,
                        );
                    }
                }
                Node::Array(items) => {
                    for (index, value) in items.iter().enumerate() {
                        visit(value, format!("{path}/{index}"), bytes, out);
                    }
                }
                _ => {}
            }
        }
        let mut result = JsonLocations {
            entries: Vec::new(),
            limited: false,
        };
        visit(&self.root, String::new(), &mut 0, &mut result);
        result
    }

    pub fn compare(&self, current: &Self, excluded: &[String]) -> Result<String, &'static str> {
        if excluded.len() > 16 {
            return Err("At most 16 explicit JSON Pointer exclusions are supported");
        }
        let paths = excluded
            .iter()
            .map(|path| tokens(path))
            .collect::<Result<Vec<_>, _>>()?;
        for (index, path) in paths.iter().enumerate() {
            if path.is_empty() {
                return Err("Excluding the entire document is not allowed");
            }
            if paths
                .iter()
                .take(index)
                .any(|other| path.starts_with(other) || other.starts_with(path))
            {
                return Err("Duplicate or overlapping exclusions are not allowed");
            }
        }
        let mut before = self.clone();
        let mut after = current.clone();
        for path in paths {
            for doc in [&mut before, &mut after] {
                let target = at_mut(&mut doc.root, &path).ok_or(
                    "Every exclusion must exist in both snapshots; no exclusion was applied",
                )?;
                *target = Node::Scalar(RawValue::NULL.to_owned());
            }
        }
        let before = before.inspect("")?;
        let after = after.inspect("")?;
        let diff = if before == after {
            "Unchanged structure under the selected rules\n".into()
        } else {
            similar::TextDiff::configure()
                .timeout(std::time::Duration::from_millis(50))
                .diff_lines(&before, &after)
                .unified_diff()
                .context_radius(3)
                .header("baseline/json", "current/json")
                .to_string()
        };
        Ok(format!(
            "Object keys sorted; array order retained. Number spellings remain exact (1 differs from 1.0). Explicit exclusions are replaced by null in both snapshots; indices do not shift.\nExclusions: {}\n\n{diff}",
            if excluded.is_empty() {
                "None".into()
            } else {
                excluded.join(", ")
            }
        ))
    }
}
