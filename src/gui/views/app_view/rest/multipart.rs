//! Typed multipart authoring. File selection changes a draft, never reads a file.
use super::*;
use gpui_kit::component::{
    checkbox::Checkbox,
    input::{Input, InputEvent},
    select::{Select, SelectEvent},
    table::{Column, DataTable, TableDelegate},
};
use rustman_application::domain::request::{MultipartPart, PartValue};

const MAX_ROWS: usize = 128;
type State = TableState<MultipartTable>;

struct Row {
    id: uuid::Uuid,
    enabled: bool,
    name: Entity<InputState>,
    kind: Entity<SelectState<Vec<String>>>,
    value: Entity<InputState>,
    filename: Entity<InputState>,
    media_type: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

impl Row {
    fn new(
        part: MultipartPart,
        owner: WeakEntity<RustmanAppView>,
        request: String,
        window: &mut Window,
        cx: &mut Context<State>,
    ) -> Self {
        let id = uuid::Uuid::new_v4();
        let (value, filename, media_type, file) = match part.value {
            PartValue::Text { content } => (content, String::new(), String::new(), false),
            PartValue::File { path, media_type } => {
                (path, String::new(), media_type.unwrap_or_default(), true)
            }
            PartValue::NamedFile {
                path,
                file_name,
                media_type,
            } => (path, file_name, media_type.unwrap_or_default(), true),
        };
        let mut input = |value: String, placeholder: &str| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(value)
                    .placeholder(placeholder)
            })
        };
        let name = input(part.name, "Field name");
        let value = input(value, "Text or local file path");
        let filename = input(filename, "Original filename");
        let media_type = input(media_type, "Default content type");
        let kind = cx.new(|cx| {
            SelectState::new(
                vec!["Text".into(), "File".into()],
                Some(IndexPath::default().row(usize::from(file))),
                window,
                cx,
            )
        });
        let mut subscriptions = Vec::new();
        for input in [&name, &value, &filename, &media_type] {
            let owner = owner.clone();
            let request = request.clone();
            subscriptions.push(cx.subscribe(input, move |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let owner = owner.clone();
                    let request = request.clone();
                    cx.defer(move |cx| {
                        let _ =
                            owner.update(cx, |this, cx| this.multipart_changed(&request, id, cx));
                    });
                }
            }));
        }
        subscriptions.push(
            cx.subscribe(&kind, move |_, _, _: &SelectEvent<Vec<String>>, cx| {
                let owner = owner.clone();
                let request = request.clone();
                cx.notify();
                cx.defer(move |cx| {
                    let _ = owner.update(cx, |this, cx| this.multipart_changed(&request, id, cx));
                });
            }),
        );
        Self {
            id,
            enabled: part.enabled,
            name,
            kind,
            value,
            filename,
            media_type,
            _subscriptions: subscriptions,
        }
    }

    fn is_file(&self, cx: &App) -> bool {
        self.kind
            .read(cx)
            .selected_value()
            .is_some_and(|kind| kind == "File")
    }

    fn part(&self, cx: &App) -> MultipartPart {
        let value = self.value.read(cx).value().to_string();
        let media_type = self.media_type.read(cx).value().to_string();
        let media_type = (!media_type.trim().is_empty()).then_some(media_type);
        let filename = self.filename.read(cx).value().to_string();
        MultipartPart {
            enabled: self.enabled,
            name: self.name.read(cx).value().to_string(),
            value: if !self.is_file(cx) {
                PartValue::Text { content: value }
            } else if filename.is_empty() {
                PartValue::File {
                    path: value,
                    media_type,
                }
            } else {
                PartValue::NamedFile {
                    path: value,
                    file_name: filename,
                    media_type,
                }
            },
        }
    }
}

pub(in crate::gui::views::app_view) struct MultipartTable {
    owner: WeakEntity<RustmanAppView>,
    request: String,
    rows: Vec<Row>,
}

impl TableDelegate for MultipartTable {
    fn columns_count(&self, _: &App) -> usize {
        7
    }
    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }
    fn column(&self, i: usize, _: &App) -> Column {
        let (id, title, width) = [
            ("enabled", "On", 44.),
            ("name", "Name", 145.),
            ("type", "Type", 95.),
            ("value", "Value / file", 280.),
            ("filename", "Filename", 145.),
            ("mime", "Content type", 165.),
            ("remove", "", 44.),
        ][i];
        Column::new(id, title)
            .width(px(width))
            .movable(false)
            .selectable(false)
    }
    fn render_td(
        &mut self,
        row: usize,
        column: usize,
        _: &mut Window,
        cx: &mut Context<State>,
    ) -> impl IntoElement {
        let data = &self.rows[row];
        let id = data.id;
        let owner = self.owner.clone();
        let request = self.request.clone();
        match column {
            0 => Checkbox::new(("multipart-enabled", row))
                .checked(data.enabled)
                .on_click(move |checked, _, cx| {
                    let _ = owner.update(cx, |this, cx| {
                        this.multipart_toggle(&request, id, *checked, cx)
                    });
                })
                .into_any_element(),
            1 => Input::new(&data.name).small().w_full().into_any_element(),
            2 => Select::new(&data.kind).small().w_full().into_any_element(),
            3 => h_flex()
                .min_w_0()
                .gap_1()
                .child(Input::new(&data.value).small().flex_1().min_w_0())
                .when(data.is_file(cx), |row| {
                    row.child(
                        Button::new(("multipart-choose", row_index(id)))
                            .small()
                            .ghost()
                            .icon(IconName::FolderOpen)
                            .tooltip(tr("Choose file; read only when sending or exporting"))
                            .on_click(move |_, _, cx| {
                                let _ = owner.update(cx, |this, cx| {
                                    this.multipart_choose_file(&request, id, cx)
                                });
                            }),
                    )
                })
                .into_any_element(),
            4 => Input::new(&data.filename)
                .small()
                .w_full()
                .disabled(!data.is_file(cx))
                .into_any_element(),
            5 => Input::new(&data.media_type)
                .small()
                .w_full()
                .disabled(!data.is_file(cx))
                .into_any_element(),
            _ => Button::new(("multipart-remove", row))
                .small()
                .ghost()
                .icon(IconName::Close)
                .tooltip(tr("Remove field"))
                .on_click(move |_, _, cx| {
                    let _ = owner.update(cx, |this, cx| this.multipart_remove(&request, id, cx));
                })
                .into_any_element(),
        }
    }
}

fn row_index(id: uuid::Uuid) -> usize {
    id.as_u128() as usize
}

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn reset_multipart(
        &mut self,
        parts: Vec<MultipartPart>,
        cx: &mut Context<Self>,
    ) {
        let owner = cx.entity().downgrade();
        let request = self.rest.active_request_id.clone();
        self.rest.multipart = cx
            .update_window(self.window_handle, |_, window, app| {
                app.new(|cx| {
                    let rows = parts
                        .into_iter()
                        .map(|part| Row::new(part, owner.clone(), request.clone(), window, cx))
                        .collect();
                    TableState::new(
                        MultipartTable {
                            owner,
                            request,
                            rows,
                        },
                        window,
                        cx,
                    )
                })
            })
            .ok();
    }

    pub(in crate::gui::views::app_view) fn current_rest_body(
        &self,
        cx: &Context<Self>,
    ) -> RequestBodyItem {
        let kind = self
            .rest
            .body_type_select
            .read(cx)
            .selected_value()
            .copied();
        if kind == Some("Multipart") {
            return RequestBodyItem::MultipartParts(
                self.rest
                    .multipart
                    .as_ref()
                    .filter(|table| {
                        table.read(cx).delegate().request == self.rest.active_request_id
                    })
                    .map(|table| {
                        table
                            .read(cx)
                            .delegate()
                            .rows
                            .iter()
                            .map(|row| row.part(cx))
                            .collect()
                    })
                    .unwrap_or_default(),
            );
        }
        request::rest_body_from_editor(
            kind,
            self.rest.body_input.read(cx).value().to_string(),
            self.collect_key_value_items(KeyValueKind::BodyForm, cx),
        )
    }

    fn multipart_current(&self, request: &str, cx: &App) -> bool {
        !self.shutdown_pending
            && !self.workspaces.frozen
            && !self.rest.is_hydrating_editor
            && self.rest.active_request_id == request
            && self
                .rest
                .body_type_select
                .read(cx)
                .selected_value()
                .copied()
                == Some("Multipart")
    }

    fn multipart_changed(&mut self, request: &str, id: uuid::Uuid, cx: &mut Context<Self>) {
        if !self.multipart_current(request, cx)
            || !self.rest.multipart.as_ref().is_some_and(|table| {
                table
                    .read(cx)
                    .delegate()
                    .rows
                    .iter()
                    .any(|row| row.id == id)
            })
        {
            return;
        }
        self.submit_multipart(cx);
    }

    fn submit_multipart(&mut self, cx: &mut Context<Self>) {
        self.rest.file_generation = self.rest.file_generation.wrapping_add(1);
        self.queue_gui_intent(
            GuiIntent::SetRequestBody {
                request_id: self.rest.active_request_id.clone(),
                body: self.current_rest_body(cx),
            },
            cx,
        );
        cx.notify();
    }

    fn multipart_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.rest.multipart.is_none() {
            self.reset_multipart(Vec::new(), cx);
        }
        let Some(table) = self.rest.multipart.clone() else {
            return;
        };
        if table.read(cx).delegate().rows.len() >= MAX_ROWS {
            self.set_local_error_message("A multipart editor supports at most 128 rows", cx);
            return;
        }
        table.update(cx, |table, cx| {
            let owner = table.delegate().owner.clone();
            let request = table.delegate().request.clone();
            let row = Row::new(
                MultipartPart {
                    enabled: true,
                    name: String::new(),
                    value: PartValue::Text {
                        content: String::new(),
                    },
                },
                owner,
                request,
                window,
                cx,
            );
            table.delegate_mut().rows.push(row);
            cx.notify();
        });
        self.submit_multipart(cx);
    }

    fn multipart_toggle(
        &mut self,
        request: &str,
        id: uuid::Uuid,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.multipart_current(request, cx) {
            return;
        }
        if let Some(table) = &self.rest.multipart {
            table.update(cx, |table, cx| {
                if let Some(row) = table
                    .delegate_mut()
                    .rows
                    .iter_mut()
                    .find(|row| row.id == id)
                {
                    row.enabled = enabled;
                }
                cx.notify();
            });
        }
        self.submit_multipart(cx);
    }

    fn multipart_remove(&mut self, request: &str, id: uuid::Uuid, cx: &mut Context<Self>) {
        if !self.multipart_current(request, cx) {
            return;
        }
        if let Some(table) = &self.rest.multipart {
            table.update(cx, |table, cx| {
                table.delegate_mut().rows.retain(|row| row.id != id);
                cx.notify();
            });
        }
        self.submit_multipart(cx);
    }

    fn multipart_choose_file(&mut self, request: &str, id: uuid::Uuid, cx: &mut Context<Self>) {
        if !self.multipart_current(request, cx) {
            return;
        }
        let request = request.to_string();
        let Some(table) = self.rest.multipart.clone() else {
            return;
        };
        let Some(row) = table
            .read(cx)
            .delegate()
            .rows
            .iter()
            .find(|row| row.id == id)
        else {
            return;
        };
        let original = row.value.read(cx).value().to_string();
        let workspace = self.workspaces.identity();
        self.rest.file_generation = self.rest.file_generation.wrapping_add(1);
        let generation = self.rest.file_generation;
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose multipart file".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = picker.await;
            let _ = this.update(cx, |this, cx| {
                this.restore_workspace_focus(cx);
                if this.workspaces.identity() != workspace
                    || this.rest.file_generation != generation
                    || !this.multipart_current(&request, cx)
                    || this.rest.multipart.as_ref() != Some(&table)
                {
                    this.set_local_toast_message("Multipart target changed; selection was not applied", cx);
                    return;
                }
                match result {
                    Ok(Ok(Some(paths))) => {
                        let Some(path) = paths.first().and_then(|path| path.to_str()) else {
                            this.set_local_error_message("File path must be valid UTF-8", cx);
                            return;
                        };
                        let Some(row) = table
                            .read(cx)
                            .delegate()
                            .rows
                            .iter()
                            .find(|row| row.id == id)
                        else {
                            return;
                        };
                        if !row.is_file(cx) || row.value.read(cx).value() != original {
                            return;
                        }
                        let input = row.value.clone();
                        let _ = cx.update_window(this.window_handle, |_, window, cx| {
                            input.update(cx, |input, cx| input.set_value(path, window, cx))
                        });
                        this.submit_multipart(cx);
                    }
                    Ok(Ok(None)) => this.set_local_toast_message("File selection cancelled", cx),
                    _ => this.set_local_error_message("Could not choose multipart file", cx),
                }
            });
        })
        .detach();
    }

    pub(in crate::gui::views::app_view) fn render_multipart(
        &self,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(
                self.render_section_header(
                    cx,
                    "Multipart fields",
                    h_flex()
                        .gap_1()
                        .children([(0, "Fields"), (6, "File options")].into_iter().map(
                            |(column, label)| {
                                Button::new(("multipart-columns", column))
                                    .small()
                                    .ghost()
                                    .label(label)
                                    .tooltip(tr("Scroll multipart columns"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(table) = &this.rest.multipart {
                                            table.update(cx, |state, cx| {
                                                state.scroll_to_col(column, cx)
                                            });
                                        }
                                    }))
                            },
                        ))
                        .child(
                            Button::new("multipart-add")
                                .small()
                                .ghost()
                                .icon(IconName::Plus)
                                .label(tr("Add field"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.multipart_add(window, cx)
                                })),
                        ),
                ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .overflow_hidden()
                    .when_some(self.rest.multipart.as_ref(), |body, table| {
                        body.child(DataTable::new(table).bordered(false).stripe(false))
                    }),
            )
    }
}
