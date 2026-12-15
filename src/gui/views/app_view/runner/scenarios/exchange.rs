use super::*;

impl RustmanAppView {
    pub(super) fn prompt_scenario_bundle(&mut self, export: Option<RunProfileId>, cx: &mut Context<Self>) {
        if let Some(id) = export {
            let picker = cx.prompt_for_new_path(&crate::gui::views::app_view::common::default_dialog_directory(), Some("rustman-scenario.json"));
            cx.spawn(async move |this,cx| {
                let result=picker.await;
                let _=this.update(cx,|this,cx| {
                    this.restore_workspace_focus(cx);
                    match result {
                        Ok(Ok(Some(path)))=>{this.queue_gui_intent(GuiIntent::ExportScenarioBundle{id,path},cx);},
                        Ok(Ok(None))=>this.set_local_toast_message("Scenario export canceled",cx),
                        _=>this.set_local_error_message("Could not select scenario destination",cx),
                    }
                });
            }).detach();
        } else {
            let picker=cx.prompt_for_paths(gpui_kit::PathPromptOptions {files:true,directories:false,multiple:false,prompt:Some("Preview scenario".into())});
            cx.spawn(async move |this,cx| {
                let result=picker.await;
                let _=this.update(cx,|this,cx| {
                    this.restore_workspace_focus(cx);
                    match result {
                        Ok(Ok(Some(paths)))=>{if let Some(path)=paths.into_iter().next(){this.queue_gui_intent(GuiIntent::PreviewScenarioImport{path},cx);}},
                        Ok(Ok(None))=>this.set_local_toast_message("Scenario import canceled",cx),
                        _=>this.set_local_error_message("Could not select scenario file",cx),
                    }
                });
            }).detach();
        }
    }
}
