use super::*;
use gpui_kit::component::{
    label::Label,
    menu::{PopupMenu, PopupMenuItem},
    table::{Column, TableDelegate},
    Disableable,
};
use rustman_iot_api::snmp::service::SnmpAgentPoint;

pub(super) struct Points {
    pub owner: WeakEntity<SnmpServiceView>,
    pub rows: Vec<SnmpAgentPoint>,
    pub live: Vec<SnmpAgentPoint>,
    pub editing: Option<(String, &'static str, Entity<point_cell::PointCellEditor>)>,
}
impl TableDelegate for Points {
    fn columns_count(&self, _: &App) -> usize {
        5
    }
    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }
    fn column(&self, col: usize, _: &App) -> Column {
        let (key, label, width) = [
            ("oid", "Numeric OID", 280.),
            ("name", "Name", 160.),
            ("kind", "Wire type", 150.),
            ("seed", "Saved seed", 200.),
            ("live", "Local runtime value", 220.),
        ][col];
        Column::new(key, tr(label))
            .width(px(
                if self
                    .editing
                    .as_ref()
                    .is_some_and(|(_, field, _)| *field == key)
                {
                    320.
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
            .child(Icon::new(IconName::Inbox).size_8()).child(Label::new(tr("No configured OIDs")).text_sm())
            .child(Label::new("Add a point, edit cells, then Save. No sample data or listener is created automatically.").text_xs())
    }
    fn render_td(
        &mut self,
        row: usize,
        col: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let point = &self.rows[row];
        let field = ["oid", "name", "kind", "seed", "live"][col];
        if let Some((oid, key, editor)) = &self.editing {
            if oid == &point.oid && *key == field {
                return editor.clone().into_any_element();
            }
        }
        let text = match col {
            0 => point.oid.clone(),
            1 => point.name.clone(),
            2 => values::value_kind(&point.value).into(),
            3 => values::value_text(&point.value),
            _ => self
                .live
                .iter()
                .find(|live| live.oid == point.oid)
                .map(|p| values::value_text(&p.value))
                .unwrap_or_else(|| "--".into()),
        };
        let disabled = self.owner.upgrade().is_none_or(|owner| {
            let owner = owner.read(cx);
            owner.pending.is_some() || (field == "live") != owner.active.is_some()
        });
        let owner = self.owner.clone();
        let oid = point.oid.clone();
        let edit = text.clone();
        Button::new(SharedString::from(format!("snmp-service-{row}-{field}"))).xsmall().ghost().w_full()
            .label(text.chars().take(160).collect::<String>()).disabled(disabled)
            .tooltip(if field=="live" {"Explicit local Update only. No SET or notification; saved seed is unchanged."} else if field=="kind" {"Changing wire type resets the draft seed. Enter applies; Escape cancels; Save persists."} else {"Edit the definition; Enter applies, Escape cancels, Save persists. OctetString uses a JSON byte array."})
            .on_click(move |_,window,cx| {let _=owner.update(cx,|this,cx|this.edit(oid.clone(),field,edit.clone(),window,cx));}).into_any_element()
    }
    fn context_menu(
        &mut self,
        row: usize,
        menu: PopupMenu,
        window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> PopupMenu {
        let Some(point) = self.rows.get(row) else {
            return menu;
        };
        // Establish the menu focus before the deferred accessibility prepaint.
        window.focus(&menu.focus_handle(cx), cx);
        let oid = point.oid.clone();
        let copy = oid.clone();
        let owner = self.owner.clone();
        let menu = menu.item(
            PopupMenuItem::new(tr("Copy numeric OID")).on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))
            }),
        );
        if owner.upgrade().is_some_and(|owner| {
            let owner = owner.read(cx);
            owner.active.is_none() && owner.pending.is_none() && self.editing.is_none()
        }) {
            menu.item(
                PopupMenuItem::new(tr("Delete point from draft")).on_click(move |_, _, cx| {
                    let _ = owner.update(cx, |this, cx| this.delete(&oid, cx));
                }),
            )
        } else {
            menu
        }
    }
}
