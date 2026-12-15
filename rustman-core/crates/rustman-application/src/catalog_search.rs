//! Bounded metadata matching. Callers supply identities, never payloads or credentials.

pub const MAX_ENTRIES: usize = 10_000;
pub const MAX_RESULTS: usize = 100;
pub const MAX_QUERY_CHARS: usize = 256;

pub fn bounded_label(value: &str) -> String {
    value.chars().filter(|c| !c.is_control()).take(1024).collect()
}

/// Keep the address/path, but omit URL userinfo, query and fragment values.
/// Invalid or unresolved URLs are not indexed as raw text.
pub fn endpoint_label(value: &str) -> String {
    if value.is_empty() { return String::new(); }
    if value.len() > 8192 || value.chars().any(char::is_control) {
        return "[invalid endpoint]".into();
    }
    if value.contains("{{") || value.contains("}}") {
        return "[unresolved endpoint]".into();
    }
    if value.starts_with('/') || (value.starts_with("COM") && value[3..].parse::<u16>().is_ok()) {
        return bounded_label(value.split(['?', '#']).next().unwrap_or_default());
    }
    let explicit_scheme = value.contains("://");
    let candidate = if explicit_scheme { value.into() } else { format!("tcp://{value}") };
    let Ok(mut url) = url::Url::parse(&candidate) else {
        return "[unresolved or invalid endpoint]".into();
    };
    if url.host_str().is_none() { return "[unresolved or invalid endpoint]".into(); }
    let _ = url.set_username("");
    let _ = url.set_password(None);
    url.set_query(None);
    url.set_fragment(None);
    let display = if explicit_scheme { url.as_str() } else { url.as_str().trim_start_matches("tcp://") };
    bounded_label(display)
}

pub struct Metadata {
    all: String,
    protocol: String,
    path: String,
    endpoint: String,
}

impl Metadata {
    pub fn new(name: &str, path: &str, protocol: &str, endpoint: &str) -> Self {
        let name = bounded_label(name).to_lowercase();
        let path = bounded_label(path).to_lowercase();
        let protocol = bounded_label(protocol).to_lowercase();
        let endpoint = endpoint_label(endpoint).to_lowercase();
        Self { all: format!("{name} {path} {protocol} {endpoint}"), protocol, path, endpoint }
    }
}

pub struct Query(Vec<(Field, String)>);
enum Field { Any, Protocol, Path, Endpoint }

impl Query {
    pub fn parse(value: &str) -> Result<Self, &'static str> {
        if value.chars().take(MAX_QUERY_CHARS + 1).count() > MAX_QUERY_CHARS {
            return Err("Search is limited to 256 characters; shorten the query");
        }
        let mut terms = Vec::new();
        for term in value.split_whitespace() {
            let (field, term) = if let Some(term) = term.strip_prefix("protocol:") {
                (Field::Protocol, term)
            } else if let Some(term) = term.strip_prefix("path:") {
                (Field::Path, term)
            } else if let Some(term) = term.strip_prefix("endpoint:") {
                (Field::Endpoint, term)
            } else { (Field::Any, term) };
            if term.is_empty() { return Err("Add a value after protocol:, path: or endpoint:"); }
            terms.push((field, term.to_lowercase()));
        }
        Ok(Self(terms))
    }

    pub fn matches(&self, entry: &Metadata) -> bool {
        self.0.iter().all(|(field, term)| match field {
            Field::Any => &entry.all,
            Field::Protocol => &entry.protocol,
            Field::Path => &entry.path,
            Field::Endpoint => &entry.endpoint,
        }.contains(term))
    }
}
