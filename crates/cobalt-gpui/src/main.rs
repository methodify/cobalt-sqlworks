//! Cobalt SQL Works on GPUI (Slate 6, docs/design/gpui_port.md): the GPUI front end over
//! `cobalt-workbench`. This is the shipped Cobalt binary (`cobalt`).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

extern crate gpui_kit as gpui;

#[cfg(feature = "agent")]
mod agent;
mod app;
mod choose;
mod completion;
mod dialogs;
mod editkeys;
mod floats;
mod fonts;
mod graph;
mod grid;
mod host;
mod keymap;
mod kit;
mod logs;
mod map;
mod marks;
mod menubar;
mod messages;
mod overlays;
mod pages;
mod panes;
mod plan;
mod servers;
mod setviews;
mod tabbody;
mod themes;

use gpui_kit::*;

/// One Cobalt per user: a second launch hands its files to the running one. The dev build with
/// the agent feature takes part only when COBALT_INSTANCE is set.
const SINGLE_INSTANCE: bool = true;

fn main() {
    // a coding agent started this process: it talks over standard input and output, and opens no
    // window (docs/design/mcp_server.md)
    if std::env::args().nth(1).as_deref() == Some("mcp") {
        std::process::exit(match cobalt_store::AppPaths::new() {
            Ok(paths) => cobalt_mcp::run(&paths.data_dir),
            Err(e) => {
                eprintln!("cobalt mcp: {e}");
                1
            }
        });
    }
    logs::init();
    use cobalt_workbench::instance;
    // the dev build takes part only when COBALT_INSTANCE is set
    let args: Vec<String> = std::env::args().skip(1).collect();
    let instance = if !SINGLE_INSTANCE || (cfg!(feature = "agent") && std::env::var("COBALT_INSTANCE").is_err()) { instance::Claim::Primary(instance::Receiver::none()) } else { instance::claim(args) };
    let instance = match instance {
        instance::Claim::Forwarded => return,
        instance::Claim::Primary(r) => r,
    };
    if let Ok(paths) = cobalt_store::AppPaths::new() {
        logs::open(&paths.log_dir);
        logs::set_level(&cobalt_store::load_settings(&paths.settings_file()).advanced.log_level);
    }
    let (host, wakes) = host::channel();
    let (mut wb, toasts) = cobalt_workbench::Workbench::start(host);
    instance.bind(wb.host.clone());
    wb.instance = Some(instance);
    let settings = wb.settings.clone();
    let store = wb.store.clone();
    let size = std::env::var("COBALT_WINDOW").ok().and_then(|s| {
        let (w, h) = s.split_once('x')?;
        Some((w.parse::<f32>().ok()?, h.parse::<f32>().ok()?))
    });
    gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(move |cx| {
        gpui_kit::init(cx);
        kit::load_fonts(cx);
        app::bind_keys(cx, &settings);
        // the window as it was when Cobalt last closed (COBALT_WINDOW, for scripts, wins)
        let (bounds, maximized) = match size {
            Some((w, h)) => (Bounds::centered(None, gpui::size(px(w), px(h)), cx), false),
            None => saved_window(&store, cx),
        };
        let mut wb = Some(wb);
        let mut toasts = Some(toasts);
        let mut wakes = Some(wakes);
        gpui_kit::open_window(
            WindowOptions { window_bounds: Some(if maximized { WindowBounds::Maximized(bounds) } else { WindowBounds::Windowed(bounds) }), titlebar: Some(TitlebarOptions { title: Some(cobalt_core::APP_NAME.into()), ..Default::default() }), ..Default::default() },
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
                window.on_window_should_close(cx, move |window, cx| {
                    save_window(&v.read(cx).wb.store, window);
                    v.update(cx, |v, cx| v.shutdown(cx));
                    true
                });
                view
            },
        )
        .detach_and_log_err(cx);
    });
}

/// The window's place and size as saved in the store (`kv` key `window`): x, y, width, height
/// (logical pixels) and whether it was maximized.
type SavedWindow = (f32, f32, f32, f32, bool);

/// The saved window, if it still fits on a display (a monitor may have gone since); else the
/// default size, centred.
fn saved_window(store: &cobalt_store::Store, cx: &App) -> (Bounds<Pixels>, bool) {
    let default = (Bounds::centered(None, gpui::size(px(1400.), px(900.)), cx), false);
    let Some((x, y, w, h, maximized)) = store.get_kv::<SavedWindow>("window").ok().flatten() else { return default };
    if w < 400. || h < 300. {
        return default;
    }
    let b = Bounds::new(gpui::point(px(x), px(y)), gpui::size(px(w), px(h)));
    // its title bar must be on a display, so it can be dragged back
    let title = Bounds::new(b.origin, gpui::size(b.size.width, px(30.)));
    if cx.displays().iter().any(|d| d.bounds().intersects(&title)) {
        (b, maximized)
    } else {
        (Bounds::centered(None, b.size, cx), maximized)
    }
}

/// Remember the window's place and size (its restored size when maximized) for the next start.
pub(crate) fn save_window(store: &cobalt_store::Store, window: &Window) {
    let (b, maximized) = match window.window_bounds() {
        WindowBounds::Windowed(b) => (b, false),
        WindowBounds::Maximized(b) | WindowBounds::Fullscreen(b) => (b, true),
    };
    let s: SavedWindow = (b.origin.x.into(), b.origin.y.into(), b.size.width.into(), b.size.height.into(), maximized);
    if let Err(e) = store.set_kv("window", &s) {
        tracing::warn!("window size not saved: {e}");
    }
}
