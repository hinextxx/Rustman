use gpui_kit::actions;

actions!(
    rustman_gui,
    [
        Quit,
        Reload,
        Save,
        Send,
        NewTab,
        CloseTab,
        NextTab,
        PreviousTab,
        FocusEndpoint,
        OpenRest,
        OpenGraphql,
        OpenRealtime,
        OpenIndustrial,
        OpenNetworkServices,
        OpenIndustrialServices,
        OpenSettings,
        ShowShortcuts,
        QuickOpen,
        NextDialogControl,
        PreviousDialogControl,
        NextCellControl,
        PreviousCellControl
    ]
);

pub(super) const DIALOG_KEY_CONTEXT: &str = "RustmanDialog";

pub(super) fn shortcut_help_actions() -> Vec<(&'static str, Box<dyn gpui_kit::Action>)> {
    vec![
        ("Save active request or configuration", Box::new(Save)),
        ("Send / run / cancel active operation", Box::new(Send)),
        ("Focus endpoint", Box::new(FocusEndpoint)),
        ("New request tab", Box::new(NewTab)),
        ("Close request tab", Box::new(CloseTab)),
        ("Next request tab", Box::new(NextTab)),
        ("Previous request tab", Box::new(PreviousTab)),
        ("Reload saved workspace", Box::new(Reload)),
        ("REST", Box::new(OpenRest)),
        ("GraphQL", Box::new(OpenGraphql)),
        ("Realtime", Box::new(OpenRealtime)),
        ("Network Services", Box::new(OpenNetworkServices)),
        ("Industrial", Box::new(OpenIndustrial)),
        ("Industrial Services", Box::new(OpenIndustrialServices)),
        ("Settings", Box::new(OpenSettings)),
        ("Keyboard shortcuts", Box::new(ShowShortcuts)),
        ("Quit Rustman", Box::new(Quit)),
    ]
}
