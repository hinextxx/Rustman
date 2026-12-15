//! Short-lived dataset authoring. Import only reads a file; it never starts a run.
use super::*;
use gpui_kit::component::{
    input::{Editor, EditorState, InputEvent},
    select::SelectEvent,
};
use rustman_application::runner::inputs::csv_dataset::CsvDataset;
use std::sync::Arc;

#[derive(Clone)]
struct Target(Option<String>);
impl SelectItem for Target {
    type Value = Option<String>;
    fn title(&self) -> SharedString {
        self.0
            .clone()
            .unwrap_or_else(|| "Skip column".into())
            .into()
    }
    fn value(&self) -> &Self::Value {
        &self.0
    }
}
struct Preview {
    csv: Arc<CsvDataset>,
    mapping: Vec<Entity<SelectState<Vec<Target>>>>,
}
impl TableDelegate for Preview {
    fn columns_count(&self, _: &App) -> usize {
        self.csv.headers().len()
    }
    fn rows_count(&self, _: &App) -> usize {
        self.csv.rows().len() + 1
    }
    fn column(&self, col: usize, _: &App) -> Column {
        Column::new(format!("dataset-{col}"), self.csv.headers()[col].clone())
            .width(px(185.))
            .movable(false)
            .selectable(false)
            .resizable(true)
    }
    fn render_td(
        &mut self,
        row: usize,
        col: usize,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        if row == 0 {
            Select::new(&self.mapping[col])
                .small()
                .w_full()
                .into_any_element()
        } else {
            Label::new(self.csv.rows()[row - 1][col].clone())
                .text_sm()
                .truncate()
                .into_any_element()
        }
    }
}
pub(super) struct DatasetEditor {
    allowed: Vec<String>,
    json: Entity<EditorState>,
    table: Option<Entity<TableState<Preview>>>,
    csv_active: bool,
    loading: bool,
    error: Option<String>,
    _json_subscription: Subscription,
    mapping_subscriptions: Vec<Subscription>,
}
impl DatasetEditor {
    pub(super) fn new(allowed: Vec<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let json = cx.new(|cx| {
            EditorState::new(window, cx).language("json").placeholder(
                "Optional JSON array: [{\"variables\":[{\"name\":\"NAME\",\"value\":\"value\"}]}]",
            )
        });
        let subscription = cx.subscribe(&json, |_, _, _: &InputEvent, cx| cx.notify());
        Self {
            allowed,
            json,
            table: None,
            csv_active: false,
            loading: false,
            error: None,
            _json_subscription: subscription,
            mapping_subscriptions: vec![],
        }
    }
    pub(super) fn current(&self, cx: &App) -> Result<RuntimeInputs, String> {
        if self.loading {
            return Err("Wait for CSV preview or cancel the dialog".into());
        }
        let inputs = if self.csv_active {
            let table = self
                .table
                .as_ref()
                .ok_or("Import CSV first")?
                .read(cx)
                .delegate();
            let mapping = table
                .mapping
                .iter()
                .map(|m| m.read(cx).selected_value().cloned().flatten())
                .collect::<Vec<_>>();
            table.csv.map(&mapping, &self.allowed)?
        } else {
            RuntimeInputs::from_dataset_json(&self.json.read(cx).value())?
        };
        if inputs
            .dataset
            .iter()
            .flat_map(|r| &r.variables)
            .any(|v| !self.allowed.contains(&v.name))
        {
            return Err("Dataset contains an undeclared runtime variable".into());
        }
        Ok(inputs)
    }
    pub(super) fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.json.update(cx, |s, cx| s.set_value("", window, cx));
        self.table = None;
        self.mapping_subscriptions.clear();
        self.csv_active = false;
        self.error = None;
        cx.notify();
    }
    fn accept(&mut self, csv: CsvDataset, window: &mut Window, cx: &mut Context<Self>) {
        self.mapping_subscriptions.clear();
        let mapping = csv
            .headers()
            .iter()
            .map(|header| {
                let mut choices = vec![Target(None)];
                choices.extend(self.allowed.iter().cloned().map(|v| Target(Some(v))));
                let index = self
                    .allowed
                    .iter()
                    .position(|v| v == header)
                    .map_or(0, |i| i + 1);
                let select =
                    cx.new(|cx| SelectState::new(choices, Some(IndexPath::new(index)), window, cx));
                self.mapping_subscriptions.push(
                    cx.subscribe(&select, |_, _, _: &SelectEvent<Vec<Target>>, cx| {
                        cx.notify()
                    }),
                );
                select
            })
            .collect();
        self.table = Some(cx.new(|cx| {
            TableState::new(
                Preview {
                    csv: Arc::new(csv),
                    mapping,
                },
                window,
                cx,
            )
        }));
        self.csv_active = true;
        self.error = None;
    }
    fn import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        self.loading = true;
        self.error = None;
        let handle = window.window_handle();
        let picker = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Preview run-local CSV (maximum 256 KiB)".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = match picker.await {
                Ok(Ok(Some(paths))) => {
                    cx.background_executor()
                        .spawn(async move {
                            let path = paths.first().ok_or("No CSV file selected")?;
                            let bytes =
                                rustman_application::payloads::read_file(path).map_err(|_| {
                                    "Choose a readable regular CSV file of at most 256 KiB"
                                })?;
                            CsvDataset::parse(&bytes).map(Some)
                        })
                        .await
                }
                Ok(Ok(None)) => Ok(None),
                _ => Err("Could not open the CSV picker".into()),
            };
            let _ = cx.update_window(handle, |_, window, cx| {
                this.update(cx, |this, cx| {
                    this.loading = false;
                    match result {
                        Ok(Some(csv)) => this.accept(csv, window, cx),
                        Ok(None) => {}
                        Err(error) => this.error = Some(error),
                    }
                    cx.notify();
                })
            });
        })
        .detach();
        cx.notify();
    }
}
impl Render for DatasetEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let result = self.current(cx);
        let summary = result.as_ref().map(|v| {
            if v.dataset.is_empty() {
                "No dataset / one execution sequence".into()
            } else {
                format!(
                    "{} rows / values remain strings and run-local",
                    v.dataset.len()
                )
            }
        });
        v_flex().w_full().gap_2()
            .child(h_flex().items_center().flex_wrap().gap_2()
                .child(Label::new(tr("Run-local dataset")).text_sm().flex_1())
                .child(Button::new("dataset-json").small().label("JSON").selected(!self.csv_active).disabled(self.loading)
                    .on_click(cx.listener(|this, _, _, cx| { this.csv_active = false; cx.notify(); })))
                .child(Button::new("dataset-csv").small().label("CSV").selected(self.csv_active).disabled(self.table.is_none() || self.loading)
                    .on_click(cx.listener(|this, _, _, cx| { this.csv_active = true; cx.notify(); })))
                .child(Button::new("dataset-import").small().label(if self.loading { "Reading..." } else { "Import CSV" }).disabled(self.loading)
                    .on_click(cx.listener(|this, _, window, cx| this.import(window, cx))))
                .child(Button::new("dataset-clear").small().label(tr("Clear")).disabled(self.loading)
                    .on_click(cx.listener(|this, _, window, cx| this.clear(window, cx)))))
            .child(Label::new("Preview values are visible here, not saved. Map columns in the first table row; unmatched columns are skipped. Empty mapped cells are rejected. Leave shared variables empty when every dataset row supplies them.").text_xs().whitespace_normal())
            .child(div().h(px(210.)).min_w_0().overflow_hidden()
                .when(!self.csv_active, |v| v.child(Editor::new(&self.json).size_full()))
                .when(self.csv_active, |v| v.when_some(self.table.as_ref(), |v, t| v.child(DataTable::new(t)))))
            .when_some(summary.ok(), |v, text: String| v.child(Label::new(text).text_xs()))
            .when_some(self.error.clone().or_else(|| result.err()), |v, text| v.child(Label::new(text).text_xs().text_color(cx.theme().danger).whitespace_normal()))
    }
}
