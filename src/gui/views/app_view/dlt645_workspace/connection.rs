use super::*;
use gpui_kit::component::{button::ButtonGroup, checkbox::Checkbox, select::Select};
use rustman_iot_api::{SerialParity, SerialSettings};

/// Shared controls for client and simulator; TCP and serial drafts are retained separately.
pub(in crate::gui::views::app_view) struct ConnectionFields {
    pub serial: bool,
    virtual_port: bool,
    inputs: BTreeMap<&'static str, Entity<InputState>>,
    parity: Entity<SelectState<SearchableVec<&'static str>>>,
    stop_bits: Entity<SelectState<SearchableVec<&'static str>>>,
}
impl ConnectionFields {
    pub fn new(draft: &Dlt645WorkspaceDraft, window: &mut Window, cx: &mut App) -> Self {
        let inputs = [
            ("host", draft.host.clone()),
            ("port", draft.port.to_string()),
            ("device", draft.serial_settings.device.clone()),
            ("baud", draft.serial_settings.baud_rate.to_string()),
            ("timeout", draft.timeout_ms.to_string()),
        ]
        .into_iter()
        .map(|(key, value)| {
            (
                key,
                cx.new(|cx| InputState::new(window, cx).default_value(value)),
            )
        })
        .collect();
        let parity = match draft.serial_settings.parity {
            SerialParity::None => 0,
            SerialParity::Even => 1,
            SerialParity::Odd => 2,
        };
        Self {
            serial: draft.serial,
            virtual_port: draft.serial_settings.virtual_port,
            inputs,
            parity: cx.new(|cx| {
                SelectState::new(
                    SearchableVec::new(vec!["None", "Even", "Odd"]),
                    Some(IndexPath::default().row(parity)),
                    window,
                    cx,
                )
            }),
            stop_bits: cx.new(|cx| {
                SelectState::new(
                    SearchableVec::new(vec!["1", "2"]),
                    Some(
                        IndexPath::default().row(usize::from(draft.serial_settings.stop_bits == 2)),
                    ),
                    window,
                    cx,
                )
            }),
        }
    }
    pub fn capture(
        &self,
        mut draft: Dlt645WorkspaceDraft,
        cx: &App,
    ) -> Result<Dlt645WorkspaceDraft, String> {
        let text = |key| self.inputs[key].read(cx).value().trim().to_string();
        draft.serial = self.serial;
        draft.host = text("host");
        draft.port = text("port")
            .parse()
            .map_err(|_| "TCP port must be 0..65535")?;
        draft.timeout_ms = text("timeout")
            .parse()
            .map_err(|_| "Timeout must be numeric")?;
        draft.serial_settings = SerialSettings {
            device: text("device"),
            baud_rate: text("baud")
                .parse()
                .map_err(|_| "Baud rate must be numeric")?,
            parity: match self.parity.read(cx).selected_value().copied() {
                Some("None") => SerialParity::None,
                Some("Odd") => SerialParity::Odd,
                _ => SerialParity::Even,
            },
            stop_bits: if self.stop_bits.read(cx).selected_value().copied() == Some("2") {
                2
            } else {
                1
            },
            virtual_port: self.virtual_port,
        };
        Ok(draft)
    }
    pub fn input(&self, key: &'static str) -> &Entity<InputState> {
        &self.inputs[key]
    }

    pub fn parity(&self) -> &Entity<SelectState<SearchableVec<&'static str>>> {
        &self.parity
    }

    pub fn stop_bits(&self) -> &Entity<SelectState<SearchableVec<&'static str>>> {
        &self.stop_bits
    }

    pub fn virtual_port(&self) -> bool {
        self.virtual_port
    }

    pub fn set_serial(&mut self, serial: bool) {
        self.serial = serial;
    }

    pub fn set_virtual_port(&mut self, virtual_port: bool) {
        self.virtual_port = virtual_port;
    }

    pub fn render<T: 'static>(
        &self,
        locked: bool,
        server: bool,
        actions: Option<AnyElement>,
        cx: &Context<T>,
        access: fn(&mut T) -> &mut Self,
    ) -> impl IntoElement {
        let field = |label, control: AnyElement, width| {
            v_flex()
                .min_w_0()
                .gap_1()
                .map(|this| {
                    if server {
                        this.w_full()
                    } else {
                        this.w(px(width))
                    }
                })
                .child(label)
                .child(control)
        };
        let input = |key, label, width| {
            field(
                label,
                Input::new(&self.inputs[key])
                    .with_size(FORM_CONTROL_SIZE)
                    .w_full()
                    .disabled(locked)
                    .into_any_element(),
                width,
            )
        };
        ui_layout::connection_row().text_xs()
            .child(
                ButtonGroup::new("dlt645-transport")
                    .with_size(FORM_CONTROL_SIZE)
                    .outline()
                    .compact()
                    .disabled(locked)
                    .child(Button::new("tcp").label("TCP").selected(!self.serial))
                    .child(Button::new("serial").label(tr("Serial")).selected(self.serial))
                    .on_click(cx.listener(move |this, indices: &Vec<usize>, _, cx| {
                        if let Some(index) = indices.last() {
                            access(this).serial = *index == 1;
                            cx.notify();
                        }
                    })),
            )
            .when(!self.serial, |this| {
                        this.child(input(
                            "host",
                            if server {
                                "Bind address (loopback)"
                            } else {
                                "Gateway host"
                            },
                            210.,
                        ))
                        .child(input(
                            "port",
                            if server {
                                "TCP port (0 = auto)"
                            } else {
                                "TCP port"
                            },
                            130.,
                        ))
                    })
                    .when(self.serial, |this| {
                        this.child(input("device", "Serial device", 275.))
                            .child(input("baud", "Baud rate", 115.))
                            .child(field(
                                "Parity",
                                Select::new(&self.parity)
                                    .with_size(FORM_CONTROL_SIZE)
                                    .w_full()
                                    .disabled(locked)
                                    .into_any_element(),
                                120.,
                            ))
                            .child(field(
                                "Stop bits",
                                Select::new(&self.stop_bits)
                                    .with_size(FORM_CONTROL_SIZE)
                                    .w_full()
                                    .disabled(locked)
                                    .into_any_element(),
                                90.,
                            ))
                    })
                    .when(!server, |this| {
                        this.child(input("timeout", "Timeout ms", 120.))
                    })
            .when_some(actions, |row, actions| row.child(actions))
            .when(self.serial, |this| {
                this.child(
                    Checkbox::new("dlt645-virtual")
                        .label(tr("Virtual port (socat PTY)"))
                        .checked(self.virtual_port)
                        .disabled(locked)
                        .on_click(cx.listener(move |this, value: &bool, _, cx| {
                            access(this).virtual_port = *value;
                            cx.notify();
                        })),
                )
            })
    }
}
