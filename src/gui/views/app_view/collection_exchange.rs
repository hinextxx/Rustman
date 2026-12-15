use super::common::default_dialog_directory;
use super::*;
use gpui_kit::component::{dialog::DialogButtonProps, label::Label, WindowExt as _};
use rustman_application::exchange::{ExchangePreview, EXCHANGE_WARNING};

impl RustmanAppView {
    pub(super) fn prompt_native_collection_import(
        &mut self,
        as_copies: bool,
        cx: &mut Context<Self>,
    ) {
        self.prompt_exchange_import(as_copies, false, cx);
    }
    pub(super) fn prompt_exchange_import(
        &mut self,
        as_copies: bool,
        workflow: bool,
        cx: &mut Context<Self>,
    ) {
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(
                if workflow {
                    "Preview workflow import"
                } else {
                    "Preview native collection import"
                }
                .into(),
            ),
        });
        cx.spawn(async move |this, cx| {
            let result = picker.await;
            let _ = this.update(cx, |this, cx| {
                this.restore_workspace_focus(cx);
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.into_iter().next() {
                            this.queue_gui_intent(
                                if workflow {
                                    GuiIntent::PreviewWorkflowBundle { path, as_copies }
                                } else {
                                    GuiIntent::PreviewNativeCollections { path, as_copies }
                                },
                                cx,
                            );
                        }
                    }
                    Ok(Ok(None)) => this.set_local_toast_message("Native import canceled", cx),
                    _ => this.set_local_error_message("Could not open native import file", cx),
                }
            });
        })
        .detach();
    }

    pub(super) fn open_native_collection_preview(
        &mut self,
        preview_id: uuid::Uuid,
        preview: ExchangePreview,
        cx: &mut Context<Self>,
    ) {
        let view = cx.entity();
        self.open_deferred_confirmation(cx, move |dialog, window, _| {
            let apply = view.clone();
            let cancel = view.clone();
            dialog.title(if preview.profiles > 0 { "Import workflow bundle" } else { "Import native collections" })
                .w(px(680.).min(window.viewport_size().width - px(48.)))
                .child(Label::new(format!("{} profiles / {} collections / {} requests / {} environments", preview.profiles, preview.collections, preview.requests, preview.environments)))
                .child(Label::new("All items receive new identities. Existing items and open editors are never overwritten. The current environment selection stays unchanged.").whitespace_normal())
                .child(Label::new(if preview.credentials_included { "This file includes available saved credentials and values." } else { "Typed credentials and variable/environment values are excluded; re-enter them before use." }).whitespace_normal())
                .child(Label::new(EXCHANGE_WARNING).whitespace_normal())
                .when(!preview.changes.is_empty() || !preview.requirements.is_empty(), |dialog| dialog.child(
                    v_flex().h(ui_layout::dialog_body_height(window.viewport_size().height).min(px(180.)))
                        .min_h_0().overflow_y_scrollbar()
                        .children(preview.requirements.iter().chain(&preview.changes).map(|change| Label::new(change.clone()).whitespace_normal()))
                ))
                .confirm().button_props(DialogButtonProps::default().show_cancel(true).ok_text(tr("Import atomically")).cancel_text(tr("Cancel")))
                .on_ok(move |_, _, cx| apply.update(cx, |this, cx| {
                    this.queue_gui_intent(GuiIntent::ApplyNativeCollections { preview_id }, cx)
                }))
                .on_cancel(move |_, _, cx| {
                    cancel.update(cx, |this, cx| {
                        let _ = this.tx.send(GuiIntent::DiscardNativeCollections { preview_id });
                        this.set_local_toast_message("Native import canceled; no items were added", cx);
                    });
                    true
                })
        });
    }

    pub(super) fn open_native_collection_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_collection_export_selection(window, cx);
    }
    pub(super) fn open_exchange_export(
        &mut self,
        profile: Option<rustman_application::domain::RunProfileId>,
        cx: &mut Context<Self>,
    ) {
        let view = cx.entity();
        self.open_deferred_dialog(cx, move |dialog, _, _| {
            let exclude = view.clone();
            let include = view.clone();
            dialog.title(if profile.is_some() { "Export saved workflow" } else { "Export native collections" })
                .child(Label::new(if profile.is_some() { "Exports this saved profile, ordered requests, rules and referenced collection/environment dependencies only. Drafts, responses, session secrets, certificates and local file contents are excluded." } else { "Exports all saved network requests, collections and workspace environments. Save edits first. Drafts, local services, history, responses and runtime connections are excluded." }).whitespace_normal())
                .child(Label::new(EXCHANGE_WARNING).whitespace_normal())
                .child(Label::new("Default: remove typed credentials, common credential headers and request-variable/environment values. Other user content is not redacted.").whitespace_normal())
                .child(v_flex().gap_2()
                    .child(Button::new("native-export-exclude").primary().label(tr("Export without credentials"))
                        .on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            exclude.update(cx, |this, cx| this.prompt_native_collection_export(false, profile, cx));
                        }))
                    .child(Button::new("native-export-include").label(tr("Include saved credentials and values"))
                        .on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            include.update(cx, |this, cx| this.prompt_native_collection_export(true, profile, cx));
                        })))
        });
    }

    fn prompt_native_collection_export(
        &mut self,
        include_credentials: bool,
        profile: Option<rustman_application::domain::RunProfileId>,
        cx: &mut Context<Self>,
    ) {
        let picker = cx.prompt_for_new_path(
            &default_dialog_directory(),
            Some(if profile.is_some() {
                "rustman-workflow.json"
            } else {
                "rustman-collections.json"
            }),
        );
        cx.spawn(async move |this, cx| {
            let result = picker.await;
            let _ = this.update(cx, |this, cx| {
                this.restore_workspace_focus(cx);
                match result {
                    Ok(Ok(Some(path))) => {
                        this.queue_gui_intent(
                            if let Some(id) = profile {
                                GuiIntent::ExportWorkflowBundle {
                                    id,
                                    path,
                                    include_credentials,
                                }
                            } else {
                                GuiIntent::ExportNativeCollections {
                                    path,
                                    include_credentials,
                                }
                            },
                            cx,
                        );
                    }
                    Ok(Ok(None)) => this.set_local_toast_message("Native export canceled", cx),
                    _ => {
                        this.set_local_error_message("Could not open native export destination", cx)
                    }
                }
            });
        })
        .detach();
    }
}
