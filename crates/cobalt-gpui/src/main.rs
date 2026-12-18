//! Cobalt SQL Works on GPUI (Slate 6, docs/design/gpui_port.md): the GPUI front end over
//! `cobalt-workbench`, the same core the egui app runs on.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

extern crate gpui_kit as gpui;

#[cfg(feature = "agent")]
mod agent;
mod app;
mod completion;
mod dialogs;
mod editkeys;
mod floats;
mod fonts;
mod grid;
mod host;
mod keymap;
mod kit;
mod menubar;
mod overlays;
mod pages;
mod panes;
mod plan;
mod servers;
mod setviews;
mod tabbody;

use gpui_kit::*;

/// One Cobalt per user (a second launch hands its files to the running one). Off while this app
/// ships beside the egui Cobalt as a preview, so its launches never land in the other app; the
/// switch-over (step H) turns it on.
const SINGLE_INSTANCE: bool = false;

fn main() {
    init_tracing();
    use cobalt_workbench::instance;
    // the dev build takes part only when COBALT_INSTANCE is set
    let args: Vec<String> = std::env::args().skip(1).collect();
    let instance = if !SINGLE_INSTANCE || (cfg!(feature = "agent") && std::env::var("COBALT_INSTANCE").is_err()) { instance::Claim::Primary(instance::Receiver::none()) } else { instance::claim(args) };
    let instance = match instance {
        instance::Claim::Forwarded => return,
        instance::Claim::Primary(r) => r,
    };
    let (host, wakes) = host::channel();
    let (mut wb, toasts) = cobalt_workbench::Workbench::start(host);
    instance.bind(wb.host.clone());
    wb.instance = Some(instance);
    let settings = wb.settings.clone();
    let size = std::env::var("COBALT_WINDOW").ok().and_then(|s| {
        let (w, h) = s.split_once('x')?;
        Some((w.parse::<f32>().ok()?, h.parse::<f32>().ok()?))
    });
    gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(move |cx| {
        gpui_kit::init(cx);
        kit::load_fonts(cx);
        app::bind_keys(cx, &settings);
        let (w, h) = size.unwrap_or((1400., 900.));
        let bounds = Bounds::centered(None, gpui::size(px(w), px(h)), cx);
        let mut wb = Some(wb);
        let mut toasts = Some(toasts);
        let mut wakes = Some(wakes);
        gpui_kit::open_window(
            WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), titlebar: Some(TitlebarOptions { title: Some(cobalt_core::APP_NAME.into()), ..Default::default() }), ..Default::default() },
            cx,
            move |window, cx| {
                let wb = wb.take().expect("one window");
                let (wakes, toasts) = (wakes.take().expect("one window"), toasts.take().unwrap_or_default());
                let view = cx.new(|cx| app::CobaltView::new(wb, wakes, toasts, window, cx));
                #[cfg(feature = "agent")]
                {
                    let (tx, rx) = futures_channel::mpsc::unbounded();
                    agent::serve(tx);
                    view.update(cx, |v, cx| v.listen_agent(rx, window, cx));
                }
                // save the tabs and stop the sessions when the window closes
                let v = view.clone();
                window.on_window_should_close(cx, move |_, cx| {
                    v.update(cx, |v, cx| v.shutdown(cx));
                    true
                });
                view
            },
        )
        .detach_and_log_err(cx);
    });
}

fn init_tracing() {
    use tracing_subscriber::{fmt, EnvFilter};
    let filter = EnvFilter::try_from_env("COBALT_LOG").unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = fmt().with_env_filter(filter).with_writer(std::io::stderr).try_init();
}
