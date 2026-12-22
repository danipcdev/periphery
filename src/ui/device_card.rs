use gpui::{
    AnyElement, ClickEvent, FontWeight, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::domain::{Device, DeviceActionState};
use crate::theme::ThemePalette;
use crate::ui::battery_bar::render_battery;

pub type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static>;

/// Render a single peripheral card with transport badge, battery/wired telemetry,
/// and optional Bluetooth Connect/Disconnect or Wired Forget button.
pub fn render_device_card(
    device: &Device,
    theme: &ThemePalette,
    on_toggle_bt: Option<ClickHandler>,
    on_forget_wired: Option<ClickHandler>,
) -> AnyElement {
    let status_dot = if device.connected {
        theme.battery_high
    } else {
        theme.text_muted
    };
    let status_text = if device.connected {
        "Connected"
    } else if device.is_wired() {
        "Disconnected"
    } else {
        "Standby"
    };

    let mut subtitle_row = div()
        .flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .px_1p5()
                .py_0p5()
                .rounded_sm()
                .bg(theme.bg)
                .border_1()
                .border_color(theme.border)
                .text_xs()
                .text_color(theme.text_muted)
                .child(device.connection.short_label()),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(status_dot))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.text_muted)
                        .child(status_text),
                ),
        );

    if let Some(note) = &device.note {
        subtitle_row = subtitle_row.child(
            div()
                .text_xs()
                .text_color(theme.text_muted)
                .child(format!("· {note}")),
        );
    }

    let mut right_col = div()
        .flex()
        .flex_col()
        .items_end()
        .gap_2()
        .child(render_battery(&device.battery, theme));

    if device.supports_bluetooth_toggle {
        right_col = right_col.child(render_bt_action_button(device, theme, on_toggle_bt));
    } else if let Some(forget_handler) = on_forget_wired {
        let elem_id = SharedString::from(format!("forget-btn-{}", device.id));
        let hover_bg = theme.surface_hover;
        right_col = right_col.child(
            div()
                .id(elem_id)
                .px_2()
                .py_0p5()
                .rounded_md()
                .bg(theme.bg)
                .border_1()
                .border_color(theme.border)
                .text_xs()
                .text_color(theme.text_muted)
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .on_click(move |ev, window, cx| forget_handler(ev, window, cx))
                .child("Forget"),
        );
    }

    div()
        .w_full()
        .px_4()
        .py_3()
        .rounded_lg()
        .bg(theme.surface)
        .border_1()
        .border_color(theme.border)
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .w(px(36.0))
                        .h(px(36.0))
                        .rounded_md()
                        .bg(theme.bg)
                        .border_1()
                        .border_color(theme.border)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_base()
                        .child(device.category.glyph()),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text)
                                .child(device.name.clone()),
                        )
                        .child(subtitle_row),
                ),
        )
        .child(right_col)
        .into_any_element()
}

fn render_bt_action_button(
    device: &Device,
    theme: &ThemePalette,
    on_toggle_bt: Option<ClickHandler>,
) -> AnyElement {
    let elem_id = SharedString::from(format!("bt-btn-{}", device.id));

    match device.action_state {
        DeviceActionState::Connecting => div()
            .id(elem_id)
            .px_2p5()
            .py_1()
            .rounded_md()
            .bg(theme.bg)
            .border_1()
            .border_color(theme.border)
            .text_xs()
            .text_color(theme.text_muted)
            .child("Connecting...")
            .into_any_element(),
        DeviceActionState::Disconnecting => div()
            .id(elem_id)
            .px_2p5()
            .py_1()
            .rounded_md()
            .bg(theme.bg)
            .border_1()
            .border_color(theme.border)
            .text_xs()
            .text_color(theme.text_muted)
            .child("Disconnecting...")
            .into_any_element(),
        DeviceActionState::Idle => {
            let (label, bg, fg, hover_bg, border_color) = if device.connected {
                (
                    "Disconnect",
                    theme.bg,
                    theme.text,
                    theme.surface_hover,
                    theme.border,
                )
            } else {
                (
                    "Connect",
                    theme.accent,
                    theme.accent_fg,
                    theme.accent.opacity(0.85),
                    theme.accent,
                )
            };

            let mut btn = div()
                .id(elem_id)
                .px_2p5()
                .py_1()
                .rounded_md()
                .bg(bg)
                .border_1()
                .border_color(border_color)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(fg)
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg));

            if let Some(handler) = on_toggle_bt {
                btn = btn.on_click(move |ev, window, cx| handler(ev, window, cx));
            }

            btn.child(label).into_any_element()
        }
    }
}
