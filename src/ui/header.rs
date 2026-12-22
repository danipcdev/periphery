use gpui::{
    AnyElement, ClickEvent, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::theme::ThemePalette;

/// Top header bar with title, connected device summary badge, and Refresh button.
pub fn render_header(
    connected_count: usize,
    total_count: usize,
    loading: bool,
    refreshing: bool,
    theme: &ThemePalette,
    on_refresh: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let subtitle = if loading {
        "Scanning wireless peripherals...".to_string()
    } else if total_count == 0 {
        "No wireless peripherals found".to_string()
    } else {
        format!("{connected_count} active · {total_count} total")
    };

    let refresh_label = if refreshing || loading {
        "Refreshing..."
    } else {
        "Refresh"
    };

    let border = theme.border;
    let surface = theme.surface;
    let surface_hover = theme.surface_hover;
    let text = theme.text;
    let text_muted = theme.text_muted;
    let accent = theme.accent;

    div()
        .w_full()
        .px_5()
        .py_4()
        .border_b_1()
        .border_color(border)
        .flex()
        .items_center()
        .justify_between()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().w(px(8.0)).h(px(8.0)).rounded_full().bg(accent))
                        .child(
                            div()
                                .text_lg()
                                .font_weight(FontWeight::BOLD)
                                .text_color(text)
                                .child("Periphery"),
                        ),
                )
                .child(div().text_xs().text_color(text_muted).child(subtitle)),
        )
        .child(
            div()
                .id("refresh-btn")
                .px_3()
                .py_1p5()
                .rounded_md()
                .bg(surface)
                .border_1()
                .border_color(border)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(text)
                .cursor_pointer()
                .hover(move |style| style.bg(surface_hover))
                .on_click(on_refresh)
                .child(refresh_label),
        )
        .into_any_element()
}
