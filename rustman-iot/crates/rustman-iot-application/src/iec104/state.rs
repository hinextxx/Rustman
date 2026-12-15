//! UI-independent admission and stale-result policy for IEC104 workspaces.
use rustman_iot_api::iec104::{Iec104LinkState, Iec104Snapshot};

#[derive(Clone, Debug, Default)]
pub struct Iec104Activity {
    pub link: Iec104LinkState,
    action: Option<String>,
    refresh: Option<String>,
}

impl Iec104Activity {
    pub fn connected(&self) -> bool {
        self.link == Iec104LinkState::Connected
    }
    pub fn action_pending(&self) -> bool {
        self.action.is_some()
    }
    pub fn connection_changed(&mut self, connected: bool) {
        self.link = if connected {
            Iec104LinkState::Connected
        } else {
            Iec104LinkState::Disconnected
        };
        self.action = None;
        self.refresh = None;
    }
    pub fn fail(&mut self) {
        self.connection_changed(false);
        self.link = Iec104LinkState::Failed;
    }
    pub fn begin_connection(&mut self, request_id: String) -> bool {
        if self.action_pending() {
            return false;
        }
        self.link = if self.connected() {
            Iec104LinkState::Disconnecting
        } else {
            Iec104LinkState::Connecting
        };
        self.refresh = None;
        self.action = Some(request_id);
        true
    }
    pub fn begin_action(&mut self, request_id: String) -> bool {
        if !self.connected() || self.action_pending() {
            return false;
        }
        // A queued older refresh must never clear the new operation or replace its result.
        self.refresh = None;
        self.action = Some(request_id);
        true
    }
    pub fn begin_refresh(&mut self, request_id: String) -> bool {
        if !self.connected() || self.action_pending() || self.refresh.is_some() {
            return false;
        }
        self.refresh = Some(request_id);
        true
    }
    pub fn finish(&mut self, request_id: &str, snapshot: Option<&Iec104Snapshot>) -> bool {
        if self.action.as_deref() == Some(request_id) {
            self.action = None;
        } else if self.refresh.as_deref() == Some(request_id) {
            self.refresh = None;
        } else {
            return false;
        }
        if let Some(snapshot) = snapshot {
            self.link = snapshot.link;
        } else {
            self.fail();
        }
        true
    }
}

pub fn iec104_quality_description(raw: &str) -> String {
    let mask = raw
        .split_whitespace()
        .next()
        .and_then(|s| s.strip_prefix("0x"))
        .and_then(|s| u8::from_str_radix(s, 16).ok());
    let Some(mask) = mask else {
        return raw.into();
    };
    let flags = [
        (0x80, "Invalid"),
        (0x40, "Not topical"),
        (0x20, "Substituted"),
        (0x10, "Blocked"),
        (0x01, "Overflow"),
    ];
    let labels: Vec<_> = flags
        .into_iter()
        .filter_map(|(bit, label)| (mask & bit != 0).then_some(label))
        .collect();
    format!(
        "{} ({raw})",
        if labels.is_empty() {
            "Good".into()
        } else {
            labels.join(", ")
        }
    )
}
