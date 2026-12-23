//! Help › Send feedback: a picture of the window to draw on and redact, and a note. Cobalt sends
//! nothing: the picture and the note go to the clipboard or to a file, or the note fills in a new
//! GitHub issue in the browser, which the user submits. Closing the window keeps the draft until Cobalt closes.

use super::{floating, handle, note, track_open};
use crate::app::CobaltView;
use crate::kit::ph;
use cobalt_workbench::state::ToastKind;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _};
use gpui_kit::TestSupportExt as _;
use gpui_kit::*;
use resvg::tiny_skia;
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

/// Long enough for the menu or palette that ran the command to be gone from the window.
const SETTLE: Duration = Duration::from_millis(300);
const NEW_ISSUE: &str = "https://github.com/methodify/cobalt-sqlworks/issues/new";
/// Windows hands a browser no more than about 2,080 characters.
const URL_MAX: usize = 2000;
const INK: (u8, u8, u8) = (0xe5, 0x3e, 0x3e);

#[derive(Default)]
pub struct State {
    open: bool,
    was_open: bool,
    focus: Option<FocusHandle>,
    shot: Option<Shot>,
    /// Why there is no picture.
    no_shot: Option<String>,
    taking: bool,
    tool: Tool,
    marks: Vec<Mark>,
    drawing: Option<Mark>,
    note: Option<Entity<TextareaState>>,
    /// Where the picture's box was last drawn.
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Tool {
    #[default]
    Pen,
    Box,
    Redact,
}

/// Something drawn on the picture, in the picture's own pixels.
#[derive(Clone, Debug, PartialEq)]
struct Mark {
    tool: Tool,
    /// The pen's path; for a box or a redaction, two opposite corners.
    points: Vec<(f32, f32)>,
}

impl Mark {
    /// Left, top, right, bottom of a box or a redaction.
    fn rect(&self) -> (f32, f32, f32, f32) {
        let (a, b) = (self.points[0], self.points[self.points.len() - 1]);
        (a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1))
    }

    /// A click without a drag leaves nothing behind.
    fn visible(&self) -> bool {
        match self.tool {
            Tool::Pen => self.points.len() > 1,
            _ => {
                let (l, t, r, b) = self.rect();
                r - l >= 3.0 && b - t >= 3.0
            }
        }
    }
}

struct Shot {
    pixels: tiny_skia::Pixmap,
    image: Arc<Image>,
}

impl Shot {
    fn new(pixels: tiny_skia::Pixmap) -> Result<Self, String> {
        let png = pixels.encode_png().map_err(|e| e.to_string())?;
        Ok(Self { pixels, image: Arc::new(Image::from_bytes(ImageFormat::Png, png)) })
    }

    fn size(&self) -> (f32, f32) {
        (self.pixels.width() as f32, self.pixels.height() as f32)
    }
}

/// The pen's width on a picture `w` pixels wide.
fn ink_width(w: f32) -> f32 {
    (w / 400.0).clamp(3.0, 8.0)
}

/// Where a picture of `size` lies in `b`: its scale and top-left corner (the `Contain` fit).
fn fit(b: Bounds<Pixels>, size: (f32, f32)) -> (f32, f32, f32) {
    let (bw, bh) = (f32::from(b.size.width), f32::from(b.size.height));
    let z = (bw / size.0).min(bh / size.1);
    (z, f32::from(b.origin.x) + (bw - size.0 * z) / 2.0, f32::from(b.origin.y) + (bh - size.1 * z) / 2.0)
}

/// The picture with its marks drawn into it. Redactions go last and are solid, so what they cover
/// is gone from the result.
fn burn(pixels: &tiny_skia::Pixmap, marks: &[Mark]) -> tiny_skia::Pixmap {
    use tiny_skia::{FillRule, Paint, PathBuilder, Rect, Stroke, Transform};
    let mut out = pixels.clone();
    let mut paint = Paint { anti_alias: true, ..Default::default() };
    paint.set_color_rgba8(INK.0, INK.1, INK.2, 255);
    let stroke = Stroke { width: ink_width(pixels.width() as f32), line_cap: tiny_skia::LineCap::Round, line_join: tiny_skia::LineJoin::Round, ..Default::default() };
    for m in marks.iter().filter(|m| m.tool != Tool::Redact && m.visible()) {
        let mut p = PathBuilder::new();
        if m.tool == Tool::Box {
            let (l, t, r, b) = m.rect();
            let Some(rect) = Rect::from_ltrb(l, t, r, b) else { continue };
            p.push_rect(rect);
        } else {
            p.move_to(m.points[0].0, m.points[0].1);
            for q in &m.points[1..] {
                p.line_to(q.0, q.1);
            }
        }
        if let Some(p) = p.finish() {
            out.stroke_path(&p, &paint, &stroke, Transform::identity(), None);
        }
    }
    let mut black = Paint { anti_alias: false, ..Default::default() };
    black.set_color_rgba8(0, 0, 0, 255);
    for m in marks.iter().filter(|m| m.tool == Tool::Redact && m.visible()) {
        let (l, t, r, b) = m.rect();
        // whole pixels, outwards: no half-covered edge shows through
        if let Some(rect) = Rect::from_ltrb(l.floor(), t.floor(), r.ceil(), b.ceil()) {
            out.fill_path(&PathBuilder::from_rect(rect), &black, FillRule::Winding, Transform::identity(), None);
        }
    }
    out
}

/// Straight BGRA rows, top down, as an opaque picture; `None` when all black (nothing was drawn).
#[cfg_attr(not(windows), allow(dead_code))]
fn from_bgra(mut px: Vec<u8>, w: u32, h: u32) -> Option<tiny_skia::Pixmap> {
    if px.chunks_exact(4).all(|p| p[..3] == [0, 0, 0]) {
        return None;
    }
    for p in px.chunks_exact_mut(4) {
        p.swap(0, 2);
        p[3] = 255;
    }
    tiny_skia::Pixmap::from_vec(px, tiny_skia::IntSize::from_wh(w, h)?)
}

/// The window's own content, without its title bar, even when another window covers it.
#[cfg(windows)]
mod capture {
    use std::ffi::c_void;
    #[repr(C)]
    #[derive(Default)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }
    #[repr(C)]
    #[derive(Default)]
    struct BitmapInfo {
        size: u32,
        width: i32,
        height: i32,
        planes: u16,
        bit_count: u16,
        compression: u32,
        size_image: u32,
        x_ppm: i32,
        y_ppm: i32,
        clr_used: u32,
        clr_important: u32,
        colors: [u32; 1],
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetClientRect(h: isize, r: *mut Rect) -> i32;
        fn GetWindowRect(h: isize, r: *mut Rect) -> i32;
        fn ClientToScreen(h: isize, p: *mut [i32; 2]) -> i32;
        fn PrintWindow(h: isize, dc: isize, flags: u32) -> i32;
        fn GetDC(h: isize) -> isize;
        fn ReleaseDC(h: isize, dc: isize) -> i32;
    }
    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn CreateCompatibleDC(dc: isize) -> isize;
        fn CreateCompatibleBitmap(dc: isize, w: i32, h: i32) -> isize;
        fn SelectObject(dc: isize, o: isize) -> isize;
        fn DeleteObject(o: isize) -> i32;
        fn DeleteDC(dc: isize) -> i32;
        fn GetDIBits(dc: isize, bm: isize, start: u32, lines: u32, bits: *mut c_void, info: *mut BitmapInfo, usage: u32) -> i32;
    }
    /// Draw a GPU swap chain's content too.
    const PW_RENDERFULLCONTENT: u32 = 2;

    /// Call it off the UI thread: Windows may ask the window to draw itself meanwhile.
    pub fn window(hwnd: isize) -> Option<resvg::tiny_skia::Pixmap> {
        // SAFETY: plain GDI calls; every handle is checked by the call that takes it and released
        // here, and the buffer has the size the header describes
        unsafe {
            let (mut all, mut inner, mut corner) = (Rect::default(), Rect::default(), [0i32; 2]);
            if GetWindowRect(hwnd, &mut all) == 0 || GetClientRect(hwnd, &mut inner) == 0 || ClientToScreen(hwnd, &mut corner) == 0 {
                return None;
            }
            let (w, h) = (all.right - all.left, all.bottom - all.top);
            // the content, inside the frame and the title bar
            let (x, y, iw, ih) = (corner[0] - all.left, corner[1] - all.top, inner.right, inner.bottom);
            if iw <= 0 || ih <= 0 || x < 0 || y < 0 || x + iw > w || y + ih > h {
                return None;
            }
            let screen = GetDC(0);
            let mem = CreateCompatibleDC(screen);
            let bm = CreateCompatibleBitmap(screen, w, h);
            let old = SelectObject(mem, bm);
            let ok = PrintWindow(hwnd, mem, PW_RENDERFULLCONTENT) != 0;
            SelectObject(mem, old);
            let mut px = vec![0u8; w as usize * h as usize * 4];
            // a negative height asks for top-down rows
            let mut info = BitmapInfo { size: 40, width: w, height: -h, planes: 1, bit_count: 32, ..Default::default() };
            let lines = GetDIBits(mem, bm, 0, h as u32, px.as_mut_ptr() as *mut c_void, &mut info, 0);
            DeleteObject(bm);
            DeleteDC(mem);
            ReleaseDC(0, screen);
            if !ok || lines != h {
                return None;
            }
            let row = w as usize * 4;
            let content = px.chunks_exact(row).skip(y as usize).take(ih as usize).flat_map(|r| &r[x as usize * 4..(x + iw) as usize * 4]).copied().collect();
            super::from_bgra(content, iw as u32, ih as u32)
        }
    }
}

#[cfg(windows)]
fn hwnd(window: &Window) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

/// The versions line under the note.
fn details(v: &CobaltView, cx: &App) -> String {
    let theme = if cx.theme().is_dark() { "dark" } else { "light" };
    format!("Cobalt {} · {} {} · {theme} theme · scale {:.0}%", cobalt_workbench::update::CURRENT_VERSION, std::env::consts::OS, std::env::consts::ARCH, v.wb.settings.appearance.ui_scale * 100.0)
}

/// The note as it is copied: what was typed, then the versions line.
fn full_note(typed: &str, details: &str) -> String {
    let typed = typed.trim();
    if typed.is_empty() { details.to_string() } else { format!("{typed}\n\n---\n{details}") }
}

fn percent(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// A new issue with the note filled in: its first line is the title too. A note that is too long for
/// a link is cut, and says so; `true` then.
fn issue_url(typed: &str, details: &str, picture: bool) -> (String, bool) {
    let typed = typed.trim();
    let mut title: String = typed.lines().next().unwrap_or_default().chars().take(80).collect();
    if title.chars().count() < typed.lines().next().unwrap_or_default().chars().count() {
        title.push('…');
    }
    let paste = if picture { "\n\n(Paste the picture here.)" } else { "" };
    let url = |typed: &str| format!("{NEW_ISSUE}?title={}&body={}", percent(&title), percent(&full_note(&format!("{typed}{paste}"), details)));
    let whole = url(typed);
    if whole.len() <= URL_MAX {
        return (whole, false);
    }
    let chars: Vec<char> = typed.chars().collect();
    let cut = |n: usize| url(&format!("{}…\n\n(The rest did not fit in the link.)", chars[..n].iter().collect::<String>()));
    // the most that fits
    let (mut low, mut high) = (0, chars.len());
    while low < high {
        let middle = (low + high).div_ceil(2);
        if cut(middle).len() <= URL_MAX { low = middle } else { high = middle - 1 }
    }
    (cut(low), true)
}

fn state(v: &mut CobaltView) -> &mut State {
    &mut v.overlays_ui.feedback
}

fn toast(v: &mut CobaltView, kind: ToastKind, text: impl Into<String>, cx: &mut Context<CobaltView>) {
    v.add_toasts(vec![(kind, text.into())]);
    cx.notify();
}

/// Help › Send feedback: back to a draft that has something in it, else a new picture.
pub(crate) fn open(v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>) {
    if !v.wb.settings.features.feedback {
        return toast(v, ToastKind::Info, "Send feedback is turned off in Settings › Advanced › Features.", cx);
    }
    let s = state(v);
    let written = s.note.as_ref().is_some_and(|n| !n.read(cx).value().trim().is_empty());
    if s.open || written || !s.marks.is_empty() {
        s.open = true;
        return cx.notify();
    }
    take(v, window, cx);
}

/// A new picture of the window, without this window in it. The note stays.
fn take(v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>) {
    let s = state(v);
    if std::mem::replace(&mut s.taking, true) {
        return;
    }
    s.open = false;
    s.shot = None;
    s.marks.clear();
    s.drawing = None;
    cx.notify();
    #[cfg(windows)]
    let hwnd = hwnd(window);
    #[cfg(not(windows))]
    let _ = window;
    cx.spawn(async move |this, cx| {
        cx.background_executor().timer(SETTLE).await;
        #[cfg(windows)]
        let pixels = cx.background_executor().spawn(async move { hwnd.and_then(capture::window).ok_or_else(|| "Cobalt couldn't take a picture of its window. Choose Retake, or take one with your system's tool and choose Open picture.".to_string()) }).await;
        #[cfg(not(windows))]
        let pixels: Result<tiny_skia::Pixmap, String> = Err("Cobalt can't take a picture of its window on this system. Take one with your system's tool, then choose Open picture.".into());
        let _ = this.update(cx, |v, cx| {
            show(v, pixels);
            let s = state(v);
            s.taking = false;
            s.open = true;
            cx.notify();
        });
    })
    .detach();
}

fn show(v: &mut CobaltView, pixels: Result<tiny_skia::Pixmap, String>) {
    let s = state(v);
    s.marks.clear();
    s.drawing = None;
    match pixels.and_then(Shot::new) {
        Ok(shot) => (s.shot, s.no_shot) = (Some(shot), None),
        Err(e) => (s.shot, s.no_shot) = (None, Some(e)),
    }
}

fn open_picture(cx: &mut Context<CobaltView>) {
    let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Open a PNG picture".into()) });
    cx.spawn(async move |this, cx| {
        let Ok(Ok(Some(paths))) = rx.await else { return };
        let Some(path) = paths.into_iter().next() else { return };
        let _ = this.update(cx, |v, cx| read(v, path, cx));
    })
    .detach();
}

/// Use the PNG file at `path` as the picture. One that can't be read leaves the picture as it was.
pub(crate) fn read(_: &mut CobaltView, path: PathBuf, cx: &mut Context<CobaltView>) {
    cx.spawn(async move |this, cx| {
        let read = cx.background_executor().spawn(async move { std::fs::read(&path).map_err(|e| e.to_string()).and_then(|b| tiny_skia::Pixmap::decode_png(&b).map_err(|e| e.to_string())) }).await;
        let _ = this.update(cx, |v, cx| match read {
            Ok(p) => {
                show(v, Ok(p));
                cx.notify();
            }
            Err(e) => toast(v, ToastKind::Error, format!("Could not open that file as a PNG picture: {e}"), cx),
        });
    })
    .detach();
}

/// The picture with its marks, as PNG bytes.
fn finished(v: &mut CobaltView) -> Option<Result<Vec<u8>, String>> {
    let s = state(v);
    let shot = s.shot.as_ref()?;
    Some(burn(&shot.pixels, &s.marks).encode_png().map_err(|e| e.to_string()))
}

fn copy_picture(v: &mut CobaltView, cx: &mut Context<CobaltView>) {
    match finished(v) {
        Some(Ok(png)) => {
            cx.write_to_clipboard(ClipboardItem::new_image(&Image::from_bytes(ImageFormat::Png, png)));
            toast(v, ToastKind::Info, "Picture copied", cx);
        }
        Some(Err(e)) => toast(v, ToastKind::Error, format!("Could not copy the picture: {e}"), cx),
        None => {}
    }
}

fn copy_note(v: &mut CobaltView, cx: &mut Context<CobaltView>) {
    let typed = state(v).note.as_ref().map(|n| n.read(cx).value().to_string()).unwrap_or_default();
    let text = full_note(&typed, &details(v, cx));
    cx.write_to_clipboard(ClipboardItem::new_string(text));
    toast(v, ToastKind::Info, "Note copied", cx);
}

/// The picture to the clipboard, and a new issue to the browser. The user pastes the one into the
/// other, and submits it.
fn open_issue(v: &mut CobaltView, cx: &mut Context<CobaltView>) {
    let typed = state(v).note.as_ref().map(|n| n.read(cx).value().to_string()).unwrap_or_default();
    let picture = match finished(v) {
        Some(Ok(png)) => {
            cx.write_to_clipboard(ClipboardItem::new_image(&Image::from_bytes(ImageFormat::Png, png)));
            true
        }
        Some(Err(e)) => return toast(v, ToastKind::Error, format!("Could not copy the picture: {e}"), cx),
        None => false,
    };
    let (url, cut) = issue_url(&typed, &details(v, cx), picture);
    // the check scripts open no browser
    if std::env::var_os("COBALT_NO_OPEN").is_none() {
        cx.open_url(&url);
    }
    let mut text = String::from("The issue opens in your browser. ");
    text.push_str(if picture { "The picture is copied: paste it into the issue, then submit it." } else { "Check it, then submit it." });
    if cut {
        text.push_str(" The note was too long for the link. To add the rest, choose Copy note.");
    }
    toast(v, ToastKind::Info, text, cx);
}

fn save_picture(cx: &mut Context<CobaltView>) {
    let dir = std::env::current_dir().unwrap_or_default();
    let rx = cx.prompt_for_new_path(&dir, Some("cobalt-feedback.png"));
    cx.spawn(async move |this, cx| {
        let Ok(Ok(Some(mut path))) = rx.await else { return };
        if path.extension().is_none() {
            path.set_extension("png");
        }
        let _ = this.update(cx, |v, cx| write(v, path, cx));
    })
    .detach();
}

/// Write the picture to `path`; false when there is none.
pub(crate) fn write(v: &mut CobaltView, path: PathBuf, cx: &mut Context<CobaltView>) -> bool {
    let Some(png) = finished(v) else { return false };
    match png.and_then(|png| std::fs::write(&path, png).map_err(|e| e.to_string())) {
        Ok(()) => toast(v, ToastKind::Info, format!("Picture saved to {}", path.display()), cx),
        Err(e) => toast(v, ToastKind::Error, format!("Could not save the picture: {e}"), cx),
    }
    true
}

pub(super) fn render(v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>) -> Option<AnyElement> {
    let mut s = std::mem::take(&mut v.overlays_ui.feedback);
    let open = s.open;
    let focus = handle(&mut s.focus, cx);
    track_open(v, open, &mut s.was_open, &focus, window, cx);
    if open && s.note.is_none() {
        s.note = Some(cx.new(|cx| TextareaState::new(window, cx).rows(3).placeholder("What happened, and what did you expect?")));
    }
    v.overlays_ui.feedback = s;
    if !open {
        return None;
    }
    let details = details(v, cx);
    let theme = cx.theme().clone();
    let s = state(v);
    let (has_shot, has_marks) = (s.shot.is_some(), !s.marks.is_empty());
    let tool = |t: Tool, id: &'static str, glyph: &'static str, label: &'static str, tip: &'static str, cx: &mut Context<CobaltView>| {
        Button::new(id).small().ghost().child(h_flex().gap_1().child(crate::kit::icon(glyph)).child(label)).accessibility_label(format!("feedback {}", label.to_lowercase())).selected(s.tool == t).disabled(!has_shot).tooltip(tip).on_click(cx.listener(move |v, _, _, cx| {
            state(v).tool = t;
            cx.notify();
        }))
    };
    let bar = h_flex()
        .gap_1()
        .flex_wrap()
        .child(tool(Tool::Pen, "fb-pen", ph::PENCIL_SIMPLE, "Draw", "Draw freehand", cx))
        .child(tool(Tool::Box, "fb-box", ph::SQUARE, "Box", "Draw a box around something", cx))
        .child(tool(Tool::Redact, "fb-redact", ph::EYE_SLASH, "Redact", "Cover something with solid black. What is under it is removed from the picture you copy or save.", cx))
        .child(Button::new("fb-undo").small().ghost().label("Undo").accessibility_label("feedback undo").disabled(!has_marks).tooltip("Remove the last mark").on_click(cx.listener(|v, _, _, cx| {
            state(v).marks.pop();
            cx.notify();
        })))
        .child(div().flex_1())
        .child(Button::new("fb-retake").small().ghost().label("Retake").accessibility_label("feedback retake").tooltip("Take a new picture of the window. Your note stays; the marks go.").on_click(cx.listener(|v, _, window, cx| take(v, window, cx))))
        .child(Button::new("fb-open").small().ghost().label("Open picture…").accessibility_label("feedback open picture").tooltip("Use a PNG file instead").on_click(cx.listener(|_, _, _, cx| open_picture(cx))));
    let picture = match &s.shot {
        Some(shot) => canvas_of(shot, s, cx),
        None => {
            let why = SharedString::from(s.no_shot.clone().unwrap_or_default());
            div().id("feedback-no-picture").role(Role::Status).aria_label(why.clone()).test_support().p_4().text_sm().text_color(theme.muted_foreground).child(why).into_any_element()
        },
    };
    let input = s.note.clone()?;
    let body = v_flex()
        .size_full()
        .min_h_0()
        .gap_2()
        .child(note("Check the picture before you share it: it can show data, server names, and your account. Cobalt sends nothing itself. Issues on GitHub are public.", cx))
        .child(bar)
        .child(div().flex_1().min_h_0().w_full().rounded_md().border_1().border_color(theme.border).bg(theme.muted).overflow_hidden().child(picture))
        .child(Textarea::new(&input).aria_label("feedback note"))
        .child(note(format!("Added to the note: {details}"), cx))
        .child(
            h_flex()
                .gap_2()
                .justify_end()
                .child(Button::new("fb-copy-note").small().label("Copy note").accessibility_label("feedback copy note").on_click(cx.listener(|v, _, _, cx| copy_note(v, cx))))
                .child(Button::new("fb-save").small().label("Save picture…").accessibility_label("feedback save picture").disabled(!has_shot).on_click(cx.listener(|_, _, _, cx| save_picture(cx))))
                .child(Button::new("fb-copy").small().label("Copy picture").accessibility_label("feedback copy picture").disabled(!has_shot).on_click(cx.listener(|v, _, _, cx| copy_picture(v, cx))))
                .child(Button::new("fb-issue").small().primary().label("Open GitHub issue").accessibility_label("feedback open github issue").tooltip("Copies the picture and opens a new issue in your browser with your note. Nothing is public until you submit it. You need a GitHub account.").on_click(cx.listener(|v, _, _, cx| open_issue(v, cx)))),
        );
    // not modal: a click beside it must not take the draft off the screen
    Some(floating(false, "feedback-window", "Send feedback", (980., 760.), 0, &focus, |v| state(v).open = false, body, cx))
}

/// The picture and its marks, with the pointer drawing on it.
fn canvas_of(shot: &Shot, s: &State, cx: &mut Context<CobaltView>) -> AnyElement {
    let size = shot.size();
    let marks: Vec<Mark> = s.marks.iter().chain(&s.drawing).cloned().collect();
    let count = s.marks.len();
    let cell = s.bounds.clone();
    let paint = canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            cell.set(Some(b));
            let (z, x0, y0) = fit(b, size);
            let at = |p: (f32, f32)| point(px(x0 + p.0 * z), px(y0 + p.1 * z));
            let ink: Hsla = rgb((INK.0 as u32) << 16 | (INK.1 as u32) << 8 | INK.2 as u32).into();
            let width = px((ink_width(size.0) * z).max(1.0));
            // the same order as in the finished picture: redactions on top
            for m in marks.iter().filter(|m| m.tool != Tool::Redact && m.visible()) {
                let mut p = PathBuilder::stroke(width);
                if m.tool == Tool::Box {
                    let (l, t, r, b) = m.rect();
                    p.move_to(at((l, t)));
                    for q in [(r, t), (r, b), (l, b)] {
                        p.line_to(at(q));
                    }
                    p.close();
                } else {
                    p.move_to(at(m.points[0]));
                    for q in &m.points[1..] {
                        p.line_to(at(*q));
                    }
                }
                if let Ok(p) = p.build() {
                    window.paint_path(p, ink);
                }
            }
            for m in marks.iter().filter(|m| m.tool == Tool::Redact && m.visible()) {
                let (l, t, r, b) = m.rect();
                window.paint_quad(fill(Bounds::from_corners(at((l, t)), at((r, b))), black()));
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full();
    div()
        .id("feedback-picture")
        .role(Role::Image)
        .aria_label(format!("feedback picture, {count} mark{}", if count == 1 { "" } else { "s" }))
        .test_support()
        .relative()
        .size_full()
        .cursor(CursorStyle::Crosshair)
        .child(img(shot.image.clone()).size_full().object_fit(ObjectFit::Contain))
        .child(paint)
        .on_mouse_down(MouseButton::Left, cx.listener(|v, e: &MouseDownEvent, _, cx| {
            let s = state(v);
            if let Some(p) = s.on_picture(e.position) {
                s.drawing = Some(Mark { tool: s.tool, points: vec![p] });
                cx.notify();
            }
        }))
        .on_mouse_move(cx.listener(|v, e: &MouseMoveEvent, _, cx| {
            let s = state(v);
            if s.drawing.is_none() {
                return;
            }
            if e.pressed_button != Some(MouseButton::Left) {
                s.finish();
            } else {
                s.extend(e.position);
            }
            cx.notify();
        }))
        .on_mouse_up(MouseButton::Left, cx.listener(|v, e: &MouseUpEvent, _, cx| {
            let s = state(v);
            s.extend(e.position);
            s.finish();
            cx.notify();
        }))
        .on_mouse_up_out(MouseButton::Left, cx.listener(|v, e: &MouseUpEvent, _, cx| {
            let s = state(v);
            if s.drawing.is_some() {
                s.extend(e.position);
                s.finish();
                cx.notify();
            }
        }))
        .into_any_element()
}

impl State {
    /// A window position in the picture's pixels, kept inside the picture.
    fn on_picture(&self, p: Point<Pixels>) -> Option<(f32, f32)> {
        let size = self.shot.as_ref()?.size();
        let (z, x0, y0) = fit(self.bounds.get()?, size);
        Some((((f32::from(p.x) - x0) / z).clamp(0.0, size.0), ((f32::from(p.y) - y0) / z).clamp(0.0, size.1)))
    }

    fn extend(&mut self, p: Point<Pixels>) {
        let Some(p) = self.on_picture(p) else { return };
        if let Some(m) = self.drawing.as_mut() {
            if m.tool != Tool::Pen {
                m.points.truncate(1);
            }
            if m.points.last() != Some(&p) {
                m.points.push(p);
            }
        }
    }

    fn finish(&mut self) {
        self.marks.extend(self.drawing.take().filter(Mark::visible));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // gpui_kit exports a `test` macro of its own
    use core::prelude::v1::test;

    fn white(w: u32, h: u32) -> tiny_skia::Pixmap {
        let mut p = tiny_skia::Pixmap::new(w, h).unwrap();
        p.fill(tiny_skia::Color::WHITE);
        p
    }
    fn at(p: &tiny_skia::Pixmap, x: u32, y: u32) -> [u8; 4] {
        let c = p.pixel(x, y).unwrap();
        [c.red(), c.green(), c.blue(), c.alpha()]
    }

    #[test]
    fn a_redaction_is_solid_whatever_is_drawn_after_it() {
        let marks = [
            Mark { tool: Tool::Redact, points: vec![(60.4, 40.4), (20.6, 10.6)] },
            Mark { tool: Tool::Pen, points: vec![(0.0, 25.0), (99.0, 25.0)] },
        ];
        let out = burn(&white(100, 50), &marks);
        for y in 10..41 {
            for x in 20..61 {
                assert_eq!(at(&out, x, y), [0, 0, 0, 255], "at {x},{y}");
            }
        }
        assert_eq!(at(&out, 80, 25), [INK.0, INK.1, INK.2, 255], "the pen shows beside it");
        assert_eq!(at(&out, 80, 45), [255; 4]);
    }

    #[test]
    fn a_click_leaves_no_mark() {
        assert!(!Mark { tool: Tool::Pen, points: vec![(1.0, 1.0)] }.visible());
        assert!(!Mark { tool: Tool::Redact, points: vec![(1.0, 1.0)] }.visible());
        assert!(Mark { tool: Tool::Box, points: vec![(9.0, 9.0), (1.0, 1.0)] }.visible());
    }

    #[test]
    fn a_position_maps_to_the_picture_and_stays_inside() {
        let mut s = State { shot: Some(Shot::new(white(200, 100)).unwrap()), ..Default::default() };
        // 400 × 400: the picture is drawn twice as large, 100 below the top
        s.bounds = Rc::new(Cell::new(Some(Bounds::new(point(px(10.), px(20.)), size(px(400.), px(400.))))));
        assert_eq!(s.on_picture(point(px(210.), px(220.))), Some((100.0, 50.0)));
        assert_eq!(s.on_picture(point(px(0.), px(1000.))), Some((0.0, 100.0)));
    }

    #[test]
    fn captured_rows_become_an_opaque_picture() {
        let p = from_bgra(vec![1, 2, 3, 0, 4, 5, 6, 0], 2, 1).unwrap();
        assert_eq!((at(&p, 0, 0), at(&p, 1, 0)), ([3, 2, 1, 255], [6, 5, 4, 255]));
        assert!(from_bgra(vec![0; 8], 2, 1).is_none(), "a window that drew nothing");
    }

    #[test]
    fn an_issue_has_the_note_and_fits_in_a_link() {
        let (url, cut) = issue_url("It broke & é\nSecond line", "Cobalt 1", true);
        assert!(!cut);
        assert_eq!(url, format!("{NEW_ISSUE}?title=It%20broke%20%26%20%C3%A9&body=It%20broke%20%26%20%C3%A9%0ASecond%20line%0A%0A%28Paste%20the%20picture%20here.%29%0A%0A---%0ACobalt%201"));
        assert_eq!(issue_url("", "Cobalt 1", false).0, format!("{NEW_ISSUE}?title=&body=Cobalt%201"));
        let (url, cut) = issue_url(&"é".repeat(3000), "Cobalt 1", true);
        assert!(cut && url.len() <= URL_MAX && url.len() > URL_MAX - 10, "{}", url.len());
        assert!(url.ends_with("---%0ACobalt%201") && url.contains("did%20not%20fit"));
    }

    #[test]
    fn the_note_ends_with_the_versions() {
        assert_eq!(full_note("  It broke \n", "Cobalt 1"), "It broke\n\n---\nCobalt 1");
        assert_eq!(full_note(" ", "Cobalt 1"), "Cobalt 1");
    }
}
