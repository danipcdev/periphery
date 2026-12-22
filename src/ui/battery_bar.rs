use gpui::{AnyElement, FontWeight, IntoElement, ParentElement, Styled, div, px};

use crate::domain::{BatteryInfo, ChargingState};
use crate::theme::ThemePalette;

/// Render battery telemetry as either a color-coded progress bar, split earbud L/R/Case pills,
/// or a subtle status label when telemetry is unavailable.
pub fn render_battery(battery: &BatteryInfo, theme: &ThemePalette) -> AnyElement {
    match battery {
        BatteryInfo::Single {
            percentage,
            charging,
        } => render_single_battery(*percentage, *charging, theme),
        BatteryInfo::SplitEarbuds {
            left,
            right,
            case,
            charging,
        } => render_split_earbuds(*left, *right, *case, *charging, theme),
        BatteryInfo::Wired => div()
            .px_2()
            .py_0p5()
            .rounded_md()
            .bg(theme.bg)
            .border_1()
            .border_color(theme.border)
            .text_xs()
            .text_color(theme.text_muted)
            .child("Wired")
            .into_any_element(),
        BatteryInfo::Unavailable { reason } => div()
            .text_xs()
            .text_color(theme.text_muted)
            .child(reason.clone())
            .into_any_element(),
    }
}

fn render_single_battery(
    percentage: u8,
    charging: ChargingState,
    theme: &ThemePalette,
) -> AnyElement {
    let pct = percentage.min(100);
    let fill_color = theme.battery_color(Some(pct));
    let bar_width = 76.0_f32;
    let fill_width = (bar_width * f32::from(pct) / 100.0).max(if pct > 0 { 4.0 } else { 0.0 });
    let label = match charging {
        ChargingState::Charging => format!("⚡ {pct}%"),
        ChargingState::Full => format!("{pct}% · Full"),
        ChargingState::Discharging | ChargingState::Unknown => format!("{pct}%"),
    };

    div()
        .flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .w(px(bar_width))
                .h(px(7.0))
                .rounded_full()
                .bg(theme.border)
                .overflow_hidden()
                .child(
                    div()
                        .h_full()
                        .w(px(fill_width))
                        .rounded_full()
                        .bg(fill_color),
                ),
        )
        .child(
            div()
                .min_w(px(38.0))
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text)
                .child(label),
        )
        .into_any_element()
}

fn render_split_earbuds(
    left: Option<u8>,
    right: Option<u8>,
    case: Option<u8>,
    charging: ChargingState,
    theme: &ThemePalette,
) -> AnyElement {
    let mut row = div().flex().items_center().gap_1p5();

    if let Some(l) = left {
        row = row.child(render_cell_pill("L", l, theme));
    }
    if let Some(r) = right {
        row = row.child(render_cell_pill("R", r, theme));
    }
    if let Some(c) = case {
        row = row.child(render_cell_pill("Case", c, theme));
    }
    if charging.is_charging() {
        row = row.child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.accent)
                .child("⚡"),
        );
    }

    row.into_any_element()
}

fn render_cell_pill(prefix: &'static str, pct: u8, theme: &ThemePalette) -> AnyElement {
    let pct = pct.min(100);
    let dot_color = theme.battery_color(Some(pct));
    div()
        .flex()
        .items_center()
        .gap_1()
        .px_2()
        .py_0p5()
        .rounded_md()
        .bg(theme.bg)
        .border_1()
        .border_color(theme.border)
        .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(dot_color))
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text)
                .child(format!("{prefix} {pct}%")),
        )
        .into_any_element()
}
