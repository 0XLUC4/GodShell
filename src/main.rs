//! GodShell: desktop entry point.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ansi;
mod app;
mod assets;
mod bible;
mod settings;
mod shell;
mod terminal;
mod theme;

use gpui_kit::*;

use settings::{MIN_SIZE, Settings};

pub const APP_NAME: &str = "GodShell";

fn main() {
    let settings = Settings::load();
    gpui_kit::application()
        .with_assets(assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            // The window closed is the app closed.
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            let (width, height) = settings.size.unwrap_or((1040.0, 680.0));
            let bounds = Bounds::centered(None, size(px(width), px(height)), cx);
            let options = WindowOptions {
                window_bounds: Some(if settings.maximized {
                    WindowBounds::Maximized(bounds)
                } else {
                    WindowBounds::Windowed(bounds)
                }),
                titlebar: Some(TitlebarOptions {
                    title: Some(APP_NAME.into()),
                    appears_transparent: true,
                    traffic_light_position: Some(point(px(14.0), px(13.0))),
                }),
                window_min_size: Some(size(px(MIN_SIZE.0), px(MIN_SIZE.1))),
                app_id: Some("godshell".into()),
                // Opaque windows are cleared to white before each frame: a white flash
                // whenever a frame is late or the window grows. This clears to nothing.
                window_background: WindowBackgroundAppearance::Transparent,
                ..Default::default()
            };
            let opened = gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| app::GodShell::new(settings.clone(), window, cx))
            });
            if let Err(err) = opened {
                eprintln!("{APP_NAME}: cannot open the window: {err}");
                cx.quit();
            }
        });
}
