mod alerts;
mod app;
mod assets;
mod instance;
mod storage;
mod theme;
mod timer;

use std::time::Duration;

use gpui::{
    App, AppContext, Bounds, Corners, QuitMode, TitlebarOptions, WindowBackgroundAppearance,
    WindowBounds, WindowDecorations, WindowOptions, px, size,
};

use app::PondFocus;
use instance::InstanceListener;

fn main() {
    if let Err(error) = run() {
        eprintln!("pond-focus: {error:#}");
        std::process::exit(1);
    }
}

fn run() -> anyhow::Result<()> {
    let listener = match instance::acquire()? {
        instance::Instance::Primary(listener) => listener,
        instance::Instance::Secondary => return Ok(()),
    };

    let storage = storage::Storage::new();
    let settings = storage.load_settings();
    let state = storage.load_state();
    let stats = storage.load_stats();
    let theme = theme::ThemeWatcher::load();

    gpui_platform::application()
        .with_assets(assets::Assets)
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx: &mut App| {
            let fonts = assets::FONTS
                .iter()
                .map(|bytes| std::borrow::Cow::Borrowed(*bytes))
                .collect();
            if let Err(error) = cx.text_system().add_fonts(fonts) {
                eprintln!("pond-focus: failed to register fonts: {error}");
            }

            let bounds = Bounds::centered(None, size(px(360.), px(520.)), cx);
            let opening = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Pond Focus".into()),
                        appears_transparent: true,
                        traffic_light_position: None,
                    }),
                    window_background: WindowBackgroundAppearance::Blurred,
                    window_decorations: Some(WindowDecorations::Client),
                    app_id: Some("pond-focus".to_string()),
                    window_min_size: Some(size(px(320.), px(480.))),
                    is_resizable: true,
                    is_movable: true,
                    focus: true,
                    show: true,
                    ..Default::default()
                },
                move |window, cx| {
                    window.set_client_corner_radii(Corners::all(px(12.)));
                    let root = cx.new(|cx| {
                        PondFocus::new(storage, settings, state, stats, theme, window, cx)
                    });
                    let focus_handle = root.read(cx).focus_handle().clone();
                    window.focus(&focus_handle, cx);
                    root
                },
            );

            cx.spawn(async move |cx| {
                if let Err(error) = opening.await {
                    eprintln!("pond-focus: failed to open window: {error:#}");
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();

            spawn_instance_requests(cx, listener);
        });

    // The listener lives in a detached task that isn't dropped on shutdown,
    // so unlink the socket here, like QLocalServer does on a clean exit.
    let _ = std::fs::remove_file(instance::socket_path());

    Ok(())
}

fn spawn_instance_requests(cx: &mut App, listener: InstanceListener) {
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            if listener.take_requests() {
                cx.update(|cx| {
                    if let Some(handle) = cx.active_window() {
                        let _ = handle.update(cx, |_, window, _| {
                            window.activate_window();
                            window.request_attention();
                        });
                    }
                });
            }
        }
    })
    .detach();
}
