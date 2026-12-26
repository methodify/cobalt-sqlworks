//! A window's own pixels through `PrintWindow`, so a shot shows the app even when another
//! window covers it (a copy of the screen would capture that window instead).

use std::ffi::c_void;

type Hwnd = *mut c_void;
type Hdc = *mut c_void;
type Hgdi = *mut c_void;

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
struct BitmapInfoHeader {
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
}

#[repr(C)]
struct BitmapInfo {
    header: BitmapInfoHeader,
    colors: [u32; 1],
}

#[link(name = "user32")]
extern "system" {
    fn EnumWindows(cb: extern "system" fn(Hwnd, isize) -> i32, lparam: isize) -> i32;
    fn GetWindowThreadProcessId(h: Hwnd, pid: *mut u32) -> u32;
    fn IsWindowVisible(h: Hwnd) -> i32;
    fn GetWindowRect(h: Hwnd, r: *mut Rect) -> i32;
    fn PrintWindow(h: Hwnd, dc: Hdc, flags: u32) -> i32;
    fn GetDC(h: Hwnd) -> Hdc;
    fn ReleaseDC(h: Hwnd, dc: Hdc) -> i32;
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateCompatibleDC(dc: Hdc) -> Hdc;
    fn CreateCompatibleBitmap(dc: Hdc, w: i32, h: i32) -> Hgdi;
    fn SelectObject(dc: Hdc, o: Hgdi) -> Hgdi;
    fn DeleteObject(o: Hgdi) -> i32;
    fn DeleteDC(dc: Hdc) -> i32;
    fn GetDIBits(dc: Hdc, bm: Hgdi, start: u32, lines: u32, bits: *mut c_void, info: *mut BitmapInfo, usage: u32) -> i32;
}

/// Draw the window even when its content comes from DirectComposition (a GPU swap chain).
const PW_RENDERFULLCONTENT: u32 = 2;

struct Search {
    pid: u32,
    found: Vec<(Hwnd, Rect)>,
}

extern "system" fn each(h: Hwnd, lparam: isize) -> i32 {
    // SAFETY: lparam is the &mut Search that `windows_of` passes, alive for the whole enumeration
    let s = unsafe { &mut *(lparam as *mut Search) };
    let mut pid = 0;
    let mut r = Rect::default();
    unsafe {
        GetWindowThreadProcessId(h, &mut pid);
        if pid == s.pid && IsWindowVisible(h) != 0 && GetWindowRect(h, &mut r) != 0 {
            s.found.push((h, r));
        }
    }
    1
}

/// The same windows by handle.
pub fn handles_of(pid: u32) -> Vec<isize> {
    windows_of(pid).into_iter().map(|(h, _)| h as isize).collect()
}

/// The process's visible top-level windows, front to back.
fn windows_of(pid: u32) -> Vec<(Hwnd, Rect)> {
    let mut s = Search { pid, found: Vec::new() };
    unsafe { EnumWindows(each, &mut s as *mut Search as isize) };
    s.found
}

/// The pixels of a screen rectangle `[left, top, width, height]` as the process's frontmost
/// window that holds it draws them: bottom-up BGRA rows, as `uiautomation`'s `Screenshot` keeps
/// them. None when no window holds it or the
/// window would not draw.
pub fn capture(pid: u32, rect: [i32; 4]) -> Option<(Vec<u8>, u32, u32)> {
    let [x, y, w, h] = rect;
    if w <= 0 || h <= 0 {
        return None;
    }
    // the frontmost window that holds the rectangle (a dialog in front of the main window)
    // (a pixel of slack: UI Automation's rectangles can run one past the window's)
    let (hwnd, wr) = windows_of(pid).into_iter().find(|(_, r)| r.left <= x && r.top <= y && r.right + 1 >= x + w && r.bottom + 1 >= y + h)?;
    let (w, h) = (w.min(wr.right - x), h.min(wr.bottom - y));
    let (ww, wh) = (wr.right - wr.left, wr.bottom - wr.top);
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        let mem = CreateCompatibleDC(screen);
        let bm = CreateCompatibleBitmap(screen, ww, wh);
        let old = SelectObject(mem, bm);
        let ok = PrintWindow(hwnd, mem, PW_RENDERFULLCONTENT) != 0;
        SelectObject(mem, old);
        let mut px = vec![0u8; (ww * wh * 4) as usize];
        let mut info = BitmapInfo {
            // a negative height asks for top-down rows
            header: BitmapInfoHeader { size: std::mem::size_of::<BitmapInfoHeader>() as u32, width: ww, height: -wh, planes: 1, bit_count: 32, compression: 0, size_image: 0, x_ppm: 0, y_ppm: 0, clr_used: 0, clr_important: 0 },
            colors: [0],
        };
        let lines = GetDIBits(mem, bm, 0, wh as u32, px.as_mut_ptr() as *mut c_void, &mut info, 0);
        DeleteObject(bm);
        DeleteDC(mem);
        ReleaseDC(std::ptr::null_mut(), screen);
        if !ok || lines != wh {
            return None;
        }
        // crop to the rectangle, bottom row first, opaque
        let (ox, oy) = (x - wr.left, y - wr.top);
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for row in (oy..oy + h).rev() {
            let start = ((row * ww + ox) * 4) as usize;
            for p in px[start..start + (w * 4) as usize].chunks_exact(4) {
                out.extend_from_slice(&[p[0], p[1], p[2], 255]);
            }
        }
        // a swap chain PrintWindow could not reach comes back all black
        if out.chunks_exact(4).all(|p| p[0] == 0 && p[1] == 0 && p[2] == 0) {
            return None;
        }
        Some((out, w as u32, h as u32))
    }
}
