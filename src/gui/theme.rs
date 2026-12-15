use std::{collections::HashMap, rc::Rc, sync::LazyLock};

use gpui_kit::component::{Theme, ThemeConfig, ThemeMode, ThemeSet};
use gpui_kit::{px, App, Hsla, Pixels, SharedString, Window};

pub(crate) const CONTROL_RADIUS: Pixels = px(8.);
pub(crate) const SURFACE_RADIUS: Pixels = px(12.);

fn apply_shape_tokens(theme: &mut Theme) {
    theme.radius = CONTROL_RADIUS;
    theme.radius_lg = SURFACE_RADIUS;
}

pub static THEMES: LazyLock<HashMap<SharedString, ThemeConfig>> = LazyLock::new(|| {
    fn parse_themes(source: &str) -> ThemeSet {
        serde_json::from_str(source).unwrap()
    }

    let mut themes = HashMap::new();
    for source in [
        include_str!("themes/ayu.json"),
        include_str!("themes/catppuccin.json"),
    ] {
        let theme_set = parse_themes(source);
        for theme in theme_set.themes {
            themes.insert(theme.name.clone(), theme);
        }
    }

    themes
});

pub fn change_color_mode(mode: ThemeMode, _win: &mut Window, cx: &mut App) {
    let theme_name = match mode {
        ThemeMode::Light => "Catppuccin Latte",
        ThemeMode::Dark => "Catppuccin Macchiato",
    };

    if let Some(theme_config) = THEMES.get(theme_name) {
        let theme_config = Rc::new(theme_config.clone());
        let theme = Theme::global_mut(cx);

        theme.apply_config(&theme_config);
    }
    // Color presets reset geometry; keep Rustman's shape language across modes.
    apply_shape_tokens(Theme::global_mut(cx));
    Theme::sync_base(cx);
}

fn accent_color(theme: &Theme, name: &str) -> Hsla {
    match name {
        "Blue" => theme.blue,
        "Green" => theme.green,
        "Purple" => theme.magenta,
        _ => theme.cyan,
    }
}

pub fn apply_accent_color(name: &str, window: &mut Window, cx: &mut App) {
    apply_accent_tokens(Theme::global_mut(cx), name);
    Theme::sync_base(cx);
    window.refresh();
}

fn apply_accent_tokens(theme: &mut Theme, name: &str) {
    let primary = accent_color(theme, name);
    let foreground = theme.foreground;
    // Kit controls read resolved tokens; direct legacy color writes no longer
    // update buttons, switches, scrollbars or the Base theme automatically.
    macro_rules! color {
        ($field:ident, $value:expr) => {{
            let value = $value;
            theme.colors.$field = value;
            theme.tokens.$field = value.into();
        }};
    }
    color!(primary, primary);
    color!(primary_hover, primary.blend(foreground.opacity(0.08)));
    color!(primary_active, primary.blend(foreground.opacity(0.16)));
    color!(button_primary, primary);
    color!(button_primary_hover, theme.primary_hover);
    color!(button_primary_active, theme.primary_active);
    color!(ring, primary);
    color!(caret, primary);
    color!(link, primary);
    color!(link_hover, theme.primary_hover);
    color!(link_active, theme.primary_active);
    color!(list_active_border, primary);
    color!(progress_bar, primary);
    color!(selection, primary);
    color!(sidebar_primary, primary);
    color!(slider_bar, primary);
    color!(switch, theme.border);
    color!(switch_thumb, foreground);
}
