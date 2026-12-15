//! Selection and review of a frozen saved export, separate from import and Runner.
use super::*;
use gpui_kit::component::{
    WindowExt as _,
    checkbox::Checkbox,
    list::{List, ListDelegate, ListItem, ListState},
};
use rustman_application::{
    domain::{CollectionId, EnvironmentId, RequestId},
    exchange::{CollectionExportScope, EXCHANGE_WARNING, ExchangePreview},
};

#[derive(Clone, Copy)]
enum Item {
    Collection(CollectionId),
    Request(RequestId),
    Environment(EnvironmentId),
}
struct ExportChoices {
    rows: Vec<(String, Item)>,
    matches: Vec<usize>,
    checked: HashSet<usize>,
    include_credentials: bool,
}

impl ExportChoices {
    fn scope(&self) -> CollectionExportScope {
        let (mut collections, mut requests, mut environments) = (vec![], vec![], vec![]);
        for (index, (_, item)) in self.rows.iter().enumerate() {
            if !self.checked.contains(&index) {
                continue;
            }
            match item {
                Item::Collection(id) => collections.push(*id),
                Item::Request(id) => requests.push(*id),
                Item::Environment(id) => environments.push(*id),
            }
        }
        CollectionExportScope::Selected {
            collections,
            requests,
            environments,
        }
    }
}
impl ListDelegate for ExportChoices {
    type Item = ListItem;
    fn set_selected_index(
        &mut self,
        _: Option<IndexPath>,
        _: &mut Window,
        _: &mut Context<ListState<Self>>,
    ) {
    }
    fn items_count(&self, _: usize, _: &App) -> usize {
        self.matches.len()
    }
    fn perform_search(
        &mut self,
        query: &str,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Task<()> {
        let query = query.chars().take(256).collect::<String>().to_lowercase();
        self.matches = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, (name, _))| name.to_lowercase().contains(&query))
            .map(|(i, _)| i)
            .take(100)
            .collect();
        cx.notify();
        Task::ready(())
    }
    fn render_item(
        &mut self,
        index: IndexPath,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<ListItem> {
        let row = *self.matches.get(index.row)?;
        let (name, _) = self.rows.get(row)?;
        Some(
            ListItem::new(("export-choice", row)).child(
                Checkbox::new(("export-check", row))
                    .label(name.clone())
                    .checked(self.checked.contains(&row))
                    .on_click(cx.listener(move |list, checked, _, cx| {
                        if *checked {
                            list.delegate_mut().checked.insert(row);
                        } else {
                            list.delegate_mut().checked.remove(&row);
                        }
                        cx.notify();
                    })),
            ),
        )
    }
    fn render_empty(
        &mut self,
        _: &mut Window,
        _: &mut Context<ListState<Self>>,
    ) -> impl IntoElement {
        centered_content("export-selection-empty", "No matching saved items")
    }
}

impl RustmanAppView {
    pub(super) fn open_collection_export_selection(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut rows = vec![];
        for collection in &self.snapshot.sidebar.collections {
            if let Ok(id) = collection.id.parse() {
                rows.push((
                    format!("Collection subtree / {}", collection.name),
                    Item::Collection(id),
                ));
            }
            for request in &collection.requests {
                if let Ok(id) = request.id.parse() {
                    rows.push((
                        format!(
                            "{} / {} / {}",
                            request.method, collection.name, request.name
                        ),
                        Item::Request(id),
                    ));
                }
            }
        }
        for request in &self.snapshot.sidebar.root_requests {
            if let Ok(id) = request.id.parse() {
                rows.push((
                    format!("{} / Unfiled / {}", request.method, request.name),
                    Item::Request(id),
                ));
            }
        }
        for environment in &self.snapshot.environments {
            if let Ok(id) = environment.id.parse() {
                rows.push((
                    format!("Environment / {}", environment.name),
                    Item::Environment(id),
                ));
            }
        }
        if rows.len() > 10_000 {
            self.set_local_error_message("Export catalog exceeds the workspace limit", cx);
            return;
        }
        let matches = (0..rows.len().min(100)).collect();
        let list = cx.new(|cx| {
            ListState::new(
                ExportChoices {
                    rows,
                    matches,
                    checked: HashSet::new(),
                    include_credentials: false,
                },
                window,
                cx,
            )
            .searchable(true)
            .selectable(false)
        });
        let view = cx.entity();
        self.open_deferred_dialog_with_focus(Some(list.focus_handle(cx)),cx,move |dialog,window,cx| {
            let selected = list.clone(); let all = list.clone(); let credentials = list.clone();
            let selected_view = view.clone(); let all_view = view.clone();
            let layout = ui_layout::DialogLayout::new(window.viewport_size(),px(720.));
            layout.frame(dialog).title(tr("Select saved export scope"))
                .child("Collections include descendants. Individual requests include only structural ancestors. Environments are opt-in. First 100 matches; selection survives filtering.")
                .child(format!("{} explicitly selected items",list.read(cx).delegate().checked.len()))
                .child(layout.pane(px(300.)).child(List::new(&list).search_placeholder(tr("Find a saved item...")).h_full()))
                .child(Checkbox::new("export-credentials").label(tr("Include saved credentials and variable/environment values"))
                    .checked(list.read(cx).delegate().include_credentials)
                    .on_click(move |checked,_,cx| credentials.update(cx,|state,cx| { state.delegate_mut().include_credentials = *checked; cx.notify(); })))
                .child(h_flex().gap_2()
                    .child(Button::new("preview-selected-export").primary().label(tr("Preview selection"))
                        .on_click(move |_,window,cx| {
                            let state = selected.read(cx).delegate();
                            let scope = state.scope(); let include_credentials = state.include_credentials;
                            window.close_dialog(cx);
                            selected_view.update(cx,|view,cx| { view.queue_gui_intent(GuiIntent::PrepareCollectionExport {scope,include_credentials},cx); });
                        }))
                    .child(Button::new("preview-all-export").label(tr("Preview all saved items"))
                        .on_click(move |_,window,cx| {
                            let include_credentials = all.read(cx).delegate().include_credentials;
                            window.close_dialog(cx);
                            all_view.update(cx,|view,cx| { view.queue_gui_intent(GuiIntent::PrepareCollectionExport {scope:CollectionExportScope::All,include_credentials},cx); });
                        })))
        });
    }

    pub(super) fn open_collection_export_preview(
        &mut self,
        preview_id: uuid::Uuid,
        preview: ExchangePreview,
        cx: &mut Context<Self>,
    ) {
        let view = cx.entity();
        self.open_deferred_dialog(cx,move |dialog,window,_| {
            let write = view.clone(); let discard = view.clone();
            let layout = ui_layout::DialogLayout::new(window.viewport_size(),px(720.));
            layout.frame(dialog).title(tr("Review frozen export"))
                .child(format!("{} collections / {} requests / {} environments",preview.collections,preview.requests,preview.environments))
                .child(if preview.credentials_included { "Includes saved credentials and values." } else { "Typed credentials and variable/environment values removed. Other content is not redacted." })
                .child(EXCHANGE_WARNING)
                .child(layout.scrolling_form(px(240.)).children(preview.requirements.iter().chain(&preview.changes).map(|name| div().child(name.clone()))))
                .child(Button::new("write-selected-export").primary().label(tr("Choose file and export"))
                    .on_click(move |_,window,cx| {
                        window.close_dialog(cx);
                        write.update(cx,|view,cx| view.prompt_frozen_collection_export(preview_id,cx));
                    }))
                .on_close(move |_,_,cx| { discard.update(cx,|view,cx| { view.queue_gui_intent(GuiIntent::DiscardCollectionExport {preview_id},cx); }); })
        });
    }

    fn prompt_frozen_collection_export(&mut self, preview_id: uuid::Uuid, cx: &mut Context<Self>) {
        let picker = cx.prompt_for_new_path(
            &common::default_dialog_directory(),
            Some("rustman-selection.json"),
        );
        cx.spawn(async move |this, cx| {
            let result = picker.await;
            let _ = this.update(cx, |this, cx| {
                this.restore_workspace_focus(cx);
                match result {
                    Ok(Ok(Some(path))) => {
                        this.queue_gui_intent(
                            GuiIntent::WriteCollectionExport { preview_id, path },
                            cx,
                        );
                    }
                    other => {
                        this.queue_gui_intent(
                            GuiIntent::DiscardCollectionExport { preview_id },
                            cx,
                        );
                        if matches!(other, Ok(Ok(None))) {
                            this.set_local_toast_message("Export canceled; no file written", cx);
                        } else {
                            this.set_local_error_message("Could not open export destination", cx);
                        }
                    }
                }
            });
        })
        .detach();
    }
}
