use super::*;
use gpui_kit::component::{
    checkbox::Checkbox,
    input::Input,
    table::{Column, DataTable, TableDelegate},
    Disableable,
};
use rustman_iot_api::bacnet::{BacnetCommand, BacnetReply};
use rustman_iot_application::BacnetWorkspaceDraft;
use std::collections::BTreeMap;
mod table;
mod view;

pub(super) enum BacnetWorkspaceEvent {
    Execute {
        run_id: String,
        command: BacnetCommand,
    },
    Save,
    UseDevice {
        host: String,
        port: u16,
    },
}
pub(super) struct BacnetWorkspaceView {
    draft: BacnetWorkspaceDraft,
    fields: BTreeMap<&'static str, Entity<InputState>>,
    search: Entity<InputState>,
    table: Entity<TableState<table::PropertyTable>>,
    tab: usize,
    run_id: String,
    pending: Option<BacnetCommand>,
    connected: bool,
    sequential: bool,
    lan_scope: bool,
    renew: bool,
    cov_active: bool,
    polling: bool,
    last_poll: std::time::Instant,
    devices: BacnetReply,
    objects: BacnetReply,
    values: BacnetReply,
    read_error: Option<String>,
    cov: BacnetReply,
    message: String,
}
impl EventEmitter<BacnetWorkspaceEvent> for BacnetWorkspaceView {}

impl BacnetWorkspaceView {
    pub(super) fn new(
        draft: BacnetWorkspaceDraft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let owner = cx.entity().downgrade();
        let search = cx.new(|cx| InputState::new(window, cx).localized_placeholder("Filter loaded rows only", window, cx));
        cx.subscribe(&search, |this, _, event, cx| {
            if matches!(event, gpui_kit::component::input::InputEvent::Change) {
                this.refresh(cx);
            }
        }).detach();
        let fields = [
            ("interface", draft.local_interface.clone()),
            ("port", draft.local_port.to_string()),
            ("device", draft.device.to_string()),
            ("low", "0".into()),
            ("high", "4194302".into()),
            ("target", "analog-value:1/present-value".into()),
            ("lifetime", "60".into()),
        ]
        .into_iter()
        .map(|(key, value)| {
            (
                key,
                cx.new(|cx| InputState::new(window, cx).default_value(value)),
            )
        })
        .collect();
        cx.spawn(async move |entity, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            if entity
                .update(cx, |this, cx| {
                    if this.pending.is_none() && this.connected {
                        // Drain local notifications even while another tab is visible.
                        if this.cov_active {
                            this.execute(BacnetCommand::Notifications, cx);
                        } else if this.polling && this.last_poll.elapsed() >= Duration::from_secs(1)
                        {
                            this.read(cx);
                        }
                    }
                })
                .is_err()
            {
                break;
            }
        })
        .detach();
        let mut this = Self {
            draft, fields, search, table: cx.new(|cx| TableState::new(table::PropertyTable { owner, rows: Vec::new(), busy: false },window,cx)),
            tab: 0, run_id: uuid::Uuid::new_v4().to_string(), pending: None, connected: false,
            sequential: false, lan_scope: false, renew: true, cov_active: false, polling: false,
            last_poll: std::time::Instant::now(), devices: Default::default(), objects: Default::default(), values: Default::default(), read_error: None, cov: Default::default(),
            message: "Choose a local interface, connect, then discover or browse a device. No automatic scans.".into(),
        };
        this.refresh(cx);
        this
    }
    pub(super) fn draft(&self, cx: &App) -> Result<BacnetWorkspaceDraft, String> {
        let draft = BacnetWorkspaceDraft {
            local_interface: self.text("interface", cx),
            local_port: self
                .text("port", cx)
                .parse()
                .map_err(|_| "Local port must be 0..65535")?,
            device: self
                .text("device", cx)
                .parse()
                .map_err(|_| "Device instance must be unsigned")?,
            properties: self.draft.properties.clone(),
        };
        draft.validate()?;
        Ok(draft)
    }
    pub(super) fn saved_draft(&self, cx: &App) -> BacnetWorkspaceDraft {
        self.draft(cx).unwrap_or_else(|_| self.draft.clone())
    }
    fn text(&self, key: &str, cx: &App) -> String {
        self.fields[key].read(cx).value().trim().to_string()
    }
    pub(super) fn connection(&mut self, connected: bool, cx: &mut Context<Self>) {
        self.run_id = uuid::Uuid::new_v4().to_string();
        self.connected = connected;
        self.pending = None;
        self.cov_active = false;
        self.polling = false;
        self.cov = Default::default();
        self.values = Default::default();
        self.read_error = None;
        self.objects = Default::default();
        self.devices = Default::default();
        self.message = if connected {
            "UDP client ready; peer reachability is verified by operations."
        } else {
            "Disconnected; subscriptions inactive and live values cleared."
        }
        .into();
        self.refresh(cx);
    }
    pub(super) fn failure(&mut self, message: &str, cx: &mut Context<Self>) {
        self.pending = None;
        self.polling = false;
        self.message = message.into();
        self.refresh(cx);
    }
    fn execute(&mut self, command: BacnetCommand, cx: &mut Context<Self>) {
        if self.pending.is_some() || !self.connected {
            return;
        }
        if let Err(message) = command.validate() {
            self.failure(&message, cx);
            return;
        }
        if matches!(command, BacnetCommand::Subscribe { .. }) {
            self.polling = false;
        }
        self.pending = Some(command.clone());
        if command != BacnetCommand::Notifications {
            self.message = "Working...".into();
        }
        self.last_poll = std::time::Instant::now();
        cx.emit(BacnetWorkspaceEvent::Execute {
            run_id: self.run_id.clone(),
            command,
        });
        self.refresh(cx);
    }
    pub(super) fn result(
        &mut self,
        run_id: &str,
        result: Result<BacnetReply, String>,
        cx: &mut Context<Self>,
    ) {
        if run_id != self.run_id {
            return;
        }
        let Some(command) = self.pending.take() else {
            return;
        };
        // Polling intervals begin at completion; a slow peer never triggers catch-up reads.
        self.last_poll = std::time::Instant::now();
        let reply = match result {
            Ok(r) => r,
            Err(e) => {
                if matches!(command, BacnetCommand::ReadProperties { .. }) {
                    self.read_error = Some(e.clone());
                }
                self.failure(&e, cx);
                return;
            }
        };
        if feedback_is_visible(&command, self.tab) {
            self.message.clone_from(&reply.message);
        }
        match command {
            BacnetCommand::Discover { .. } => self.devices = reply,
            BacnetCommand::Browse { .. } => self.objects = reply,
            BacnetCommand::ReadProperties { .. } => {
                self.read_error = None;
                self.values = reply;
            },
            _ => {
                self.cov_active = !reply.leases.is_empty();
                self.cov = reply;
            }
        }
        self.refresh(cx);
    }
    fn read(&mut self, cx: &mut Context<Self>) {
        self.execute(
            BacnetCommand::ReadProperties {
                targets: self.draft.properties.clone(),
                sequential: self.sequential,
            },
            cx,
        );
    }
    pub(super) fn pause_polling(&mut self, cx: &mut Context<Self>) {
        self.polling = false;
        cx.notify();
    }
    fn browse(&mut self, start: u32, cx: &mut Context<Self>) {
        match self.text("device", cx).parse() {
            Ok(device) => self.execute(BacnetCommand::Browse { device, start }, cx),
            Err(_) => self.failure("Device instance must be unsigned", cx),
        }
    }
    fn add(&mut self, target: String, cx: &mut Context<Self>) {
        if self.pending.is_some() || self.polling { return; }
        if self.draft.properties.contains(&target) {
            self.message = "Property is already in this list".into();
        } else if self.draft.properties.len() == 32 {
            self.message = "Maximum 32 properties in this list".into();
        } else if let Err(error) = (BacnetCommand::ReadProperties {
            targets: vec![target.clone()],
            sequential: false,
        })
        .validate()
        {
            self.message = error;
        } else {
            self.draft.properties.push(target);
            self.message = "Property added; Save persists the definition".into();
        }
        self.refresh(cx);
    }
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).value().trim().to_lowercase();
        let rows = table::rows(self).into_iter().filter(|row| {
            query.is_empty() || row.cells.iter().any(|cell| cell.to_lowercase().contains(&query))
        }).collect();
        self.table.update(cx, |table, cx| {
            table.delegate_mut().rows = rows;
            table.delegate_mut().busy = self.pending.is_some() || self.polling;
            cx.notify();
        });
        cx.notify();
    }
}

fn feedback_is_visible(command: &BacnetCommand, tab: usize) -> bool {
    !matches!(command, BacnetCommand::Notifications) || tab == 2
}
