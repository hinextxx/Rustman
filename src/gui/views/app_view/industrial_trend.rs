use super::*;
use gpui_kit::component::chart::LineChart;
use rustman_iot_api::DataValue;
use rustman_iot_application::trend::TrendHistory;

/// Up to four explicitly selected series per scope; no timers, reads or saved state.
#[derive(Default)]
pub(super) struct IndustrialTrend {
    key: Option<String>,
    label: String,
    history: TrendHistory,
    additional: Vec<TrendSeries>,
}

struct TrendSeries { key: String, label: String, history: TrendHistory }

impl IndustrialTrend {
    pub fn visible(&self) -> bool { self.key.is_some() }
    pub fn clear(&mut self) { *self = Self::default(); }
    pub fn follow(&mut self, key: String, label: String) {
        self.clear(); self.key = Some(key); self.label = label;
    }
    pub fn toggle(&mut self, key: String, label: String) -> Result<bool, &'static str> {
        if self.key.as_ref() == Some(&key) {
            if self.additional.is_empty() { self.clear(); }
            else {
                let next = self.additional.remove(0);
                self.key = Some(next.key); self.label = next.label; self.history = next.history;
            }
            return Ok(false);
        }
        if let Some(index) = self.additional.iter().position(|series| series.key == key) {
            self.additional.remove(index); return Ok(false);
        }
        if self.key.is_none() { self.follow(key,label); return Ok(true); }
        if self.additional.len() == 3 { return Err("Four trends are already selected; click a selected point's Trend action to remove it"); }
        self.additional.push(TrendSeries {key,label,history:TrendHistory::default()});
        Ok(true)
    }
    pub fn break_segment(&mut self, reason: &str) {
        self.history.break_segment(reason);
        for series in &mut self.additional { series.history.break_segment(reason); }
    }
    pub fn observe(&mut self, key: &str, received: u128, value: Option<&DataValue>) {
        if self.key.as_deref() == Some(key) { self.history.record(received, value); }
        for series in &mut self.additional {
            if series.key == key { series.history.record(received,value); }
        }
    }
    pub fn observe_monitored(&mut self, group: &str, node: &str, row: &std::collections::BTreeMap<String, DataValue>, enabled: bool) {
        let received = match row.get("received_unix_ms") {
            Some(DataValue::Unsigned(ms)) => u128::from(*ms),
            _ => 0,
        };
        let value = if enabled && received > 0 && row.get("good") == Some(&DataValue::Boolean(true)) {
            row.get("value")
        } else { None };
        self.observe(&monitor_trend_key(group, node), received, value);
    }

    pub fn render(&self, window: &Window, cx: &App, close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> AnyElement {
        let multiple = !self.additional.is_empty();
        let title = if multiple {
            format!("Trends: {}/4 | separate scales | sample order", 1 + self.additional.len())
        } else {
            format!("{} | {}/128 samples | sample order", self.label, self.history.samples().len())
        };
        v_flex().h(trend_height(window.viewport_size().height)).w_full().min_w_0().flex_shrink_0().p_2().gap_1()
            .border_1().border_color(cx.theme().border).rounded(cx.theme().radius)
            .child(h_flex().flex_shrink_0().gap_2().items_center()
                .child(div().flex_1().min_w_0().truncate().child(title))
                .when(!multiple, |row| row.child(retention_button(0, &self.history)))
                .child(Button::new("industrial-trend-close").xsmall().ghost().icon(IconName::Close)
                    .tooltip(tr("Close and discard all in-memory trends")).on_click(close)))
            .child(h_flex().flex_1().min_h_0().w_full().gap_2().overflow_x_scrollbar()
                .child(render_series(0, &self.label, &self.history, multiple, cx))
                .children(self.additional.iter().enumerate().map(|(index,series)| render_series(index+1,&series.label,&series.history,true,cx))))
            .into_any_element()
    }
}

fn retention_button(index: usize, history: &TrendHistory) -> Button {
    Button::new(("industrial-trend-retention", index)).xsmall().ghost().icon(IconName::Info)
        .tooltip(format!("{} retained samples (128 maximum); {} older samples evicted; {} interrupted segments. Sample order, not proportional time or synchronized sampling. Latest segment only, not lossless history. Last interruption: {}. Click Trend again to remove.",
            history.samples().len(), history.evicted_samples(), history.interruptions(), history.last_interruption().unwrap_or("none")))
}

fn render_series(index:usize,label:&str,history:&TrendHistory,show_label:bool,cx:&App) -> impl IntoElement {
    let samples = history.samples();
    let body = if samples.len() < 2 {
        div().flex_1().flex().items_center().justify_center().text_xs()
            .child(tr("Waiting for fresh numeric samples")).into_any_element()
    } else if samples.iter().all(|sample| sample.value == samples[0].value) {
        div().flex_1().flex().items_center().justify_center().text_xs()
            .child(format!("Constant {} across {} samples",samples[0].value,samples.len())).into_any_element()
    } else {
        // The Kit point scale is ordinal; keep its ticks short and bounded in narrow series.
        div().flex_1().min_h_0().child(LineChart::new(samples.iter().cloned().enumerate())
            .id(("industrial-trend-plot",index)).name(label.to_owned())
            .appear(false)
            .x(|(index,_)|format!("#{}",index+1)).y(|(_,sample)|sample.value)
            .linear().tick_margin(samples.len().div_ceil(3)).stroke(cx.theme().primary)).into_any_element()
    };
    v_flex().flex_1().min_w(px(200.)).h_full().min_h_0()
        .when(show_label, |panel| panel.child(h_flex().flex_shrink_0().gap_1().items_center()
            .child(div().flex_1().min_w_0().text_xs().truncate().child(format!("{label} | {} samples",samples.len())))
            .child(retention_button(index, history))))
        .child(body)
        .when_some(history.gap_reason().or(history.last_interruption()),|panel,reason|panel.child(div().text_xs().truncate().text_color(cx.theme().warning)
            .child(format!("{}: {reason}", if history.gap_reason().is_some() { "Gap" } else { "Previous gap" }))))
}

fn trend_height(viewport: Pixels) -> Pixels {
    px((f32::from(viewport) - 620.).clamp(96., 180.))
}

pub(super) fn monitor_trend_key(group: &str, node: &str) -> String {
    // Length-prefixing avoids aliasing node IDs containing delimiters.
    format!("{}:{group}{node}", group.len())
}
