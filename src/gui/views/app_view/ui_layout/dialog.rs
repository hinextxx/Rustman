use crate::gui::actions::{NextDialogControl, PreviousDialogControl, DIALOG_KEY_CONTEXT};
use gpui_kit::component::{
    dialog::{AlertDialog, Dialog},
    scroll::{Scrollable, ScrollableElement},
    v_flex,
};
use gpui_kit::{px, Div, InteractiveElement, Pixels, Size, Styled};

const PADDING: Pixels = px(24.);
const VIEWPORT_MARGIN: Pixels = px(48.);
const BORDER_WIDTH: Pixels = px(2.);

pub(in crate::gui::views::app_view) trait DialogFrame:
    Styled
{
    fn dialog_width(self, width: Pixels) -> Self;
}

impl DialogFrame for Dialog {
    fn dialog_width(self, width: Pixels) -> Self {
        self.width(width)
    }
}

impl DialogFrame for AlertDialog {
    fn dialog_width(self, width: Pixels) -> Self {
        self.width(width)
    }
}

/// Definite content dimensions for the native Dialog's intrinsic scroll layout.
#[derive(Clone, Copy)]
pub(in crate::gui::views::app_view) struct DialogLayout {
    width: Pixels,
    max_height: Pixels,
    content_width: Pixels,
    content_height: Pixels,
}

impl DialogLayout {
    pub(in crate::gui::views::app_view) fn new(
        viewport: Size<Pixels>,
        preferred_width: Pixels,
    ) -> Self {
        let width = preferred_width
            .max(px(0.))
            .min((viewport.width - VIEWPORT_MARGIN).max(px(0.)));
        Self {
            width,
            // The upstream surface starts one tenth down the viewport. Leave
            // bottom clearance and let its own body scroll above the footer.
            max_height: (viewport.height * 0.9 - px(16.)).max(px(0.)),
            content_width: (width - PADDING * 2. - BORDER_WIDTH).max(px(0.)),
            content_height: super::dialog_body_height(viewport.height),
        }
    }

    pub(in crate::gui::views::app_view) fn frame<D: DialogFrame>(self, dialog: D) -> D {
        // Dialog positions its surface using a native width property, which
        // overrides Styled::w during rendering for both dialog variants.
        dialog
            .dialog_width(self.width)
            .max_h(self.max_height)
            .p(PADDING)
    }

    pub(in crate::gui::views::app_view) fn content(self) -> Div {
        v_flex()
            .w(self.content_width)
            .min_w_0()
            .min_h_0()
            .key_context(DIALOG_KEY_CONTEXT)
            // Multiline Input consumes Tab for indentation. Keep focus ordering
            // in GPUI's native tab group, not a Rustman-maintained control list.
            .on_action(|_: &NextDialogControl, window, cx| window.focus_next(cx))
            .on_action(|_: &PreviousDialogControl, window, cx| window.focus_prev(cx))
    }

    /// Native Scrollable uses percentage-sized descendants, including for text-only
    /// bodies. An explicit bounded viewport prevents intrinsic dialog collapse.
    #[track_caller]
    pub(in crate::gui::views::app_view) fn scrolling_form(
        self,
        preferred_height: Pixels,
    ) -> Scrollable<Div> {
        self.content()
            .h(preferred_height.max(px(0.)).min(self.content_height))
            .overflow_y_scrollbar()
    }

    /// The editor/table owns its scrolling; the parent only bounds its viewport.
    pub(in crate::gui::views::app_view) fn pane(self, preferred_height: Pixels) -> Div {
        self.content()
            .h(preferred_height.max(px(0.)).min(self.content_height))
            .overflow_hidden()
    }
}
