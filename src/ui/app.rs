use gpui::{
    AnyElement, Context, FocusHandle, Focusable, FontWeight, InteractiveElement, IntoElement,
    KeyDownEvent, ParentElement, Render, StatefulInteractiveElement, Styled, Window, div,
};

use crate::backend::service::{ServiceEvent, spawn_background_service};
use crate::domain::{Device, DeviceCommand, DeviceSnapshot};
use crate::theme::{ThemePalette, load_omarchy_theme, spawn_theme_watcher};
use crate::ui::device_card::{ClickHandler, render_device_card};
use crate::ui::header::render_header;

pub struct PeripheryApp {
    focus_handle: FocusHandle,
    snapshot: DeviceSnapshot,
    loading: bool,
    refreshing: bool,
    theme: ThemePalette,
    error_banner: Option<String>,
    cmd_tx: async_channel::Sender<DeviceCommand>,
}

impl PeripheryApp {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        let (cmd_tx, evt_rx) = spawn_background_service();
        let theme = load_omarchy_theme();
        let theme_rx = spawn_theme_watcher();

        cx.spawn(async move |this, cx| {
            while let Ok(event) = evt_rx.recv().await {
                let updated = this.update(cx, |app, cx| {
                    match event {
                        ServiceEvent::Snapshot(snapshot) => {
                            app.snapshot = snapshot;
                            app.loading = false;
                            app.refreshing = false;
                        }
                        ServiceEvent::ActionError { message, .. } => {
                            app.error_banner = Some(message);
                        }
                    }
                    cx.notify();
                });
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();

        cx.spawn(async move |this, cx| {
            while let Ok(new_theme) = theme_rx.recv().await {
                let updated = this.update(cx, |app, cx| {
                    app.theme = new_theme;
                    cx.notify();
                });
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();

        Self {
            focus_handle,
            snapshot: DeviceSnapshot::default(),
            loading: true,
            refreshing: false,
            theme,
            error_banner: None,
            cmd_tx,
        }
    }

    fn trigger_refresh(&mut self, cx: &mut Context<Self>) {
        self.refreshing = true;
        self.error_banner = None;
        let _ = self.cmd_tx.try_send(DeviceCommand::RefreshAll);
        cx.notify();
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event.keystroke.key.as_str() {
            "r" => self.trigger_refresh(cx),
            "escape" | "q" => cx.quit(),
            _ => {}
        }
    }

    fn render_section(
        &self,
        title: &'static str,
        devices: &[&Device],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut container = div().flex().flex_col().gap_2().child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(self.theme.text_muted)
                .child(title),
        );

        for device in devices {
            let toggle_cb: Option<ClickHandler> =
                device.connection.bluetooth_object_path().map(|obj_path| {
                    let id = device.id.clone();
                    let object_path = obj_path.to_string();
                    let is_connected = device.connected;
                    let cmd_tx = self.cmd_tx.clone();
                    let entity = cx.entity().downgrade();
                    let handler: ClickHandler = Box::new(move |_ev, _w, cx| {
                        let cmd = if is_connected {
                            DeviceCommand::DisconnectBluetooth {
                                id: id.clone(),
                                object_path: object_path.clone(),
                            }
                        } else {
                            DeviceCommand::ConnectBluetooth {
                                id: id.clone(),
                                object_path: object_path.clone(),
                            }
                        };
                        let _ = cmd_tx.try_send(cmd);
                        let _ = entity.update(cx, |app, cx| {
                            app.error_banner = None;
                            cx.notify();
                        });
                    });
                    handler
                });

            let forget_cb: Option<ClickHandler> = if device.is_wired() && !device.connected {
                let id = device.id.clone();
                let cmd_tx = self.cmd_tx.clone();
                let handler: ClickHandler = Box::new(move |_ev, _w, _cx| {
                    let _ = cmd_tx.try_send(DeviceCommand::ForgetWired { id: id.clone() });
                });
                Some(handler)
            } else {
                None
            };

            container = container.child(render_device_card(
                device,
                &self.theme,
                toggle_cb,
                forget_cb,
            ));
        }

        container.into_any_element()
    }
}

impl Focusable for PeripheryApp {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for PeripheryApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let active: Vec<&Device> = self
            .snapshot
            .devices
            .iter()
            .filter(|d| d.connected)
            .collect();
        let standby: Vec<&Device> = self
            .snapshot
            .devices
            .iter()
            .filter(|d| !d.connected && !d.is_wired())
            .collect();
        let disconnected_wired: Vec<&Device> = self
            .snapshot
            .devices
            .iter()
            .filter(|d| !d.connected && d.is_wired())
            .collect();

        let refresh_entity = cx.entity().downgrade();
        let header = render_header(
            active.len(),
            self.snapshot.devices.len(),
            self.loading,
            self.refreshing,
            &self.theme,
            move |_ev, _w, cx| {
                let _ = refresh_entity.update(cx, |app, cx| app.trigger_refresh(cx));
            },
        );

        let mut body = div()
            .id("device-scroll-area")
            .flex_1()
            .overflow_y_scroll()
            .px_5()
            .py_4()
            .flex()
            .flex_col()
            .gap_4();

        if let Some(err_msg) = &self.error_banner {
            let dismiss_entity = cx.entity().downgrade();
            body = body.child(
                div()
                    .w_full()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(self.theme.battery_low.opacity(0.15))
                    .border_1()
                    .border_color(self.theme.battery_low)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(self.theme.text)
                            .child(err_msg.clone()),
                    )
                    .child(
                        div()
                            .id("dismiss-error-btn")
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(self.theme.text_muted)
                            .cursor_pointer()
                            .on_click(move |_ev, _w, cx| {
                                let _ = dismiss_entity.update(cx, |app, cx| {
                                    app.error_banner = None;
                                    cx.notify();
                                });
                            })
                            .child("Dismiss"),
                    ),
            );
        }

        if !self.snapshot.warnings.is_empty() {
            for warning in &self.snapshot.warnings {
                body = body.child(
                    div()
                        .w_full()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .bg(self.theme.battery_mid.opacity(0.12))
                        .border_1()
                        .border_color(self.theme.battery_mid.opacity(0.6))
                        .text_xs()
                        .text_color(self.theme.text)
                        .child(warning.clone()),
                );
            }
        }

        if self.loading {
            body = body.child(
                div()
                    .py_8()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .text_color(self.theme.text_muted)
                    .child("Discovering Bluetooth and 2.4 GHz peripherals..."),
            );
        } else if self.snapshot.devices.is_empty() {
            body = body.child(
                div()
                    .py_8()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(self.theme.text)
                            .child("No wireless peripherals detected"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(self.theme.text_muted)
                            .child("Pair a Bluetooth device or plug in a 2.4 GHz receiver."),
                    ),
            );
        } else {
            if !active.is_empty() {
                body = body.child(self.render_section("ACTIVE", &active, cx));
            }
            if !standby.is_empty() {
                body = body.child(self.render_section("STANDBY & PAIRED", &standby, cx));
            }
            if !disconnected_wired.is_empty() {
                body = body.child(self.render_section(
                    "RECENTLY CONNECTED (WIRED)",
                    &disconnected_wired,
                    cx,
                ));
            }
        }

        let footer = div()
            .w_full()
            .px_5()
            .py_2p5()
            .border_t_1()
            .border_color(self.theme.border)
            .flex()
            .items_center()
            .justify_between()
            .text_xs()
            .text_color(self.theme.text_muted)
            .child("R Refresh · Esc Close")
            .child(format!("Theme: {}", self.theme.source_name));

        div()
            .id("periphery-root")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .size_full()
            .bg(self.theme.bg)
            .text_color(self.theme.text)
            .flex()
            .flex_col()
            .child(header)
            .child(body)
            .child(footer)
    }
}
