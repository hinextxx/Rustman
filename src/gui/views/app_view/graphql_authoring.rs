use super::*;
use gpui_kit::component::{Disableable, WindowExt, select::{Select, SelectEvent}, text::TextView};
use rustman_application::schema_authoring;

struct SchemaPane {
    schema: serde_json::Value,
    roots: Entity<SelectState<SearchableVec<String>>>,
    paths: Entity<SelectState<SearchableVec<String>>>,
    operation: Option<schema_authoring::RootOperation>,
    error: Option<&'static str>,
    revision: u64,
}
struct ApplySchemaOperation { source: String, variables: Vec<String> }
impl EventEmitter<ApplySchemaOperation> for SchemaPane {}
impl SchemaPane {
    fn new(schema: serde_json::Value, labels: Vec<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let roots = cx.new(|cx| SelectState::new(SearchableVec::new(labels), Some(IndexPath::default()), window, cx).searchable(true));
        let paths = cx.new(|cx| SelectState::new(SearchableVec::new(Vec::<String>::new()), None, window, cx).searchable(true));
        cx.subscribe_in(&roots, window, |this, _, _: &SelectEvent<SearchableVec<String>>, window, cx| this.refresh_paths(window, cx)).detach();
        cx.subscribe(&paths, |this, _, _: &SelectEvent<SearchableVec<String>>, cx| this.refresh(cx)).detach();
        let mut pane = Self { schema, roots, paths, operation: None, error: None, revision: 0 };
        pane.refresh_paths(window, cx);
        pane
    }
    fn refresh_paths(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let result = self.roots.read(cx).selected_value().ok_or("Select a root field")
            .and_then(|label| schema_authoring::graphql_selection_paths(&self.schema, label));
        match result {
            Ok(paths) => {
                self.paths.update(cx, |state, cx| {
                    state.set_items(SearchableVec::new(paths), window, cx);
                    state.set_selected_index(Some(IndexPath::default()), window, cx);
                });
                self.refresh(cx);
            },
            Err(error) => { self.operation = None; self.error = Some(error); cx.notify(); }
        }
    }
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let result = self.roots.read(cx).selected_value().zip(self.paths.read(cx).selected_value())
            .ok_or("Select a root and nested field")
            .and_then(|(label, path)| schema_authoring::graphql_selected_operation(&self.schema, label, path));
        match result {
            Ok(operation) => { self.operation = Some(operation); self.error = None; },
            Err(error) => { self.operation = None; self.error = Some(error); },
        }
        self.revision += 1;
        cx.notify();
    }
}
impl Render for SchemaPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let source = self.operation.as_ref().map_or("", |o| o.source.as_str());
        let variables = self.operation.as_ref().map_or_else(Vec::new, |o| o.required_variables.clone());
        v_flex().size_full().min_h_0().gap_2()
            .child(div().flex_shrink_0().child(tr("Root operation")))
            .child(div().h(ui_layout::FORM_CONTROL_HEIGHT).flex_shrink_0().child(Select::new(&self.roots).w_full()))
            .child(div().flex_shrink_0().child("Nested selection (4 levels / 256 paths; nested required arguments and union fragments remain manual)"))
            .child(div().h(ui_layout::FORM_CONTROL_HEIGHT).flex_shrink_0().child(Select::new(&self.paths).w_full()))
            .child(div().flex_shrink_0().child(format!("Required variables: {}", if variables.is_empty() { "none".into() } else { variables.join(", ") })))
            .when_some(self.error, |view, error| view.child(error))
            .child(div().flex_1().min_h_0().relative().overflow_hidden().child(div().absolute().inset_0().child(TextView::markdown(
                ElementId::Name(format!("graphql-schema-preview-{}-{}", cx.entity_id(), self.revision).into()),
                markdown_code_block("graphql", source)).scrollable(true).selectable(true))))
            .child(div().h(ui_layout::FORM_CONTROL_HEIGHT).flex_shrink_0().child(Button::new("append-schema-operation").w_full().primary().label(tr("Append and prepare missing variables"))
                .disabled(self.operation.is_none())
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(operation) = &this.operation {
                        cx.emit(ApplySchemaOperation { source: operation.source.clone(), variables: operation.required_variables.clone() });
                    }
                }))))
    }
}

impl RustmanAppView {
    pub(super) fn add_graphql_schema_operation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(schema) = self.graphql.schema.clone() else { return; };
        let labels = match schema_authoring::graphql_root_operations(&schema) {
            Ok(values) if !values.is_empty() => values.into_iter().map(|o| o.label).collect(),
            Ok(_) => { self.set_local_error_message("No supported root fields in schema", cx); return; }
            Err(error) => { self.set_local_error_message(error, cx); return; }
        };
        let query = self.graphql.query_input.read(cx).value().to_string();
        let variables = self.graphql.variables_input.read(cx).value().to_string();
        let identity = self.workspaces.identity();
        let index = self.graphql.active_draft_index;
        let pane = cx.new(|cx| SchemaPane::new(schema.clone(), labels, window, cx));
        cx.subscribe_in(&pane, window, move |view, _, event: &ApplySchemaOperation, window, cx| {
            if view.workspaces.identity() != identity || view.workspaces.frozen || view.shutdown_pending
                || view.graphql.active_draft_index != index || view.graphql.is_operation_pending
                || view.graphql.query_input.read(cx).value().as_ref() != query
                || view.graphql.variables_input.read(cx).value().as_ref() != variables
                || view.graphql.schema.as_ref() != Some(&schema) {
                view.set_local_error_message("Draft, workspace or schema changed; reopen operation preview", cx); return;
            }
            let result = schema_authoring::append_graphql_operation(&query, &event.source)
                .and_then(|next| schema_authoring::prepare_graphql_variables(&variables, &event.variables).map(|values| (next, values)));
            match result {
                Ok((query, variables)) => {
                    let preferred = view.selected_graphql_operation_name(cx);
                    view.graphql.query_input.update(cx, |input, cx| input.set_value(query, window, cx));
                    view.graphql.variables_input.update(cx, |input, cx| input.set_value(variables, window, cx));
                    view.sync_graphql_operations(&preferred, window, cx);
                    view.queue_active_graphql_update(cx);
                    view.schedule_gui_session_save(cx);
                    window.close_dialog(cx);
                    view.set_local_toast_message("Operation appended. Fill required null placeholders and select the operation before Run. Nothing was sent.", cx);
                },
                Err(error) => view.set_local_error_message(error, cx),
            }
        }).detach();
        self.open_deferred_dialog(cx, move |dialog, window, _| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(880.));
            layout.frame(dialog).title(tr("Append schema operation"))
                .child("Review one nested branch. Existing query and variable values are preserved; missing required variable keys receive null placeholders, not valid defaults. Cached schema is not endpoint validation. Apply never sends.")
                .child(layout.pane(px(370.)).child(pane.clone()))
        });
    }

    pub(super) fn validate_graphql_draft(&mut self, cx: &mut Context<Self>) {
        match schema_authoring::validate_graphql_syntax(self.graphql.query_input.read(cx).value().as_ref()) {
            Ok(()) => self.set_local_toast_message("Query syntax is valid; endpoint schema and variable values have not been validated. Nothing was sent.", cx),
            Err(error) => self.set_local_error_message(error, cx),
        }
    }
}
