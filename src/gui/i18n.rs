//! Display text for the native desktop. Persist stable values, never translated titles.

use super::session::Language;
use gpui_kit::component::input::{EditorState, InputState, TextareaState};
use gpui_kit::component::select::SelectItem;
use gpui_kit::{App, Context, Global, SharedString, Window};

mod catalog;

fn system_language() -> &'static str {
    for locale in sys_locale::get_locales() {
        let normalized = locale.to_ascii_lowercase().replace('_', "-");
        let mut parts = normalized.split(['-', '.', '@']);
        match parts.next() {
            Some("de") => return "de",
            Some("en") => return "en",
            Some("zh") if !parts.any(|p| matches!(p, "hant" | "hk" | "mo" | "tw")) => {
                return "zh-CN";
            }
            _ => {}
        }
    }
    "en"
}

struct LocaleChanged;
impl Global for LocaleChanged {}

pub(super) fn apply(language: Language, cx: &mut App) {
    let locale = match language {
        Language::System => system_language(),
        Language::English => "en",
        Language::SimplifiedChinese => "zh-CN",
        Language::German => "de",
    };
    gpui_kit::component::set_locale(locale);
    cx.set_global(LocaleChanged);
}

/// Look up interface copy only. User input, protocol values and IDs bypass the catalog.
pub(super) fn tr(source: &str) -> &str {
    match &*gpui_kit::component::locale() {
        "zh-CN" => catalog::translations(source).map_or(source, |pair| pair.0),
        "de" => catalog::translations(source).map_or(source, |pair| pair.1),
        _ => source,
    }
}

/// Render the title in the active locale while selection and persistence use the original key.
#[derive(Clone)]
pub(super) struct LocalizedOption(pub(super) &'static str);

impl SelectItem for LocalizedOption {
    type Value = &'static str;

    fn title(&self) -> SharedString {
        tr(self.0).into()
    }

    fn value(&self) -> &Self::Value {
        &self.0
    }
}

/// A placeholder lives on the input entity, which can outlive the current language.
/// Update it in place so switching languages preserves text, selection and undo history.
pub(super) trait LocalizedPlaceholder: Sized + 'static {
    fn localized_placeholder(
        self,
        key: &'static str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Self;
}

macro_rules! localized_input {
    ($state:ty) => {
        impl LocalizedPlaceholder for $state {
            fn localized_placeholder(
                self,
                key: &'static str,
                window: &Window,
                cx: &mut Context<Self>,
            ) -> Self {
                let subscription =
                    cx.observe_global_in::<LocaleChanged>(window, move |state, window, cx| {
                        state.set_placeholder(tr(key), window, cx);
                    });
                cx.on_release(move |_, _| drop(subscription)).detach();
                self.placeholder(tr(key))
            }
        }
    };
}

localized_input!(InputState);
localized_input!(TextareaState);
localized_input!(EditorState);
