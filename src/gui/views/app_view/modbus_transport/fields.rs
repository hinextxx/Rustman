use super::*;
use crate::gui::session::modbus::ModbusTransportDraft;
use gpui_kit::component::{input::InputEvent, select::SelectEvent};
use std::collections::BTreeMap;

type Choice = Entity<SelectState<SearchableVec<&'static str>>>;

pub(in crate::gui::views::app_view) struct ModbusTransportFields {
    pub transport: ModbusTransport,
    pub device: Entity<InputState>,
    pub baud: Entity<InputState>,
    pub parity: Choice,
    pub stop: Choice,
    pub mode: Choice,
    _subscriptions: Vec<Subscription>,
}

impl ModbusTransportFields {
    pub fn new(
        settings: &BTreeMap<String, String>,
        window: &mut Window,
        cx: &mut Context<RustmanAppView>,
    ) -> Self {
        let draft = ModbusTransportDraft::from_settings(settings);
        let device = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(draft.device)
                .placeholder("/dev/cu.usbserial-... or COM3")
        });
        let baud = cx.new(|cx| InputState::new(window, cx).default_value(draft.baud_rate));
        let mut choice = |values: Vec<&'static str>, index| {
            cx.new(|cx| {
                SelectState::new(
                    SearchableVec::new(values),
                    Some(IndexPath::default().row(index)),
                    window,
                    cx,
                )
            })
        };
        let parity = choice(vec!["None", "Even", "Odd"], parity_index(&draft.parity));
        let stop = choice(vec!["1", "2"], usize::from(draft.stop_bits == "2"));
        let mode = choice(
            vec!["Native device", "Virtual PTY"],
            usize::from(draft.virtual_port),
        );
        let mut subscriptions = Vec::new();
        for input in [&device, &baud] {
            subscriptions.push(cx.subscribe(input, |view, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    view.schedule_gui_session_save(cx);
                    cx.notify();
                }
            }));
        }
        for input in [&parity, &stop, &mode] {
            subscriptions.push(cx.subscribe(
                input,
                |view, _, _: &SelectEvent<SearchableVec<&'static str>>, cx| {
                    view.schedule_gui_session_save(cx);
                    cx.notify();
                },
            ));
        }
        Self {
            transport: draft.transport,
            device,
            baud,
            parity,
            stop,
            mode,
            _subscriptions: subscriptions,
        }
    }

    pub fn is_virtual(&self, cx: &App) -> bool {
        self.mode.read(cx).selected_value() == Some(&"Virtual PTY")
    }

    pub fn capture(&self, cx: &App) -> ModbusTransportDraft {
        ModbusTransportDraft {
            transport: self.transport,
            device: self.device.read(cx).value().to_string(),
            baud_rate: self.baud.read(cx).value().to_string(),
            parity: self
                .parity
                .read(cx)
                .selected_value()
                .unwrap_or(&"Even")
                .to_string(),
            stop_bits: self
                .stop
                .read(cx)
                .selected_value()
                .unwrap_or(&"1")
                .to_string(),
            virtual_port: self.is_virtual(cx),
        }
    }

    pub fn load(
        &mut self,
        settings: &BTreeMap<String, String>,
        window: &mut Window,
        cx: &mut Context<RustmanAppView>,
    ) {
        let draft = ModbusTransportDraft::from_settings(settings);
        self.transport = draft.transport;
        self.device
            .update(cx, |input, cx| input.set_value(draft.device, window, cx));
        self.baud
            .update(cx, |input, cx| input.set_value(draft.baud_rate, window, cx));
        for (input, index) in [
            (&self.parity, parity_index(&draft.parity)),
            (&self.stop, usize::from(draft.stop_bits == "2")),
            (&self.mode, usize::from(draft.virtual_port)),
        ] {
            input.update(cx, |input, cx| {
                input.set_selected_index(Some(IndexPath::default().row(index)), window, cx)
            });
        }
    }
}

fn parity_index(value: &str) -> usize {
    match value {
        "None" => 0,
        "Odd" => 2,
        _ => 1,
    }
}
