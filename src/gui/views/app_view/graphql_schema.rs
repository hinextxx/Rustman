use gpui_kit::component::Disableable;
use super::*;
use gpui_kit::component::input::Input;
use gpui_kit::component::text::TextView;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct GraphqlSchemaDocument {
    pub(super) roots: Vec<GraphqlSchemaRoot>,
    pub(super) types: Vec<GraphqlSchemaType>,
}

#[derive(Default)]
pub(super) struct GraphqlSchemaCache {
    document: Option<std::sync::Arc<GraphqlSchemaDocument>>,
}
impl GraphqlSchemaCache {
    pub(super) fn replace(&mut self, source: Option<&serde_json::Value>) {
        self.document = source.and_then(parse_graphql_schema).map(std::sync::Arc::new);
    }
    pub(super) fn document(&self) -> Option<&GraphqlSchemaDocument> { self.document.as_deref() }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct GraphqlSchemaRoot {
    pub(super) operation: String,
    pub(super) type_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct GraphqlSchemaType {
    pub(super) kind: String,
    pub(super) name: String,
    pub(super) description: String,
    pub(super) fields: Vec<GraphqlSchemaField>,
    pub(super) input_fields: Vec<GraphqlSchemaInputValue>,
    pub(super) enum_values: Vec<GraphqlSchemaEnumValue>,
    pub(super) interfaces: Vec<String>,
    pub(super) possible_types: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct GraphqlSchemaField {
    pub(super) name: String,
    pub(super) description: String,
    pub(super) type_name: String,
    pub(super) arguments: Vec<GraphqlSchemaInputValue>,
    pub(super) deprecated: bool,
    pub(super) deprecation_reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct GraphqlSchemaInputValue {
    pub(super) name: String,
    pub(super) description: String,
    pub(super) type_name: String,
    pub(super) default_value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct GraphqlSchemaEnumValue {
    pub(super) name: String,
    pub(super) description: String,
    pub(super) deprecated: bool,
    pub(super) deprecation_reason: String,
}

fn string_value(value: Option<&serde_json::Value>) -> String {
    value
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn graphql_type_ref_label(value: Option<&serde_json::Value>) -> String {
    let Some(value) = value else {
        return "Unknown".to_string();
    };
    match value.get("kind").and_then(serde_json::Value::as_str) {
        Some("NON_NULL") => format!("{}!", graphql_type_ref_label(value.get("ofType"))),
        Some("LIST") => format!("[{}]", graphql_type_ref_label(value.get("ofType"))),
        _ => value
            .get("name")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("Unknown")
            .to_string(),
    }
}

fn parse_input_value(value: &serde_json::Value) -> Option<GraphqlSchemaInputValue> {
    let name = value.get("name")?.as_str()?.to_string();
    Some(GraphqlSchemaInputValue {
        name,
        description: string_value(value.get("description")),
        type_name: graphql_type_ref_label(value.get("type")),
        default_value: string_value(value.get("defaultValue")),
    })
}

fn parse_field(value: &serde_json::Value) -> Option<GraphqlSchemaField> {
    let name = value.get("name")?.as_str()?.to_string();
    Some(GraphqlSchemaField {
        name,
        description: string_value(value.get("description")),
        type_name: graphql_type_ref_label(value.get("type")),
        arguments: value
            .get("args")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(parse_input_value)
            .collect(),
        deprecated: value
            .get("isDeprecated")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        deprecation_reason: string_value(value.get("deprecationReason")),
    })
}

fn parse_enum_value(value: &serde_json::Value) -> Option<GraphqlSchemaEnumValue> {
    Some(GraphqlSchemaEnumValue {
        name: value.get("name")?.as_str()?.to_string(),
        description: string_value(value.get("description")),
        deprecated: value
            .get("isDeprecated")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        deprecation_reason: string_value(value.get("deprecationReason")),
    })
}

pub(super) fn parse_graphql_schema(schema: &serde_json::Value) -> Option<GraphqlSchemaDocument> {
    let schema = schema.pointer("/data/__schema")?;
    let roots = [
        ("Query", "queryType"),
        ("Mutation", "mutationType"),
        ("Subscription", "subscriptionType"),
    ]
    .into_iter()
    .filter_map(|(operation, key)| {
        schema
            .get(key)
            .and_then(|value| value.get("name"))
            .and_then(serde_json::Value::as_str)
            .map(|type_name| GraphqlSchemaRoot {
                operation: operation.to_string(),
                type_name: type_name.to_string(),
            })
    })
    .collect();

    let mut types = schema
        .get("types")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|value| {
            let name = value.get("name")?.as_str()?;
            if name.starts_with("__") {
                return None;
            }
            Some(GraphqlSchemaType {
                kind: string_value(value.get("kind")),
                name: name.to_string(),
                description: string_value(value.get("description")),
                fields: value
                    .get("fields")
                    .and_then(serde_json::Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(parse_field)
                    .collect(),
                input_fields: value
                    .get("inputFields")
                    .and_then(serde_json::Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(parse_input_value)
                    .collect(),
                enum_values: value
                    .get("enumValues")
                    .and_then(serde_json::Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(parse_enum_value)
                    .collect(),
                interfaces: value
                    .get("interfaces")
                    .and_then(serde_json::Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|item| item.get("name").and_then(serde_json::Value::as_str))
                    .map(str::to_string)
                    .collect(),
                possible_types: value
                    .get("possibleTypes")
                    .and_then(serde_json::Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|item| item.get("name").and_then(serde_json::Value::as_str))
                    .map(str::to_string)
                    .collect(),
            })
        })
        .collect::<Vec<_>>();
    types.sort_by_key(|left| left.name.to_lowercase());

    Some(GraphqlSchemaDocument { roots, types })
}

pub(super) fn graphql_schema_default_type(schema: &serde_json::Value) -> Option<String> {
    parse_graphql_schema(schema).and_then(|document| {
        document
            .roots
            .first()
            .map(|root| root.type_name.clone())
            .or_else(|| {
                document
                    .types
                    .first()
                    .map(|schema_type| schema_type.name.clone())
            })
    })
}

pub(super) fn graphql_schema_normalized_type(
    schema: &serde_json::Value,
    preferred: Option<&str>,
) -> Option<String> {
    let document = parse_graphql_schema(schema)?;
    preferred
        .and_then(|name| {
            document
                .types
                .iter()
                .find(|schema_type| schema_type.name == name)
                .map(|schema_type| schema_type.name.clone())
        })
        .or_else(|| document.roots.first().map(|root| root.type_name.clone()))
        .or_else(|| {
            document
                .types
                .first()
                .map(|schema_type| schema_type.name.clone())
        })
}

pub(super) fn graphql_schema_filtered_types<'a>(
    document: &'a GraphqlSchemaDocument,
    query: &str,
) -> Vec<&'a GraphqlSchemaType> {
    let query = query.trim().to_lowercase();
    document
        .types
        .iter()
        .filter(|schema_type| {
            query.is_empty()
                || schema_type.name.to_lowercase().contains(&query)
                || schema_type.description.to_lowercase().contains(&query)
                || schema_type.fields.iter().any(|field| {
                    field.name.to_lowercase().contains(&query)
                        || field.description.to_lowercase().contains(&query)
                        || field
                            .arguments
                            .iter()
                            .any(|argument| argument.name.to_lowercase().contains(&query))
                })
                || schema_type
                    .input_fields
                    .iter()
                    .any(|field| field.name.to_lowercase().contains(&query))
                || schema_type
                    .enum_values
                    .iter()
                    .any(|value| value.name.to_lowercase().contains(&query))
        })
        .collect()
}

fn graphql_schema_input_signature(value: &GraphqlSchemaInputValue) -> String {
    if value.default_value.is_empty() {
        format!("{}: {}", value.name, value.type_name)
    } else {
        format!(
            "{}: {} = {}",
            value.name, value.type_name, value.default_value
        )
    }
}

fn graphql_schema_field_signature(field: &GraphqlSchemaField) -> String {
    let arguments = if field.arguments.is_empty() {
        String::new()
    } else {
        format!(
            "({})",
            field
                .arguments
                .iter()
                .map(graphql_schema_input_signature)
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    format!("{}{}: {}", field.name, arguments, field.type_name)
}

pub(super) fn graphql_schema_type_markdown(schema_type: &GraphqlSchemaType) -> String {
    let mut lines = vec![
        format!("# {}", schema_type.name),
        String::new(),
        format!("`{}`", schema_type.kind),
    ];
    if !schema_type.description.is_empty() {
        lines.extend([String::new(), schema_type.description.clone()]);
    }
    if !schema_type.interfaces.is_empty() {
        lines.extend([
            String::new(),
            format!("Implements: `{}`", schema_type.interfaces.join("`, `")),
        ]);
    }
    if !schema_type.possible_types.is_empty() {
        lines.extend([
            String::new(),
            format!(
                "Possible types: `{}`",
                schema_type.possible_types.join("`, `")
            ),
        ]);
    }
    if !schema_type.fields.is_empty() {
        lines.extend([String::new(), "## Fields".to_string()]);
        for field in &schema_type.fields {
            lines.extend([
                String::new(),
                format!("`{}`", graphql_schema_field_signature(field)),
            ]);
            if !field.description.is_empty() {
                lines.push(field.description.clone());
            }
            if field.deprecated {
                lines.push(format!(
                    "Deprecated: {}",
                    if field.deprecation_reason.is_empty() {
                        "No reason provided"
                    } else {
                        &field.deprecation_reason
                    }
                ));
            }
        }
    }
    if !schema_type.input_fields.is_empty() {
        lines.extend([String::new(), "## Input fields".to_string()]);
        for field in &schema_type.input_fields {
            lines.extend([
                String::new(),
                format!("`{}`", graphql_schema_input_signature(field)),
            ]);
            if !field.description.is_empty() {
                lines.push(field.description.clone());
            }
        }
    }
    if !schema_type.enum_values.is_empty() {
        lines.extend([String::new(), "## Values".to_string()]);
        for value in &schema_type.enum_values {
            lines.extend([String::new(), format!("`{}`", value.name)]);
            if !value.description.is_empty() {
                lines.push(value.description.clone());
            }
            if value.deprecated {
                lines.push(format!(
                    "Deprecated: {}",
                    if value.deprecation_reason.is_empty() {
                        "No reason provided"
                    } else {
                        &value.deprecation_reason
                    }
                ));
            }
        }
    }
    lines.join("\n")
}

impl RustmanAppView {
    fn render_graphql_schema_navigation(
        &self,
        document: &GraphqlSchemaDocument,
        search_query: &str,
        selected_type: Option<&str>,
        cx: &Context<Self>,
    ) -> AnyElement {
        use gpui_kit::component::{v_virtual_list, VirtualListScrollHandle};
        use std::rc::Rc;
        let show_roots = search_query.trim().is_empty();
        let mut rows = if show_roots {
            document.roots.iter().map(|root| (root.type_name.clone(), root.operation.clone())).collect::<Vec<_>>()
        } else { Vec::new() };
        let types = graphql_schema_filtered_types(document, search_query);
        rows.extend(types.into_iter().filter(|t| !show_roots || !document.roots.iter().any(|r| r.type_name == t.name))
            .map(|t| (t.name.clone(), t.kind.clone())));
        let count = rows.len();
        let selected_type = selected_type.map(str::to_string);
        let sizes = Rc::new(vec![size(px(0.), px(32.)); count]);
        let scroll = VirtualListScrollHandle::from(self.graphql.schema_list_scroll.clone());
        v_flex().w(px(180.)).min_w(px(160.)).h_full().min_h_0().overflow_hidden()
            .border_r_1().border_color(cx.theme().border)
            .child(v_flex().flex_shrink_0().gap_1().p_2().border_b_1().border_color(cx.theme().border)
                .child(Input::new(&self.graphql.schema_search_input).small()
                    .prefix(Icon::new(IconName::Search).size(px(12.))).cleanable(true))
                .child(div().text_xs().text_color(cx.theme().muted_foreground).child(format!("Types ({count})"))))
            .child(v_flex().flex_1().min_h_0().overflow_hidden()
                .child(v_virtual_list(cx.entity(), "graphql-schema-type-list", sizes, move |_, range, _, cx| {
                    range.map(|index| {
                        let (name, kind) = &rows[index];
                        let name = name.clone();
                        navigation_list_item(("graphql-schema-type", index), cx.theme())
                            .h(px(32.)).selected(selected_type.as_ref() == Some(&name))
                            .child(h_flex().w_full().min_w_0().justify_between().gap_2()
                                .child(div().min_w_0().truncate().child(name.clone()))
                                .child(div().text_xs().text_color(cx.theme().muted_foreground).child(kind.clone())))
                            .on_click(cx.listener(move |this, _, _, cx| this.select_graphql_schema_type(name.clone(), cx)))
                            .into_any_element()
                    }).collect()
                }).track_scroll(&scroll))
                .vertical_scrollbar(&scroll))
            .into_any_element()
    }

    fn render_graphql_schema_detail(
        &self,
        schema_type: Option<&GraphqlSchemaType>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let content = if let Some(schema_type) = schema_type {
            TextView::markdown(
                "graphql-schema-type-detail",
                graphql_schema_type_markdown(schema_type))
            .size_full()
            .scrollable(true)
            .selectable(true)
            .into_any_element()
        } else {
            self.render_empty_state(
                cx,
                "Select a schema type",
                "Search or select a root type to inspect its fields.",
            )
            .into_any_element()
        };

        v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .p_3()
            .overflow_hidden()
            .child(content)
            .into_any_element()
    }

    pub(super) fn render_graphql_schema_explorer(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let document = self.graphql.schema_presentation.document();
        let search_query = self
            .graphql
            .schema_search_input
            .read(cx)
            .value()
            .to_string();
        let selected_type = self.graphql.schema_selected_type.as_deref();
        let content = if let Some(document) = document.as_ref() {
            let selected_schema_type = selected_type.and_then(|name| {
                document
                    .types
                    .iter()
                    .find(|schema_type| schema_type.name == name)
            });
            h_flex()
                .flex_1()
                .min_h_0()
                .child(self.render_graphql_schema_navigation(
                    document,
                    &search_query,
                    selected_type,
                    cx,
                ))
                .child(self.render_graphql_schema_detail(selected_schema_type, window, cx))
                .into_any_element()
        } else {
            self.render_empty_state(
                cx,
                "Schema unavailable",
                "Connect to a GraphQL endpoint to load its schema.",
            )
            .into_any_element()
        };

        v_flex()
            .w(px(420.))
            .min_w(px(320.))
            .h_full()
            .min_h_0()
            .overflow_hidden()
            .border_l_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .child(
                h_flex()
                    .h_10()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        h_flex()
                            .gap_2()
                            .child(Icon::new(IconName::BookOpen).size(px(14.)))
                            .child(tr("Schema explorer")),
                    )
                    .child(
                        Button::new("graphql-schema-close")
                            .xsmall()
                            .ghost()
                            .tooltip(tr("Close schema explorer"))
                            .icon(Icon::new(IconName::Close).size(px(13.)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_graphql_schema_explorer(cx);
                            })),
                    ),
            )
            .child(v_flex().flex_shrink_0().gap_2().p_2()
                .child(div().text_xs().text_color(cx.theme().muted_foreground).child(self.graphql.schema_lifecycle.label()))
                .child(h_flex().gap_1().flex_wrap()
                    .child(Button::new("graphql-schema-append").small().label(tr("Add operation...")).disabled(self.graphql.is_operation_pending || self.graphql.schema.is_none())
                        .on_click(cx.listener(|view, _, window, cx| view.add_graphql_schema_operation(window, cx))))
                    .child(Button::new("graphql-syntax-check").small().label(tr("Check syntax")).on_click(cx.listener(|view, _, _, cx| view.validate_graphql_draft(cx)))))
                .child(Button::new("graphql-schema-refresh").small()
                    .label(if self.graphql.schema_lifecycle.is_loading() { tr("Cancel refresh") } else { tr("Refresh schema") })
                    .disabled(self.graphql.is_operation_pending)
                    .tooltip("Reconnect and introspect current inputs without replacing the query. Finish or cancel the active operation first.")
                    .on_click(cx.listener(|this, _, _, cx| this.refresh_graphql_schema(cx)))))
            .child(content)
            .into_any_element()
    }

    pub(super) fn toggle_graphql_schema_explorer(&mut self, cx: &mut Context<Self>) {
        self.graphql.schema_panel_open = !self.graphql.schema_panel_open;
        if self.graphql.schema_panel_open && self.graphql.schema_selected_type.is_none() {
            self.graphql.schema_selected_type = self
                .graphql
                .schema
                .as_ref()
                .and_then(graphql_schema_default_type);
        }
        cx.notify();
    }

    pub(super) fn select_graphql_schema_type(&mut self, type_name: String, cx: &mut Context<Self>) {
        self.graphql.schema_selected_type = Some(type_name);
        cx.notify();
    }
}
