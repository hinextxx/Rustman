use super::*;
use gpui_kit::component::{
    input::Input,
    list::ListItem,
    tree::{tree, TreeItem, TreeState},
    text::TextView,
};
use rustman_application::json_inspection::JsonDocument;

struct JsonPane {
    document: JsonDocument,
    pointer: Entity<InputState>,
    tree: Entity<TreeState>,
    preview: SharedString,
    error: Option<&'static str>,
    limited: bool,
    revision: u64,
}

struct CaptureVariable(String);
impl EventEmitter<CaptureVariable> for JsonPane {}
impl JsonPane {
    fn new(document: JsonDocument, window: &mut Window, cx: &mut Context<Self>) -> Self {
        fn item(node: rustman_application::json_inspection::JsonTreeNode) -> TreeItem {
            TreeItem::new(node.pointer, node.label).children(node.children.into_iter().map(item))
        }
        let presentation = document.tree();
        let tree = cx.new(|cx| TreeState::new(cx).items(vec![item(presentation.root).expanded(true)]));
        let pointer = cx.new(|cx| {
            InputState::new(window, cx)
                .localized_placeholder("JSON Pointer: /items/0/name (empty = root)", window, cx)
                .validate(|text, _| text.len() <= 512)
        });
        cx.observe_in(&tree, window, |this, tree, window, cx| {
            let selected = tree.read(cx).selected_entry().map(|entry| entry.item().id.clone());
            if let Some(selected) = selected {
                if this.pointer.read(cx).value() != selected {
                    this.pointer.update(cx, |input, cx| input.set_value(selected, window, cx));
                    this.inspect(cx);
                }
            }
        }).detach();
        Self {
            document,
            pointer,
            tree,
            preview: SharedString::default(),
            error: None,
            limited: presentation.limited,
            revision: 0,
        }
    }
    fn inspect(&mut self, cx: &mut Context<Self>) {
        match self
            .document
            .inspect(self.pointer.read(cx).value().as_ref())
        {
            Ok(text) => {
                self.preview = markdown_code_block("json", &text).into();
                self.error = None;
                self.revision += 1;
            }
            Err(error) => {
                self.error = Some(error);
                self.preview = SharedString::default();
                self.revision += 1;
            }
        }
        cx.notify();
    }
}
impl Render for JsonPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .min_h_0()
            .gap_2()
            .when(self.limited, |view| view.child(
                "Tree limited to 1000 nodes / 128 KiB of paths; labels are previews. Enter another pointer explicitly.",
            ))
            .child(
                h_flex()
                    .gap_2()
                    .flex_shrink_0()
                    .child(div().flex_1().min_w_0().child(Input::new(&self.pointer)))
                    .child(
                        Button::new("capture-json-scalar")
                            .label(tr("Use as variable..."))
                            .on_click(cx.listener(|this, _, _, cx| {
                                match this.document.scalar_value(this.pointer.read(cx).value().as_ref()) {
                                    Ok(value) => cx.emit(CaptureVariable(value)),
                                    Err(error) => { this.error = Some(error); cx.notify(); }
                                }
                            })),
                    )
                    .child(
                        Button::new("inspect-json-pointer")
                            .label(tr("Inspect"))
                            .on_click(cx.listener(|this, _, _, cx| this.inspect(cx))),
                    )
                    .child(
                        Button::new("copy-json-pointer")
                            .label(tr("Copy pointer"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    this.pointer.read(cx).value().to_string(),
                                ));
                            })),
                    ),
            )
            .child(Button::new("copy-json-value").label(tr("Copy JSON value"))
                .on_click(cx.listener(|this, _, _, cx| {
                    match this.document.inspect(this.pointer.read(cx).value().as_ref()) {
                        Ok(value) => cx.write_to_clipboard(ClipboardItem::new_string(value)),
                        Err(error) => { this.error = Some(error); cx.notify(); }
                    }
                })))
            .when_some(self.error, |view, error| view.child(error))
            .child(
                h_flex().flex_1().min_h_0().min_w_0().items_stretch().overflow_hidden().gap_2()
                .child(div().w(px(280.)).flex_shrink_0().min_h_0().relative().overflow_hidden()
                    .child(div().absolute().inset_0().child(tree(&self.tree, |ix, entry, _, _, cx| {
                        ListItem::new(ix).w_full().pl(px(12. + 16. * entry.depth() as f32))
                            .rounded(cx.theme().radius)
                            .child(h_flex().gap_1()
                                .child(if entry.is_folder() {
                                    if entry.is_expanded() { IconName::ChevronDown } else { IconName::ChevronRight }
                                } else { IconName::File })
                                .child(div().min_w_0().overflow_hidden().child(entry.item().label.clone())))
                    }))))
                .child(div().flex_1().min_w_0().min_h_0().relative().overflow_hidden().child(div().absolute().inset_0().child(TextView::markdown(
                    ElementId::Name(format!("json-pointer-preview-{}-{}", cx.entity_id(), self.revision).into()),
                    self.preview.clone(),
                )
                .selectable(true)
                .scrollable(true)))),
            )
    }
}

impl RustmanAppView {
    pub(super) fn open_json_navigation(
        &mut self,
        target: response_inspection::ResponseTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let response = target.response(self);
        let captured = rustman_application::response_comparison::ResponseBaseline::capture(
            response.status_code,
            &response.headers,
            &response.raw_lines,
            target.complete_text(self),
        );
        let document = match captured.and_then(|captured| captured.json_document()) {
            Ok(document) => document,
            Err(error) => {
                self.set_local_error_message(error, cx);
                return;
            }
        };
        let pane = cx.new(|cx| {
            let mut view = JsonPane::new(document, window, cx);
            view.inspect(cx);
            view
        });
        let workspace = self.workspaces.identity();
        cx.subscribe_in(&pane, window, move |this, _, event: &CaptureVariable, window, cx| {
            if this.workspaces.identity() != workspace || this.workspaces.frozen {
                this.set_local_error_message("Workspace changed; reopen the response inspection", cx); return;
            }
            this.open_response_variable(event.0.clone(), window, cx);
        }).detach();
        self.open_deferred_dialog(cx, move |dialog, window, _| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(1000.));
            layout.frame(dialog).title(tr("Frozen JSON navigation"))
                .child("Frozen response: inspection never executes requests. Number spellings are preserved. Use as variable opens a separate explicit assignment review. Values may contain secrets.")
                .child(layout.pane(px(420.)).child(pane.clone()))
        });
    }
}
