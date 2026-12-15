//! Small explicit session snapshots. No persistence, execution or secret logging.
use std::time::Duration;

pub(crate) const MAX_BODY_BYTES: usize = 64 * 1024;
const MAX_HEADER_BYTES: usize = 16 * 1024;
pub(crate) const MAX_LINES: usize = 2000;

#[derive(Clone)]
pub struct ResponseBaseline {
    status: u16,
    headers: String,
    body: String,
}

impl ResponseBaseline {
    pub fn json_document(&self) -> Result<crate::json_inspection::JsonDocument, &'static str> {
        crate::json_inspection::JsonDocument::parse(&self.body)
    }

    pub fn compare_json(&self, current: &Self, excluded: &[String]) -> Result<String, &'static str> {
        let structure = self.json_document()?.compare(&current.json_document()?, excluded)?;
        let headers = if self.headers == current.headers { "Unchanged".into() } else {
            similar::TextDiff::configure().timeout(Duration::from_millis(50))
                .diff_lines(&self.headers, &current.headers).unified_diff().context_radius(3)
                .header("baseline/headers", "current/headers").to_string()
        };
        Ok(format!("Status: {} -> {}\nHeaders (retained order):\n{headers}\n\n{structure}", self.status, current.status))
    }

    pub fn capture(
        status: u16,
        headers: &[(String, String)],
        lines: &[String],
        complete_text: bool,
    ) -> Result<Self, &'static str> {
        if !(100..=599).contains(&status) {
            return Err("Receive an HTTP response before capturing a baseline");
        }
        if !complete_text {
            return Err(
                "Comparison requires complete retained text; truncated or image responses are not supported",
            );
        }
        if lines.len() > MAX_LINES
            || lines.iter().map(|line| line.len()).sum::<usize>() + lines.len().saturating_sub(1)
                > MAX_BODY_BYTES
        {
            return Err(
                "Comparison supports at most 64 KiB and 2000 lines per body; no partial baseline was captured",
            );
        }
        if headers.len() > 256
            || headers
                .iter()
                .map(|(name, value)| name.len() + value.len() + 3)
                .sum::<usize>()
                > MAX_HEADER_BYTES
        {
            return Err("Response headers exceed the 16 KiB comparison budget");
        }
        let headers = headers
            .iter()
            .map(|(name, value)| format!("{name}: {value}\n"))
            .collect();
        Ok(Self {
            status,
            headers,
            body: lines.join("\n"),
        })
    }

    /// Upstream timeout may approximate the edit script, not change source text.
    pub fn compare(&self, current: &Self) -> String {
        let diff = |old: &str, new: &str, label: &str| {
            if old == new {
                return "Unchanged\n".into();
            }
            similar::TextDiff::configure()
                .timeout(Duration::from_millis(50))
                .diff_lines(old, new)
                .unified_diff()
                .context_radius(3)
                .header(&format!("baseline/{label}"), &format!("current/{label}"))
                .to_string()
        };
        format!(
            "Status: {} -> {}\n\nHeaders (retained order)\n{}\nBody (exact retained text)\n{}",
            self.status,
            current.status,
            diff(&self.headers, &current.headers, "headers"),
            diff(&self.body, &current.body, "body")
        )
    }
}
