use super::*;
use gpui_kit::component::{
    label::Label,
    menu::{PopupMenu, PopupMenuItem},
    table::{Column, TableDelegate},
};
use rustman_iot_api::snmp::notification::SnmpNotificationEvent;
pub(super) struct Notifications {
    pub owner: WeakEntity<SnmpReceiverView>,
    pub rows: Vec<SnmpNotificationEvent>,
}
impl TableDelegate for Notifications {
    fn columns_count(&self, _: &App) -> usize {
        6
    }
    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }
    fn column(&self, col: usize, _: &App) -> Column {
        let (key, label, width) = [
            ("seq", "Sequence", 90.),
            ("kind", "Kind", 90.),
            ("source", "Observed source", 180.),
            ("oid", "Notification OID", 270.),
            ("ack", "Local ACK", 160.),
            ("details", "Details", 120.),
        ][col];
        Column::new(key, label)
            .width(px(width))
            .movable(false)
            .selectable(false)
    }
    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        v_flex().size_full().items_center().justify_center().gap_2().text_color(cx.theme().muted_foreground)
            .child(Icon::new(IconName::Inbox).size_8()).child(Label::new(tr("No accepted notifications")).text_sm())
            .child(Label::new("Start explicitly and send from an allowed external source. No synthetic traffic is generated.").text_xs().whitespace_normal())
    }
    fn render_td(
        &mut self,
        row: usize,
        col: usize,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let event = &self.rows[row];
        if col == 5 {
            let owner = self.owner.clone();
            let json = serde_json::to_string_pretty(event).unwrap_or_default();
            return Button::new(SharedString::from(format!(
                "snmp-notification-details-{}",
                event.sequence
            )))
            .xsmall()
            .ghost()
            .label(tr("Inspect"))
            .on_click(move |_, _, cx| {
                let _ = owner.update(cx, |_, cx| cx.emit(ViewEvent::Inspect(json.clone())));
            })
            .into_any_element();
        }
        let text = match col {
            0 => event.sequence.to_string(),
            1 => format!("{:?}", event.kind),
            2 => event.source.to_string(),
            3 => event.trap_oid.clone(),
            _ => format!("{:?}", event.local_ack),
        };
        Label::new(text).text_xs().truncate().into_any_element()
    }
    fn context_menu(
        &mut self,
        row: usize,
        menu: PopupMenu,
        window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> PopupMenu {
        let Some(event) = self.rows.get(row) else {
            return menu;
        };
        window.focus(&menu.focus_handle(cx), cx);
        let json = serde_json::to_string_pretty(event).unwrap_or_default();
        menu.item(
            PopupMenuItem::new(tr("Copy exact notification")).on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(json.clone()))
            }),
        )
    }
}
