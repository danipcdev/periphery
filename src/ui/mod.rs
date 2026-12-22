pub mod app;
pub mod battery_bar;
pub mod device_card;
pub mod header;

use anyhow::Result;
use gpui::{
    App, AppContext, Bounds, QuitMode, TitlebarOptions, WindowBounds, WindowOptions, px, size,
};

use app::PeripheryApp;

/// Launch the native Wayland/X11 GPUI window.
pub fn run_gui() -> Result<()> {
    gpui_platform::application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(|cx: &mut App| {
            let bounds = Bounds::centered(None, size(px(500.0), px(640.0)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(400.0), px(420.0))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Periphery".into()),
                    ..Default::default()
                }),
                app_id: Some("periphery".to_string()),
                ..Default::default()
            };

            let open_task = cx.open_window(options, |window, cx| {
                cx.new(|cx| PeripheryApp::new(window, cx))
            });
            cx.spawn(async move |cx| {
                if let Err(err) = open_task.await {
                    tracing::error!("Failed to open Periphery GPUI window: {err:#}");
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
            cx.activate(true);
        });

    Ok(())
}
