use super::*;
use gpui_kit::component::{
    label::Label,
    menu::{PopupMenu, PopupMenuItem},
    table::{Column, TableDelegate},
    Disableable,
};
use rustman_iot_api::snmp::notification::SnmpNotificationBinding;
pub(super) struct Bindings {
    pub owner: WeakEntity<SnmpSenderView>,
    pub rows: Vec<SnmpNotificationBinding>,
    pub editing: Option<(usize, &'static str, Entity<point_cell::PointCellEditor>)>,
}
impl TableDelegate for Bindings {
    fn columns_count(&self, _: &App) -> usize {
        3
    }
    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }
    fn column(&self, col: usize, _: &App) -> Column {
        let (key, label, width) = [
            ("oid", "Numeric OID", 320.),
            ("kind", "Wire type", 240.),
            ("value", "Value", 350.),
        ][col];
        Column::new(key, label)
            .width(px(
                if self
                    .editing
                    .as_ref()
                    .is_some_and(|(_, field, _)| *field == key)
                {
                    350.
                } else {
                    width
                },
            ))
            .movable(false)
            .selectable(false)
    }
    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        v_flex().size_full().items_center().justify_center().gap_2().text_color(cx.theme().muted_foreground)
            .child(Icon::new(IconName::Inbox).size_8()).child(Label::new(tr("No additional bindings")).text_sm())
            .child(Label::new("Uptime and notification OID are included automatically. Add optional typed bindings; nothing sends until Send once.").text_xs().whitespace_normal())
    }
    fn render_td(
        &mut self,
        row: usize,
        col: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let binding = &self.rows[row];
        let field = ["oid", "kind", "value"][col];
        if let Some((index, key, editor)) = &self.editing {
            if *index == row && *key == field {
                return editor.clone().into_any_element();
            }
        }
        let text = match col {
            0 => binding.oid.clone(),
            1 => values::value_kind(&binding.value).into(),
            _ => values::value_text(&binding.value),
        };
        let disabled = self
            .owner
            .upgrade()
            .is_none_or(|owner| owner.read(cx).pending.is_some());
        let owner = self.owner.clone();
        Button::new(SharedString::from(format!("snmp-notification-{row}-{field}"))).xsmall().ghost().w_full()
            .label(text.chars().take(160).collect::<String>()).disabled(disabled)
            .tooltip("Edit draft only. Changing wire type resets the draft value. Enter applies; Escape cancels. OctetString uses a JSON byte array.")
            .on_click(move |_,window,cx|{let _=owner.update(cx,|this,cx|this.edit(row,field,text.clone(),window,cx));}).into_any_element()
    }
    fn context_menu(
        &mut self,
        row: usize,
        menu: PopupMenu,
        window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> PopupMenu {
        let Some(binding) = self.rows.get(row) else {
            return menu;
        };
        window.focus(&menu.focus_handle(cx), cx);
        let text = serde_json::to_string_pretty(binding).unwrap_or_default();
        let owner = self.owner.clone();
        let menu = menu.item(
            PopupMenuItem::new(tr("Copy exact binding")).on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()))
            }),
        );
        if self.editing.is_none()
            && owner
                .upgrade()
                .is_some_and(|owner| owner.read(cx).pending.is_none())
        {
            menu.item(
                PopupMenuItem::new(tr("Delete binding from draft")).on_click(move |_, _, cx| {
                    let _ = owner.update(cx, |this, cx| this.delete(row, cx));
                }),
            )
        } else {
            menu
        }
    }
}
