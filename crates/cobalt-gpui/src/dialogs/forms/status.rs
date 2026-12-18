//! Dialogs that watch something in flight: signing in (browser or device code) and an update
//! (offer, download progress, install).

use super::{buttons, card, closed, note};
use crate::app::CobaltView;
use crate::kit::{icon, ph};
use cobalt_workbench::state::{Dialog, ToastKind};
use cobalt_workbench::update::{self, DownloadProgress, InstallWhen, UpdateDownload};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    progress::Progress,
    spinner::Spinner,
    v_flex, ActiveTheme as _, Disableable as _, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::TestSupportExt as _;
use gpui_kit::*;
use std::sync::Arc;
use std::time::Duration;

type Cx<'a> = Context<'a, CobaltView>;

/// A small button with a Phosphor glyph before its text.
fn icon_button(id: impl Into<ElementId>, glyph: &'static str, label: &'static str) -> Button {
    Button::new(id).small().accessibility_label(label).child(h_flex().gap_1().child(icon(glyph)).child(label))
}

// ---- Signing in ----

pub fn auth(v: &mut CobaltView, window: &mut Window, cx: &mut Cx) -> AnyElement {
    let Dialog::AuthWaiting { profile, message, device, url, started, .. } = &v.wb.state.dialog else { unreachable!() };
    let title = format!("Signing in to {}", profile.display_name());
    let message = message.clone();
    let secs = started.elapsed().as_secs();
    let url = url.lock().clone();
    let device = device.lock().clone();
    // the waiting clock ticks (and the device code shows up) without other wakes
    v.schedule_wake(Duration::from_millis(250), cx);
    let theme = cx.theme().clone();
    card(v, title, 420., window, cx)
        .child(h_flex().gap_2().child(Spinner::new()).child(div().id("auth-message").role(Role::Status).aria_label(message.clone()).test_support().text_sm().child(message)))
        .child(note(format!("Waiting {}:{:02} — the sign-in link stays valid for 15 minutes.", secs / 60, secs % 60), cx))
        .when_some(url, |d, u| {
            let u2 = u.clone();
            d.child(
                h_flex()
                    .gap_2()
                    .child(icon_button("auth-open-again", ph::ARROW_SQUARE_OUT, "Open browser again").on_click(move |_, _, cx| cx.open_url(&u)))
                    .child(icon_button("auth-copy-link", ph::COPY, "Copy sign-in link").on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(u2.clone())))),
            )
        })
        .when_some(device, |d, (code, page)| {
            let (page2, page3, code2) = (page.clone(), page.clone(), code.clone());
            d.child(
                v_flex()
                    .gap_1()
                    .child(div().text_sm().child("Open this page and enter the code:"))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(div().id("device-link").role(Role::Link).aria_label(page.clone()).test_support().text_sm().text_color(theme.link).cursor_pointer().child(page).on_click(move |_, _, cx| cx.open_url(&page2)))
                            .child(Button::new("device-open").small().label("Open").on_click(move |_, _, cx| cx.open_url(&page3))),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(div().id("device-code").role(Role::Status).aria_label(format!("code {code}")).test_support().text_2xl().font_weight(FontWeight::BOLD).font_family(theme.mono_font_family.clone()).child(code))
                            .child(Button::new("device-copy").small().accessibility_label("Copy code").tooltip("Copy code").child(icon(ph::COPY)).on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(code2.clone())))),
                    ),
            )
        })
        .child(buttons().child(Button::new("cancel-dialog").label("Cancel").on_click(cx.listener(|v, _, window, cx| super::cancel(v, window, cx)))))
        .into_any_element()
}

// ---- Update available ----

/// What a button of the update dialog does.
#[derive(Clone, Copy)]
enum Act {
    /// Stop the download and close.
    CancelDownload,
    /// Close; whatever is in flight goes on.
    Hide,
    /// Download (or install the verified download) now or on exit.
    Start(InstallWhen),
    /// Open the release page in the browser and close.
    OpenPage,
    /// Skip this version and close.
    Skip,
}

/// The download for this version, if any: (done, total, stage, finished, when, name).
fn snapshot(v: &CobaltView, version: &str) -> Option<(u64, u64, String, Option<Result<std::path::PathBuf, String>>, InstallWhen, String)> {
    let d = v.wb.state.update_download.as_ref().filter(|d| d.version == version)?;
    let p = d.progress.lock();
    Some((p.done, p.total, p.stage.clone(), p.finished.clone(), d.when, d.name.clone()))
}

// TODO(shared): `cobalt_runtime::fmt_bytes` (no cobalt-runtime dependency here); copied.
fn fmt_bytes(b: u64) -> String {
    const K: f64 = 1024.0;
    let b = b as f64;
    if b >= K * K * K {
        format!("{:.1} GB", b / (K * K * K))
    } else if b >= K * K {
        format!("{:.0} MB", b / (K * K))
    } else if b >= K {
        format!("{:.0} KB", b / K)
    } else {
        format!("{b} B")
    }
}

/// A button's click handler.
fn act(a: Act, cx: &mut Cx) -> Box<dyn Fn(&ClickEvent, &mut Window, &mut App)> {
    Box::new(cx.listener(move |v, _: &ClickEvent, window, cx| update_act(v, a, window, cx)))
}

pub fn update(v: &mut CobaltView, window: &mut Window, cx: &mut Cx) -> AnyElement {
    let Dialog::UpdateAvailable { info } = &v.wb.state.dialog else { unreachable!() };
    let info = info.clone();
    let version = info.version.clone();
    let snap = snapshot(v, &version);
    let theme = cx.theme().clone();
    let has_asset = info.asset.is_some();
    let body: AnyElement = match snap {
        Some((done, total, stage, None, when, name)) => {
            // in flight: poll the progress
            v.schedule_wake(Duration::from_millis(250), cx);
            let frac = if total > 0 { (done as f32 / total as f32).min(1.0) } else { 0.0 };
            let text = if total > 0 { format!("{stage} — {} / {}", fmt_bytes(done), fmt_bytes(total)) } else { stage };
            let when_text = match when {
                InstallWhen::Now => "Cobalt closes and the installer starts as soon as the download is verified.",
                InstallWhen::OnExit => "The installer starts when you close Cobalt.",
            };
            v_flex()
                .gap_2()
                .child(Progress::new("update-progress").value(frac * 100.).loading(total == 0).accessibility_label(text.clone()))
                .child(div().text_sm().child(text))
                .child(note(format!("{name} · {when_text}"), cx))
                .child(buttons().child(Button::new("update-cancel-download").label("Cancel download").on_click(act(Act::CancelDownload, cx))).child(Button::new("update-hide").label("Hide").tooltip("The download goes on; Help › Check for updates brings this back.").on_click(act(Act::Hide, cx))))
                .into_any_element()
        }
        Some((_, _, _, Some(Ok(path)), when, _)) => v_flex()
            .gap_2()
            .child(h_flex().gap_1().text_sm().text_color(theme.success).child(icon(ph::CHECK_CIRCLE)).child(format!("Downloaded and verified: {}", path.display())))
            .child(
                buttons()
                    .when(when == InstallWhen::OnExit, |d| d.child(div().text_sm().child("The installer starts when you close Cobalt.")).child(Button::new("update-install-now").primary().label("Install now").on_click(act(Act::Start(InstallWhen::Now), cx))))
                    .child(Button::new("update-later").label("Later").on_click(act(Act::Hide, cx))),
            )
            .into_any_element(),
        Some((_, _, _, Some(Err(e)), _, _)) => v_flex()
            .gap_2()
            .child(div().id("update-error").role(Role::Alert).aria_label(format!("Download failed: {e}")).test_support().text_sm().text_color(theme.danger).child(format!("Download failed: {e}")))
            .child(
                buttons()
                    .child(Button::new("update-retry").primary().label("Try again").disabled(!has_asset).on_click(act(Act::Start(InstallWhen::Now), cx)))
                    .child(Button::new("update-open-page").label("Open download page").on_click(act(Act::OpenPage, cx)))
                    .child(Button::new("update-later").label("Later").on_click(act(Act::CancelDownload, cx))),
            )
            .into_any_element(),
        None => {
            let asset = match &info.asset {
                Some(a) => note(format!("{} ({})", a.name, fmt_bytes(a.size)), cx),
                None => div().text_sm().text_color(theme.warning).child("No installer for this platform in the release; the download page has every build."),
            };
            let footnote = if cfg!(windows) { "The installer is checked against the release's SHA256SUMS before it runs; it updates in place and keeps your settings." } else { "The package is checked against the release's SHA256SUMS, then opened with the system installer." };
            v_flex()
                .gap_2()
                .child(asset)
                .child(
                    buttons()
                        .child(Button::new("update-download").primary().label("Download and install").disabled(!has_asset).on_click(act(Act::Start(InstallWhen::Now), cx)))
                        .child(Button::new("update-on-exit").label("Install when I close Cobalt").disabled(!has_asset).on_click(act(Act::Start(InstallWhen::OnExit), cx)))
                        .child(Button::new("update-open-page").label("Open download page").on_click(act(Act::OpenPage, cx)))
                        .child(Button::new("update-skip").label("Skip this version").on_click(act(Act::Skip, cx)))
                        .child(Button::new("update-later").label("Later").on_click(act(Act::Hide, cx))),
                )
                .child(note(footnote, cx))
                .into_any_element()
        }
    };
    let notes: String = info.notes.chars().take(4000).collect();
    card(v, format!("Cobalt SQL Works {version} is available"), 540., window, cx)
        .child(div().text_sm().text_color(theme.muted_foreground).child(format!("You have {}.", update::CURRENT_VERSION)))
        .when(!notes.trim().is_empty(), |d| d.child(div().id("update-notes").max_h(px(200.)).overflow_y_scroll().text_sm().child(notes)))
        .child(body)
        .into_any_element()
}

/// Enter: the dialog's primary button (install the verified download, or download and install).
pub fn update_enter(v: &mut CobaltView, window: &mut Window, cx: &mut Cx) {
    let Dialog::UpdateAvailable { info } = &v.wb.state.dialog else { return };
    let has_asset = info.asset.is_some();
    match snapshot(v, &info.version.clone()) {
        Some((_, _, _, Some(Ok(_)), InstallWhen::OnExit, _)) => update_act(v, Act::Start(InstallWhen::Now), window, cx),
        None if has_asset => update_act(v, Act::Start(InstallWhen::Now), window, cx),
        _ => {}
    }
}

fn update_act(v: &mut CobaltView, a: Act, window: &mut Window, cx: &mut Cx) {
    let Dialog::UpdateAvailable { info } = std::mem::take(&mut v.wb.state.dialog) else { return };
    let version = info.version.clone();
    let finished = snapshot(v, &version).and_then(|s| s.3);
    let mut done = !matches!(a, Act::Start(_));
    match a {
        Act::CancelDownload => {
            v.wb.state.update_download = None;
            v.wb.state.pending_installer = None;
        }
        Act::Hide => {}
        Act::OpenPage => cx.open_url(&info.url),
        Act::Skip => v.wb.state.skip_version_request = Some(version.clone()),
        Act::Start(when) => match finished {
            Some(Ok(path)) => {
                // already on disk and verified: install now
                v.wb.state.pending_installer = Some(path);
                v.wb.state.close_for_update = true;
                done = true;
            }
            _ => {
                let progress = Arc::new(parking_lot::Mutex::new(DownloadProgress::default()));
                let name = info.asset.as_ref().map(|a| a.name.clone()).unwrap_or_default();
                v.wb.state.update_download = Some(UpdateDownload { version: version.clone(), name, when, progress: progress.clone() });
                v.wb.state.pending_installer = None;
                let info2 = info.clone();
                v.op(
                    |_, c| {
                        update::spawn_download(c.session, c.host.clone(), &info2, c.paths.local_data_dir.join("updates"), progress);
                        if when == InstallWhen::OnExit {
                            c.toast(ToastKind::Info, format!("Downloading Cobalt {version}; the installer starts when you close Cobalt."));
                        }
                    },
                    cx,
                );
            }
        },
    }
    if done {
        closed(v, window, cx);
    } else {
        v.wb.state.dialog = Dialog::UpdateAvailable { info };
        cx.notify();
    }
}
