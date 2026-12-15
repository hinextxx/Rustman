//! A staged defaults editor. Only explicit Save crosses the application boundary.
use super::*;
use gpui_kit::component::{
    Disableable, StyledExt as _, checkbox::Checkbox, input::Input, label::Label, select::Select,
};
use rustman_application::{
    domain::{
        CollectionId, RequestId, WorkspaceId, authentication::SessionAuthorization,
        catalog::Member, request::InputRow,
    },
    http_defaults::{
        CollectionHttpDefaults, DefaultsMode, DefaultsSources, RequestHttpDefaults,
        StoredHttpDefaults,
    },
};

type ModeSelect = Entity<SelectState<SearchableVec<&'static str>>>;
type DefaultsResult = Result<(StoredHttpDefaults, Option<Result<DefaultsSources, String>>), String>;

struct HeaderRow {
    id: uuid::Uuid,
    enabled: bool,
    key: Entity<InputState>,
    value: Entity<InputState>,
}

pub(super) struct DefaultsState {
    operation: uuid::Uuid,
    workspace: (WorkspaceId, std::path::PathBuf),
    target: Member,
    stored: Option<StoredHttpDefaults>,
    busy: bool,
    saving: bool,
    notice: Option<&'static str>,
    error: Option<String>,
    sources: Option<Result<DefaultsSources, String>>,
    origin: Entity<InputState>,
    headers: Vec<HeaderRow>,
    authentication: Option<SessionAuthorization>,
    header_mode: ModeSelect,
    auth_mode: ModeSelect,
}

fn mode_select(window: &mut Window, cx: &mut App) -> ModeSelect {
    cx.new(|cx| {
        SelectState::new(
            SearchableVec::new(vec!["Override", "Inherit", "Disabled"]),
            Some(IndexPath::new(0)),
            window,
            cx,
        )
    })
}

fn mode_value(select: &ModeSelect, cx: &App) -> DefaultsMode {
    match select.read(cx).selected_value().copied() {
        Some("Inherit") => DefaultsMode::Inherit,
        Some("Disabled") => DefaultsMode::Disabled,
        _ => DefaultsMode::Override,
    }
}

fn mode_name(mode: DefaultsMode) -> &'static str {
    match mode {
        DefaultsMode::Inherit => "Inherit",
        DefaultsMode::Override => "Override",
        DefaultsMode::Disabled => "Disabled",
    }
}

fn header_row(row: InputRow, window: &mut Window, cx: &mut App) -> HeaderRow {
    HeaderRow {
        id: uuid::Uuid::new_v4(),
        enabled: row.enabled,
        key: cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(row.key)
                .localized_placeholder("Header name", window, cx)
                .validate(|s, _| s.len() <= 128)
        }),
        value: cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(row.value)
                .localized_placeholder("Value or {{variable}}", window, cx)
                .validate(|s, _| s.len() <= 4096)
        }),
    }
}

impl RustmanAppView {
    pub(super) fn open_collection_http_defaults(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Ok(id) = serde_json::from_value::<CollectionId>(serde_json::Value::String(id.into()))
        else {
            return;
        };
        self.open_http_defaults(Member::Collection { id }, window, cx);
    }

    pub(super) fn open_request_http_defaults(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.flush_active_rest_request(cx) {
            return;
        }
        let Ok(id) = serde_json::from_value::<RequestId>(serde_json::Value::String(
            self.rest.active_request_id.clone(),
        )) else {
            return;
        };
        self.open_http_defaults(Member::Request { id }, window, cx);
    }

    fn open_http_defaults(&mut self, target: Member, window: &mut Window, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspaces.identity() else {
            return;
        };
        let origin = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("https://api.example.com")
                .validate(|s, _| s.len() <= 2048)
        });
        let header_mode = mode_select(window, cx);
        let auth_mode = mode_select(window, cx);
        let state = cx.new(|_| DefaultsState {
            operation: uuid::Uuid::new_v4(),
            workspace,
            target,
            stored: None,
            busy: false,
            saving: false,
            notice: None,
            error: None,
            sources: None,
            origin,
            headers: Vec::new(),
            authentication: None,
            header_mode,
            auth_mode,
        });
        self.http_defaults = Some(state.downgrade());
        self.request_http_defaults(&state, None, cx);
        // Dialog builders run inside the parent render; capture display names now.
        let collection_names = self.snapshot.sidebar.collections.iter()
            .map(|collection| (collection.id.clone(), collection.name.clone()))
            .collect::<std::collections::HashMap<_, _>>();
        let owner = cx.entity();
        self.open_deferred_dialog(cx, move |dialog, window, cx| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(820.));
            let data = state.read(cx);
            let disabled = data.busy || data.stored.is_none();
            let mut body = layout.content().gap_2()
                .child(Label::new("Saved defaults affect future requests only. No scripts or network operations run here. Runner/workflow execution of non-Override modes is not yet supported.").text_sm().whitespace_normal());
            if data.busy { body = body.child(tr("Waiting for storage...")); }
            if let Some(notice) = data.notice { body = body.child(notice); }
            if let Some(error) = &data.error { body = body.child(Label::new(error.clone()).whitespace_normal()); }
            if data.stored.is_some() {
                match data.target {
                    Member::Collection { .. } => {
                        body = body.child(Label::new(tr("Exact HTTP(S) origin")).font_semibold())
                            .child(Input::new(&data.origin).disabled(disabled).w_full())
                            .child(Label::new("No path or trailing slash. Inheritance is checked after scripts and templates; redirects are disabled. Leave origin empty and remove headers/auth to remove this collection's defaults.").text_sm().whitespace_normal());
                        for row in &data.headers {
                            let id = row.id;
                            body = body.child(h_flex().w_full().min_w_0().gap_2()
                                .child(Checkbox::new(SharedString::from(format!("default-header-enabled-{id}"))).checked(row.enabled).disabled(disabled).on_click({ let state = state.clone(); move |checked, _, cx| {
                                    state.update(cx, |state, cx| { if let Some(row) = state.headers.iter_mut().find(|r| r.id == id) { row.enabled = *checked; } cx.notify(); });
                                }}))
                                .child(div().flex_1().min_w_0().child(Input::new(&row.key).disabled(disabled).w_full()))
                                .child(div().flex_1().min_w_0().child(Input::new(&row.value).disabled(disabled).w_full()))
                                .child(Button::new(SharedString::from(format!("remove-default-header-{id}"))).icon(IconName::Delete).tooltip(tr("Remove default header from draft")).disabled(disabled).on_click({ let state = state.clone(); move |_, _, cx| {
                                    state.update(cx, |state, cx| { state.headers.retain(|row| row.id != id); cx.notify(); });
                                }})));
                        }
                        body = body.child(Button::new("add-default-header").label(tr("Add header")).disabled(disabled || data.headers.len() >= 64).on_click({ let state = state.clone(); move |_, window, cx| {
                            let row = header_row(InputRow { enabled: true, key: String::new(), value: String::new() }, window, cx);
                            state.update(cx, |state, cx| { state.headers.push(row); cx.notify(); });
                        }}))
                        .child(Label::new(match &data.authentication { None => "Authentication: no collection default", Some(SessionAuthorization::ApiKey(_)) => "Authentication: session API key reference", Some(SessionAuthorization::OAuth(_)) => "Authentication: session OAuth reference" }).font_semibold())
                        .child(Label::new("Configure a session API key/OAuth on a REST request first, then explicitly adopt its configuration. Credential values are never saved here. Removing this default exposes any parent default; choose Disabled on the request to suppress inheritance.").text_sm().whitespace_normal())
                        .child(h_flex().gap_2()
                            .child(Button::new("adopt-default-auth").label(tr("Adopt active REST auth")).disabled(disabled).on_click({ let owner = owner.clone(); let state = state.clone(); move |_, _, cx| {
                                owner.update(cx, |this, cx| {
                                    let auth = match &this.active_request().auth {
                                        crate::gui::snapshot::AuthorizationItem::ApiKey(config) => Some(SessionAuthorization::ApiKey(config.clone())),
                                        crate::gui::snapshot::AuthorizationItem::OAuth(config) => Some(SessionAuthorization::OAuth(config.clone())),
                                        _ => None,
                                    };
                                    if let Some(auth) = auth { state.update(cx, |state, cx| { state.authentication = Some(auth); cx.notify(); }); }
                                    else { this.set_local_error_message("Configure session API key or OAuth on the active REST request first", cx); }
                                });
                            }}))
                            .child(Button::new("remove-default-auth").label(tr("Remove auth default")).disabled(disabled || data.authentication.is_none()).on_click({ let state = state.clone(); move |_, _, cx| {
                                state.update(cx, |state, cx| { state.authentication = None; cx.notify(); });
                            }})));
                    }
                    Member::Request { .. } => {
                        body = body.child(Label::new(tr("Header mode")).font_semibold()).child(Select::new(&data.header_mode).disabled(disabled).w_full())
                            .child(Label::new("Inherit: ancestor defaults, then request rows (case-insensitive). Disabled request rows suppress matching defaults. Override: request rows only. Disabled: no manual headers; transport-generated headers are unaffected.").text_sm().whitespace_normal())
                            .child(Label::new(tr("Authentication mode")).font_semibold()).child(Select::new(&data.auth_mode).disabled(disabled).w_full())
                            .child(Label::new("Inherit: nearest collection session-auth reference. Override: request authentication. Disabled: no configured auth; cookies and explicit query parameters remain separate. Save the request first. Changes here do not save its other edits.").text_sm().whitespace_normal());
                        if let Some(sources) = &data.sources {
                            let summary = match sources {
                                Err(error) => format!("Saved pre-script resolution: {error}"),
                                Ok(sources) => {
                                    let name = |id: CollectionId| collection_names.get(&id.to_string()).cloned().unwrap_or_else(|| id.to_string());
                                    let headers = sources.headers.iter().take(100).map(|(header, source)| format!("{header}: {}", source.map(&name).unwrap_or_else(|| "request".into()))).collect::<Vec<_>>().join("\n");
                                    format!("Saved modes: headers {}, authentication {}\nHeader sources (first 100; values hidden):\n{}\nAuthentication source: {}", mode_name(sources.mode.headers), mode_name(sources.mode.authentication), if headers.is_empty() { "None" } else { &headers }, sources.authentication.map(name).unwrap_or_else(|| "request / none".into()))
                                }
                            };
                            body = body.child(Label::new(summary).text_sm().whitespace_normal());
                        }
                    }
                }
            }
            body = body.child(h_flex().gap_2()
                .child(Button::new("save-http-defaults").label(tr("Save defaults")).primary().disabled(disabled).on_click({ let owner = owner.clone(); let state = state.clone(); move |_, _, cx| owner.update(cx, |this, cx| this.save_http_defaults(&state, cx)) }))
                .child(Button::new("reload-http-defaults").label(tr("Reload (discard edits)")).disabled(data.busy).on_click({ let owner = owner.clone(); let state = state.clone(); move |_, _, cx| owner.update(cx, |this, cx| this.request_http_defaults(&state, None, cx)) })));
            layout.frame(dialog).title(tr("HTTP defaults")).child(layout.scrolling_form(px(460.)).child(body))
        });
    }

    fn request_http_defaults(
        &mut self,
        state: &Entity<DefaultsState>,
        replacement: Option<StoredHttpDefaults>,
        cx: &mut Context<Self>,
    ) {
        let data = state.read(cx);
        if data.busy {
            return;
        }
        if self.workspaces.identity().as_ref() != Some(&data.workspace)
            || self.workspaces.frozen
            || self.shutdown_pending
        {
            self.set_local_error_message("Workspace changed; reopen HTTP defaults", cx);
            return;
        }
        let operation = uuid::Uuid::new_v4();
        let saving = replacement.is_some();
        let request = match data.target {
            Member::Request { id } => Some(id),
            _ => None,
        };
        if self.queue_gui_intent(
            GuiIntent::HttpDefaults {
                operation,
                workspace: data.workspace.0,
                request,
                replacement,
            },
            cx,
        ) {
            state.update(cx, |state, cx| {
                state.operation = operation;
                state.busy = true;
                state.saving = saving;
                state.notice = None;
                state.error = None;
                cx.notify();
            });
        }
    }

    fn save_http_defaults(&mut self, state: &Entity<DefaultsState>, cx: &mut Context<Self>) {
        let data = state.read(cx);
        let Some(mut stored) = data.stored.clone() else {
            return;
        };
        match data.target {
            Member::Request { id } => {
                let config = RequestHttpDefaults {
                    headers: mode_value(&data.header_mode, cx),
                    authentication: mode_value(&data.auth_mode, cx),
                };
                if config == RequestHttpDefaults::default() {
                    stored.configuration.requests.remove(&id);
                } else {
                    stored.configuration.requests.insert(id, config);
                }
            }
            Member::Collection { id } => {
                let origin = data.origin.read(cx).value().trim().to_string();
                if origin.is_empty() && data.headers.is_empty() && data.authentication.is_none() {
                    stored.configuration.collections.remove(&id);
                } else {
                    stored.configuration.collections.insert(
                        id,
                        CollectionHttpDefaults {
                            origin,
                            headers: data
                                .headers
                                .iter()
                                .map(|row| InputRow {
                                    enabled: row.enabled,
                                    key: row.key.read(cx).value().to_string(),
                                    value: row.value.read(cx).value().to_string(),
                                })
                                .collect(),
                            authentication: data.authentication.clone(),
                        },
                    );
                }
            }
        }
        self.request_http_defaults(state, Some(stored), cx);
    }

    pub(super) fn apply_http_defaults(
        &mut self,
        operation: uuid::Uuid,
        result: DefaultsResult,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.http_defaults.as_ref().and_then(WeakEntity::upgrade) else {
            return;
        };
        if state.read(cx).operation != operation
            || self.workspaces.identity().as_ref() != Some(&state.read(cx).workspace)
        {
            return;
        }
        state.update(cx, |state, cx| {
            state.busy = false;
            if let Err(error) = &result {
                state.error = Some(error.clone());
            } else {
                state.notice = Some(if state.saving { "Defaults saved for future requests. No request was sent." } else { "Loaded saved defaults." });
            }
            cx.notify();
        });
        if let Ok((stored, sources)) = result {
            let _ = cx.update_window(self.window_handle, |_, window, cx| {
                state.update(cx, |state, cx| {
                    state.error = None;
                    match state.target {
                        Member::Collection { id } => {
                            let config = stored.configuration.collections.get(&id);
                            state.origin.update(cx, |input, cx| {
                                input.set_value(
                                    config.map(|c| c.origin.clone()).unwrap_or_default(),
                                    window,
                                    cx,
                                )
                            });
                            state.headers = config
                                .map(|c| {
                                    c.headers
                                        .iter()
                                        .cloned()
                                        .map(|row| header_row(row, window, cx))
                                        .collect()
                                })
                                .unwrap_or_default();
                            state.authentication = config.and_then(|c| c.authentication.clone());
                        }
                        Member::Request { id } => {
                            let modes = stored
                                .configuration
                                .requests
                                .get(&id)
                                .cloned()
                                .unwrap_or_default();
                            state.header_mode.update(cx, |select, cx| {
                                select.set_selected_value(&mode_name(modes.headers), window, cx)
                            });
                            state.auth_mode.update(cx, |select, cx| {
                                select.set_selected_value(
                                    &mode_name(modes.authentication),
                                    window,
                                    cx,
                                )
                            });
                        }
                    }
                    state.stored = Some(stored);
                    state.sources = sources;
                    cx.notify();
                })
            });
        }
        cx.notify();
    }
}
