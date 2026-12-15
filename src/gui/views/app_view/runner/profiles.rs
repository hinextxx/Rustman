use super::*;

#[derive(Clone)]
pub(super) struct ProfileChoice {
    pub id: Option<RunProfileId>,
    pub name: String,
}
impl SelectItem for ProfileChoice {
    type Value = Option<RunProfileId>;
    fn title(&self) -> SharedString {
        self.name.clone().into()
    }
    fn value(&self) -> &Self::Value {
        &self.id
    }
}
impl RunnerViewState {
    pub(super) fn profile_dirty(&self, cx: &App) -> bool {
        let Some(saved) = self
            .profiles
            .profiles
            .iter()
            .find(|p| Some(p.id) == self.loaded_profile)
        else {
            return true;
        };
        let ids = self
            .catalog
            .requests
            .iter()
            .filter(|r| self.selected.contains(&r.id.to_string()))
            .map(|r| r.id)
            .collect::<Vec<_>>();
        let rules = self
            .rules
            .iter()
            .filter(|r| ids.contains(&r.request_id))
            .collect::<Vec<_>>();
        saved.fixtures != self.fixtures || saved.name != self.profile_name.read(cx).value().trim()
            || saved.request_ids != ids
            || saved.environment
                != self
                    .environment
                    .read(cx)
                    .selected_value()
                    .copied()
                    .flatten()
            || parse_options(
                &self.iterations.read(cx).value(),
                &self.delay.read(cx).value(),
                &self.timeout.read(cx).value(),
                self.stop_on_failure,
            )
            .ok()
            .as_ref()
                != Some(&saved.options)
            || rules.len() != saved.rules.len()
            || rules.iter().any(|r| !saved.rules.contains(r))
    }
}
impl RustmanAppView {
    pub(super) fn set_runner_profiles(
        &mut self,
        profiles: ProfileSet,
        selected: Option<RunProfileId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(r) = self.runner.as_mut() else {
            return;
        };
        let mut choices = vec![ProfileChoice {
            id: None,
            name: "Unsaved configuration".into(),
        }];
        choices.extend(
            profiles
                .profiles
                .iter()
                .filter(|p| p.collection == r.catalog.collection)
                .map(|p| ProfileChoice {
                    id: Some(p.id),
                    name: p.name.clone(),
                }),
        );
        r.profile_selection.update(cx, |state, cx| {
            state.set_items(choices, window, cx);
            state.set_selected_value(&selected, window, cx);
        });
        r.loaded_profile = selected;
        if let Some(profile) = profiles.profiles.iter().find(|p| Some(p.id) == selected) {
            r.profile_name.update(cx, |state, cx| {
                state.set_value(profile.name.clone(), window, cx)
            });
        }
        r.profiles = profiles;
        cx.notify();
    }
    pub(super) fn apply_runner_profile(
        &mut self,
        profile: &RunProfile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(r) = self.runner.as_mut() else {
            return;
        };
        r.fixtures = profile.fixtures.clone();
        r.rules = profile.rules.clone();
        r.selected = profile
            .request_ids
            .iter()
            .map(ToString::to_string)
            .collect();
        r.catalog.requests.sort_by_key(|request| {
            profile
                .request_ids
                .iter()
                .position(|id| *id == request.id)
                .unwrap_or(usize::MAX)
        });
        r.environment.update(cx, |state, cx| {
            state.set_selected_value(&profile.environment, window, cx)
        });
        r.iterations.update(cx, |state, cx| {
            state.set_value(profile.options.iterations.to_string(), window, cx)
        });
        r.delay.update(cx, |state, cx| {
            state.set_value(profile.options.delay_ms.to_string(), window, cx)
        });
        r.timeout.update(cx, |state, cx| {
            state.set_value(profile.options.timeout_ms.to_string(), window, cx)
        });
        r.stop_on_failure = profile.options.stop_on_failure;
        r.detail = "Loaded run profile; no requests were executed".into();
        cx.notify();
    }
    pub(super) fn save_runner_profile_draft(&mut self, duplicate: bool, cx: &mut Context<Self>) {
        let Some(r) = self.runner.as_ref() else {
            return;
        };
        let options = match parse_options(
            &r.iterations.read(cx).value(),
            &r.delay.read(cx).value(),
            &r.timeout.read(cx).value(),
            r.stop_on_failure,
        ) {
            Ok(v) => v,
            Err(error) => {
                self.set_local_error_message(error, cx);
                return;
            }
        };
        let name = r.profile_name.read(cx).value().trim().to_string();
        let profile = RunProfile {
            fixtures: r.fixtures.clone(),
            rules: r
                .rules
                .iter()
                .filter(|entry| r.selected.contains(&entry.request_id.to_string()))
                .cloned()
                .collect(),
            id: if duplicate {
                RunProfileId::new()
            } else {
                r.loaded_profile.unwrap_or_default()
            },
            name: if duplicate {
                format!("Copy of {name}")
            } else {
                name
            },
            collection: r.catalog.collection,
            request_ids: r
                .catalog
                .requests
                .iter()
                .filter(|v| r.selected.contains(&v.id.to_string()))
                .map(|v| v.id)
                .collect(),
            environment: r.environment.read(cx).selected_value().copied().flatten(),
            options,
        };
        if let Err(error) = profile.validate() {
            self.set_local_error_message(error, cx);
            return;
        }
        self.queue_gui_intent(
            GuiIntent::SaveRunnerProfile {
                profile,
                expected: r.profiles.revision,
            },
            cx,
        );
    }
    fn prompt_delete_runner_profile(&mut self, cx: &mut Context<Self>) {
        let Some(r) = self.runner.as_ref() else {
            return;
        };
        let Some(id) = r
            .profile_selection
            .read(cx)
            .selected_value()
            .copied()
            .flatten()
        else {
            return;
        };
        let expected = r.profiles.revision;
        let view = cx.entity();
        self.open_deferred_confirmation(cx,move |dialog,_,_| {
            let view = view.clone();
            dialog.title(tr("Delete run profile?"))
                .child(Label::new("Only this saved configuration is deleted. Requests, environments and reports are unchanged.").whitespace_normal())
                .confirm()
                .on_ok(move |_,_,cx|view.update(cx,|this,cx|this.queue_gui_intent(GuiIntent::DeleteRunnerProfile{id,expected},cx)))
        });
    }
    pub(super) fn render_runner_profiles(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let r = self.runner.as_ref().expect("runner initialized");
        let busy = r.running.is_some();
        let selected = r
            .profile_selection
            .read(cx)
            .selected_value()
            .copied()
            .flatten();
        h_flex()
            .items_center()
            .flex_shrink_0()
            .flex_wrap()
            .gap_2()
            .child(
                div()
                    .w(px(210.))
                    .child(Select::new(&r.profile_selection).w_full().disabled(busy)),
            )
            .child(
                Button::new("runner-profile-load")
                    .label(tr("Load"))
                    .disabled(busy || selected.is_none())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(id) = selected {
                            this.queue_gui_intent(GuiIntent::LoadRunnerProfile { id }, cx);
                        }
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(140.))
                    .child(Input::new(&r.profile_name).disabled(busy)),
            )
            .child(
                Button::new("runner-profile-save")
                    .label(if r.profile_dirty(cx) {
                        "Save *"
                    } else {
                        tr("Save")
                    })
                    .tooltip(tr("An asterisk marks unsaved profile changes"))
                    .disabled(busy)
                    .on_click(
                        cx.listener(|this, _, _, cx| this.save_runner_profile_draft(false, cx)),
                    ),
            )
            .child(
                Button::new("runner-profile-bundle")
                    .label(tr("Bundle"))
                    .tooltip(tr("Export the saved workflow; save profile changes first"))
                    .disabled(busy || r.loaded_profile.is_none() || r.profile_dirty(cx))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(id) = this.runner.as_ref().and_then(|r| r.loaded_profile) {
                            this.open_exchange_export(Some(id), cx);
                        }
                    })),
            )
            .child(
                Button::new("runner-profile-copy")
                    .icon(IconName::Copy)
                    .tooltip(tr("Save current configuration as a new profile"))
                    .disabled(busy)
                    .on_click(
                        cx.listener(|this, _, _, cx| this.save_runner_profile_draft(true, cx)),
                    ),
            )
            .child(
                Button::new("runner-profile-delete")
                    .icon(IconName::Delete)
                    .tooltip(tr("Delete selected profile"))
                    .disabled(busy || selected.is_none())
                    .on_click(cx.listener(|this, _, _, cx| this.prompt_delete_runner_profile(cx))),
            )
            .child(
                Button::new("runner-profile-reload")
                    .icon(IconName::Redo)
                    .tooltip(tr("Reload profiles and discard unsaved run configuration"))
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(r) = &this.runner {
                            this.queue_gui_intent(
                                GuiIntent::LoadRunner {
                                    collection_id: r.catalog.collection.to_string(),
                                },
                                cx,
                            );
                        }
                    })),
            )
    }
}
