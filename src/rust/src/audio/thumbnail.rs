//! Windows taskbar preview of the current track. DWM asks the window for an
//! iconic bitmap (`WM_DWMSENDICONICTHUMBNAIL`, and its live preview sibling)
//! and gets the latest frame of the cover carousel in `thumbnail_scene`.
//!
//! DWM only pulls: a new frame is shown after the app invalidates the previous
//! one and DWM asks again. So the render thread paints every change into the
//! bitmaps DWM already knows and follows up with `DwmInvalidateIconicBitmaps`;
//! while something animates, that repeats at up to one frame per
//! `FRAME_INTERVAL`.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, LazyLock, OnceLock};
use std::time::{Duration, Instant};

use im::Vector;
use parking_lot::Mutex;
use tokio::sync::watch;
use windows::{
    Win32::Foundation::*,
    Win32::Graphics::Dwm::*,
    Win32::Graphics::Gdi::*,
    Win32::Graphics::Imaging::*,
    Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PW_CLIENTONLY, PrintWindow},
    Win32::System::Com::*,
    Win32::System::Threading::GetCurrentProcessId,
    Win32::UI::Shell::SetWindowSubclass,
    Win32::UI::Shell::*,
    Win32::UI::WindowsAndMessaging::*,
    core::*,
};
use yandex_music::model::track::Track;

use super::thumbnail_motion::StablePlaying;
use super::thumbnail_scene::{Carousel, Frame, MipImage, Slot, change_direction, paint};
use crate::app::AppContext;
use crate::audio::enums::RepeatMode;
use crate::audio::queue::preview_neighbor;
use crate::storage::cache::HttpCache;

const SUBCLASS_ID: usize = 1337;
const WM_APP_REMOTECALL: u32 = WM_APP + 1337;
/// Posted by `taskbar.rs` once it has stored a `taskbar::UiCmd` in its own
/// mailbox; the subclass runs it on the platform thread.
pub const WM_APP_TASKBAR: u32 = WM_APP + 1338;

/// Thumbnail bitmaps DWM asked for, at most one per size.
const MAX_READY_BITMAPS: usize = 4;
/// Upper bound of the carousel's frame rate. DWM asks for frames itself, so it
/// may well show fewer.
const FRAME_INTERVAL: Duration = Duration::from_millis(16);
/// Size the artwork is decoded at: the app already caches its covers as 400x400.
const COVER_PRESET: &str = "400x400";
const COVER_SIZE: u32 = 400;
/// How long a cover that failed to download waits before it is tried again.
const COVER_RETRY_DELAY: Duration = Duration::from_secs(60);
/// How long the render thread may go without a loop iteration (a frame, a
/// decode, a paced wait) before it counts as stalled: dead, panicked, or
/// stuck inside a native decode. Past this the window thread paints the
/// current frame itself on DWM's next pull, so the preview cannot freeze
/// mid-animation on a thread that stopped moving.
const RENDER_STALL_MS: u64 = 300;
thread_local! {
    static WIC_FACTORY: RefCell<Option<IWICImagingFactory>> = const { RefCell::new(None) };
}

static HOOK_HANDLE: AtomicIsize = AtomicIsize::new(0);
/// Whether `hook_proc` managed to subclass the window; read back by `install`.
static SUBCLASSED: AtomicBool = AtomicBool::new(false);
/// Whether a track was ever handed to the carousel. Before that the preview
/// stays DWM's own placeholder instead of an empty frame.
static SHOWN: AtomicBool = AtomicBool::new(false);
/// Set when the window registered a bitmap it did not paint itself, so the
/// render thread gives it its first frame.
static REPINT: AtomicBool = AtomicBool::new(false);
/// The Flutter window, as a raw value: DWM is invalidated from the render
/// thread, where `HWND` (not `Send`) cannot travel.
static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);

/// Render-thread heartbeat: milliseconds from `BEAT_EPOCH` of its last loop
/// iteration. The window thread compares it against the clock to tell a
/// live render loop from a dead or decode-stuck one (see `RENDER_STALL_MS`).
static BEAT_EPOCH: OnceLock<Instant> = OnceLock::new();
static LAST_BEAT_MS: AtomicU64 = AtomicU64::new(0);

fn beat() {
    let epoch = BEAT_EPOCH.get_or_init(Instant::now);
    LAST_BEAT_MS.store(epoch.elapsed().as_millis() as u64, Ordering::Relaxed);
}

fn render_stalled_at(last_beat_ms: u64, now_ms: u64) -> bool {
    now_ms.saturating_sub(last_beat_ms) > RENDER_STALL_MS
}

fn render_stalled() -> bool {
    let Some(epoch) = BEAT_EPOCH.get() else {
        return false;
    };
    render_stalled_at(
        LAST_BEAT_MS.load(Ordering::Relaxed),
        epoch.elapsed().as_millis() as u64,
    )
}

/// Whether a frame must be painted: the scene changed since the last paint,
/// a bitmap was registered unpainted, or an animation just finished. The
/// finished edge matters because finishing bumps no revision: without it the
/// loop, seeing neither change nor animation, sleeps and leaves the last
/// pre-finish frame (up to a frame interval early) on screen forever.
fn frame_dirty(
    revision: u64,
    painted: u64,
    repaint: bool,
    was_animating: bool,
    animating: bool,
) -> bool {
    revision != painted || repaint || (was_animating && !animating)
}

/// Last size (packed `w << 32 | h`, 0 = never asked) DWM requested for the
/// thumbnail. The render thread hands DWM a fresh copy of exactly that size
/// after painting (see `push_to_dwm`): DWM does not reliably re-request after
/// an invalidate — while the flyout is hidden the invalidation can pass
/// unnoticed, and while it is shown with a still mouse DWM may not redraw — so
/// a pull-only design can leave DWM showing its cached copy of an older frame
/// indefinitely.
static LAST_THUMB_SIZE: AtomicU64 = AtomicU64::new(0);
/// Last non-zero client size of the window, so a minimized window (whose client
/// rect is empty) can still be given a window-sized live preview.
static LAST_CLIENT_SIZE: AtomicU64 = AtomicU64::new(0);

fn pack_size(width: u32, height: u32) -> u64 {
    ((width as u64) << 32) | height as u64
}

/// Last visible frame of the window: a minimized window has no surface left to
/// capture, so the live preview shows this instead.
struct WindowSnapshot {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

static LIVE_SNAPSHOT: LazyLock<Mutex<Option<WindowSnapshot>>> = LazyLock::new(|| Mutex::new(None));
static SNAPSHOT_BUSY: AtomicBool = AtomicBool::new(false);
static SNAPSHOT_EPOCH: OnceLock<Instant> = OnceLock::new();
static LAST_SNAPSHOT_MS: AtomicU64 = AtomicU64::new(0);
/// Time of the last live preview request: captures started during Peek are
/// discarded, since a window shown in Peek no longer reflects its normal
/// content.
static LAST_LIVE_REQUEST_MS: AtomicU64 = AtomicU64::new(0);
/// Snapshot refreshes while the flyout is open are throttled to this interval.
const SNAPSHOT_MIN_INTERVAL_MS: u64 = 1000;

fn now_ms() -> u64 {
    SNAPSHOT_EPOCH
        .get_or_init(Instant::now)
        .elapsed()
        .as_millis() as u64
}

/// The carousel, shared by the feeder (tracks, play state), the render thread
/// (decodes, samples) and the window proc (the first frame of a new size).
/// The window's thread only ever `try_lock`s it: see `handle_thumbnail_request`.
static SCENE: LazyLock<Mutex<Carousel>> = LazyLock::new(|| Mutex::new(Carousel::new()));

/// One bitmap per size DWM asked for, holding the latest frame.
static READY: LazyLock<Mutex<Vec<CachedBitmap>>> = LazyLock::new(|| Mutex::new(Vec::new()));

/// A top-down 32-bit premultiplied BGRA DIB in a size DWM asked for. The
/// render thread repaints `bits` in place between two DWM requests.
struct CachedBitmap {
    // Raw GDI handle: HBITMAP is a plain pointer and not Send, while the
    // bitmap lives in a static shared across threads.
    hbitmap: isize,
    width: u32,
    height: u32,
    bits: *mut u8,
}

// SAFETY: a GDI handle and the pointer into the DIB it owns are plain values;
// every access happens under `READY`.
unsafe impl Send for CachedBitmap {}

impl Drop for CachedBitmap {
    fn drop(&mut self) {
        // SAFETY: the handle was created for this value and is released once,
        // while `READY` is held, so no DWM call is reading the bitmap.
        unsafe {
            let _ = DeleteObject(HBITMAP(self.hbitmap as *mut _).into());
        }
    }
}

/// Wires the taskbar preview to the audio stack: installs the window side and
/// starts feeding the carousel. Call once after `AppContext` is built.
pub fn init(ctx: AppContext, shutdown_rx: watch::Receiver<bool>) {
    tokio::spawn(async move {
        // The window side rides the window's own thread (see `hook_proc`), and
        // the cross-thread `SendMessageW` must not park a runtime worker.
        let installed = tokio::task::spawn_blocking(|| {
            let Some(hwnd) = get_flutter_hwnd() else {
                // One shot only: the caller runs after the Flutter window
                // exists, so this means the class lookup failed for good.
                tracing::warn!("thumbnail_window_not_found");
                return false;
            };
            MAIN_HWND.store(hwnd.0 as isize, Ordering::SeqCst);
            install(hwnd)
        })
        .await
        .unwrap_or(false);
        if installed {
            feed(ctx, shutdown_rx).await;
        }
    });
}

pub fn get_flutter_hwnd() -> Option<HWND> {
    let mut target_hwnd = HWND::default();
    // SAFETY: `enum_windows_proc` only writes through the `*mut HWND` we pass in,
    // which stays alive for the duration of the call.
    unsafe {
        let _ = EnumWindows(
            Some(enum_windows_proc),
            LPARAM(&mut target_hwnd as *mut _ as isize),
        );
    }
    (!target_hwnd.0.is_null()).then_some(target_hwnd)
}

unsafe extern "system" fn enum_windows_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: Windows passes a live window handle; `lparam` is the
    // `*mut HWND` handed to `EnumWindows` in `get_flutter_hwnd`.
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == GetCurrentProcessId() {
            let mut class_name = [0u16; 256];
            let len = GetClassNameW(hwnd, &mut class_name);
            if String::from_utf16_lossy(&class_name[..len as usize])
                == "FLUTTER_RUNNER_WIN32_WINDOW"
            {
                let ptr = lparam.0 as *mut HWND;
                *ptr = hwnd;
                return BOOL::from(false);
            }
        }
        BOOL::from(true)
    }
}

/// Turns the window into one that provides its own taskbar preview: DWM asks
/// it for bitmaps and the subclass answers. Returns false when the window
/// could not be subclassed.
fn install(target_hwnd: HWND) -> bool {
    // A re-login re-runs this in the same process; never trust a stale
    // success from a previous session if this round's hook never fires.
    SUBCLASSED.store(false, Ordering::SeqCst);
    // `SetWindowsHookExW` runs `hook_proc` on the target thread's message
    // loop, which is where the DWM attributes and the subclass must be set.
    // SAFETY: `target_hwnd` comes from `get_flutter_hwnd` and is a live window.
    let thread_id = unsafe { GetWindowThreadProcessId(target_hwnd, None) };
    if thread_id == 0 {
        return false;
    }
    // SAFETY: no DLL module is passed (`None`), so the hook lives in this
    // process and is removed before the module unloads.
    let hook = match unsafe { SetWindowsHookExW(WH_CALLWNDPROC, Some(hook_proc), None, thread_id) }
    {
        Ok(hook) => hook,
        Err(e) => {
            tracing::warn!(?e, "thumbnail_hook_install_failed");
            return false;
        }
    };
    // SAFETY: `hook` is the live hook handle just installed and `target_hwnd`
    // is a live window; `SendMessageW` blocks until the target thread runs
    // `hook_proc`, which installs the DWM attributes on that thread.
    unsafe {
        HOOK_HANDLE.store(hook.0 as isize, Ordering::Relaxed);
        let _ = SendMessageW(
            target_hwnd,
            WM_APP_REMOTECALL,
            Some(WPARAM(0)),
            Some(LPARAM(0)),
        );
    }
    SUBCLASSED.load(Ordering::SeqCst)
}

unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: with `code >= 0` the hook is documented to receive a valid
    // `CWPSTRUCT` in `lparam`. The hook unhooks itself before this module
    // could be unloaded.
    unsafe {
        if code >= 0 {
            let msg = &*(lparam.0 as *const CWPSTRUCT);
            if msg.message == WM_APP_REMOTECALL {
                let hwnd = msg.hwnd;
                let force_iconic = BOOL::from(true);
                let attr_ptr = &raw const force_iconic as *const _;

                let _ = DwmSetWindowAttribute(hwnd, DWMWA_FORCE_ICONIC_REPRESENTATION, attr_ptr, 4);
                let _ = DwmSetWindowAttribute(hwnd, DWMWA_HAS_ICONIC_BITMAP, attr_ptr, 4);
                // The app UI is always dark; without dark mode the Aero Peek
                // transition backdrop follows the light system theme and
                // flashes white before the live preview bitmap arrives.
                let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, attr_ptr, 4);
                remember_client_size(hwnd);
                let subclassed =
                    SetWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID, 0).as_bool();
                if !subclassed {
                    tracing::warn!("thumbnail_subclass_failed");
                }
                SUBCLASSED.store(subclassed, Ordering::SeqCst);

                let hook = HOOK_HANDLE.swap(0, Ordering::Relaxed);
                if hook != 0 {
                    let _ = UnhookWindowsHookEx(HHOOK(hook as *mut _));
                }
            }
        }
        CallNextHookEx(None, code, wparam, lparam)
    }
}

unsafe extern "system" fn subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    // SAFETY: Windows calls the subclass with a live window handle and the
    // message parameters for `msg`; unwritten messages fall through to
    // `DefSubclassProc`.
    unsafe {
        if msg == WM_DWMSENDICONICLIVEPREVIEWBITMAP {
            return handle_live_preview_request(hwnd);
        }
        if msg == WM_DWMSENDICONICTHUMBNAIL {
            return match thumbnail_request_size(lparam) {
                Some((tw, th)) => {
                    // Hovering the taskbar icon asks for the thumbnail before
                    // the pointer reaches it and Peek starts: refresh the
                    // window snapshot now so the live preview answers at once.
                    schedule_snapshot(hwnd, false);
                    handle_thumbnail_request(hwnd, tw, th)
                }
                None => DefSubclassProc(hwnd, msg, wparam, lparam),
            };
        }
        if msg == WM_SIZE {
            let lp = lparam.0 as u32;
            let (w, h) = (lp & 0xFFFF, lp >> 16);
            if wparam.0 as u32 != SIZE_MINIMIZED && w > 0 && h > 0 {
                LAST_CLIENT_SIZE.store(pack_size(w, h), Ordering::Relaxed);
            }
        } else if msg == WM_ACTIVATE && (wparam.0 as u32 & 0xFFFF) == WA_INACTIVE {
            schedule_snapshot(hwnd, true);
        } else if msg == WM_SYSCOMMAND
            && (wparam.0 as u32 & 0xFFF0) == SC_MINIMIZE
            && !IsIconic(hwnd).as_bool()
        {
            // Capture while the window still has content: a minimized window
            // cannot be captured, and the live preview needs its last frame.
            let _ = refresh_snapshot(hwnd);
        }
        if super::taskbar::handle_window_message(hwnd, msg, wparam, lparam) {
            LRESULT(0)
        } else {
            DefSubclassProc(hwnd, msg, wparam, lparam)
        }
    }
}

/// Thumbnail size DWM asked for, clamped. DWM scales whatever it gets to the
/// requested box.
fn thumbnail_request_size(lparam: LPARAM) -> Option<(u32, u32)> {
    // Documented packing: width in HIWORD, height in LOWORD.
    let lp = lparam.0 as u32;
    let (w, h) = (lp >> 16, lp & 0xFFFF);
    if w == 0 || h == 0 {
        return None;
    }
    let k = 512.0 / w.max(h) as f32;
    if k >= 1.0 {
        return Some((w, h));
    }
    Some((
        ((w as f32 * k) as u32).max(1),
        ((h as f32 * k) as u32).max(1),
    ))
}

/// Answer a DWM request for the carousel thumbnail.
///
/// Steady state the render thread has already painted this size, so this only
/// hands DWM the bitmap. The first request for a size paints it right here so
/// the thumbnail is there the moment it appears.
///
/// This runs on the window's own thread, so it never waits: both locks are
/// only tried. The feeder and the render thread own the carousel, and one of
/// them holding it at this instant has to cost a frame, not the window. DWM
/// then keeps what it has and asks again after the next `invalidate`.
fn handle_thumbnail_request(hwnd: HWND, tw: u32, th: u32) -> LRESULT {
    LAST_THUMB_SIZE.store(pack_size(tw, th), Ordering::Relaxed);
    tracing::debug!(tw, th, "thumbnail_request");
    let Some(mut ready) = READY.try_lock() else {
        tracing::debug!("thumbnail_request_ready_locked");
        return LRESULT(0);
    };
    // Held across the DWM call: the render thread repaints these DIBs in
    // place and must not touch one while DWM reads it. Dropping an evicted
    // bitmap under the same lock keeps its `DeleteObject` behind any call
    // that still names it.
    if let Some(bitmap) = ready
        .iter_mut()
        .find(|bitmap| bitmap.width == tw && bitmap.height == th)
    {
        // Rescue path: a render thread that panicked or is stuck in a
        // native decode stops painting, and this cached frame would freeze
        // mid-animation forever. Its heartbeat going stale is the tell, so
        // while the scene animates, paint the current frame right here —
        // the same bounded work the first-request path below already does.
        if render_stalled()
            && let Some(mut scene) = SCENE.try_lock()
        {
            let now = Instant::now();
            if scene.is_animating(now) {
                scene.tidy(now);
                repaint(bitmap, &scene.sample(now));
            }
        }
        return show(hwnd, bitmap);
    }

    let Some(mut bitmap) = create_bitmap(tw, th) else {
        // Without a bitmap DWM keeps showing its default loading glass and
        // re-requests later; returning 0 is the documented behavior.
        return LRESULT(0);
    };
    let painted = match SCENE.try_lock() {
        Some(mut scene) => {
            let now = Instant::now();
            scene.tidy(now);
            repaint(&mut bitmap, &scene.sample(now));
            true
        }
        None => false,
    };
    let result = if painted {
        show(hwnd, &bitmap)
    } else {
        LRESULT(0)
    };
    // The size is known from here on: the render thread repaints this bitmap
    // and makes DWM ask again whenever the carousel changes.
    if ready.len() >= MAX_READY_BITMAPS {
        ready.remove(0);
    }
    ready.push(bitmap);
    drop(ready);
    if !painted {
        REPINT.store(true, Ordering::SeqCst);
        wake_render();
    }
    result
}

/// Remembers the window's current client size when it is not minimized.
///
/// # Safety
/// `hwnd` must be a live window of this process.
unsafe fn remember_client_size(hwnd: HWND) {
    // SAFETY: inherited from the caller; `rc` is written by GetClientRect.
    unsafe {
        let mut rc = RECT::default();
        if GetClientRect(hwnd, &mut rc).is_ok() {
            let w = u32::try_from(rc.right - rc.left).unwrap_or(0);
            let h = u32::try_from(rc.bottom - rc.top).unwrap_or(0);
            if w > 0 && h > 0 {
                LAST_CLIENT_SIZE.store(pack_size(w, h), Ordering::Relaxed);
            }
        }
    }
}

fn last_client_size() -> Option<(u32, u32)> {
    let packed = LAST_CLIENT_SIZE.load(Ordering::Relaxed);
    (packed != 0).then_some(((packed >> 32) as u32, packed as u32))
}

/// Captures the window's client area into a 32-bit DIB. `PW_RENDERFULLCONTENT`
/// reads DWM's surface, so it also gets GPU-rendered Flutter content.
///
/// # Safety
/// `hwnd` must be a live window of this process, called while that window is
/// not minimized.
unsafe fn capture_client(hwnd: HWND, width: u32, height: u32) -> Option<CachedBitmap> {
    let bitmap = create_bitmap(width, height)?;
    // SAFETY: `bitmap` is a DIB of `width * height` 32-bit pixels; the memory
    // DC only selects it for the duration of `PrintWindow`.
    unsafe {
        let hdc = CreateCompatibleDC(None);
        if hdc.is_invalid() {
            return None;
        }
        let old = SelectObject(hdc, HGDIOBJ(bitmap.hbitmap as *mut _));
        let ok = PrintWindow(
            hwnd,
            hdc,
            PRINT_WINDOW_FLAGS(PW_CLIENTONLY.0 | PW_RENDERFULLCONTENT),
        );
        SelectObject(hdc, old);
        let _ = DeleteDC(hdc);
        if !ok.as_bool() {
            return None;
        }
        let len = width as usize * height as usize * 4;
        let pixels = std::slice::from_raw_parts_mut(bitmap.bits, len);
        // GDI leaves the alpha byte untouched; DWM wants opaque pixels.
        for px in pixels.as_chunks_mut::<4>().0 {
            px[3] = 0xFF;
        }
        // A failed capture comes back one flat color (black or white); do not
        // replace a good snapshot with it, and let DWM ask again instead.
        let px = pixels.as_chunks::<4>().0;
        let first = px.first()?;
        if px.iter().all(|p| p[0..3] == first[0..3]) {
            return None;
        }
    }
    Some(bitmap)
}

/// Captures the window's current pixels along with a DIB holding them.
///
/// # Safety
/// `hwnd` must be a live, non-minimized window of this process.
unsafe fn capture_snapshot(hwnd: HWND) -> Option<(CachedBitmap, u32, u32, Vec<u8>)> {
    let (w, h) = last_client_size()?;
    // SAFETY: `hwnd` is live and non-minimized as required by `capture_client`.
    let bitmap = unsafe { capture_client(hwnd, w, h) }?;
    let len = w as usize * h as usize * 4;
    // SAFETY: `bitmap.bits` addresses exactly `len` bytes of its DIB.
    let pixels = unsafe { std::slice::from_raw_parts(bitmap.bits, len) }.to_vec();
    Some((bitmap, w, h, pixels))
}

fn store_snapshot(width: u32, height: u32, pixels: Vec<u8>) {
    *LIVE_SNAPSHOT.lock() = Some(WindowSnapshot {
        width,
        height,
        pixels,
    });
    LAST_SNAPSHOT_MS.store(now_ms(), Ordering::Relaxed);
}

/// Captures the visible window and remembers it for minimized previews and
/// instant live preview answers.
///
/// # Safety
/// `hwnd` must be a live, non-minimized window of this process.
unsafe fn refresh_snapshot(hwnd: HWND) -> Option<CachedBitmap> {
    // SAFETY: inherited from the caller.
    let (bitmap, w, h, pixels) = unsafe { capture_snapshot(hwnd) }?;
    store_snapshot(w, h, pixels);
    Some(bitmap)
}

/// Refreshes the snapshot off the window thread so a DWM request never waits
/// for `PrintWindow`.
///
/// # Safety
/// `hwnd` must be a live window of this process.
unsafe fn schedule_snapshot(hwnd: HWND, force: bool) {
    let now = now_ms();
    let last = LAST_SNAPSHOT_MS.load(Ordering::Relaxed);
    if !force && last != 0 && now.saturating_sub(last) < SNAPSHOT_MIN_INTERVAL_MS {
        return;
    }
    if SNAPSHOT_BUSY.swap(true, Ordering::AcqRel) {
        return;
    }
    let raw = hwnd.0 as isize;
    let spawned = std::thread::Builder::new()
        .name("thumbnail-snapshot".into())
        .spawn(move || {
            let hwnd = HWND(raw as *mut _);
            let stamp = LAST_LIVE_REQUEST_MS.load(Ordering::Relaxed);
            // SAFETY: `hwnd` is our live Flutter window; the worker only
            // captures it while visible and stores a pixel copy.
            unsafe {
                if IsWindow(Some(hwnd)).as_bool()
                    && !IsIconic(hwnd).as_bool()
                    && let Some((_bitmap, w, h, pixels)) = capture_snapshot(hwnd)
                    && LAST_LIVE_REQUEST_MS.load(Ordering::Relaxed) == stamp
                {
                    store_snapshot(w, h, pixels);
                }
            }
            SNAPSHOT_BUSY.store(false, Ordering::Release);
        });
    if spawned.is_err() {
        SNAPSHOT_BUSY.store(false, Ordering::Release);
    }
}

fn snapshot_bitmap() -> Option<CachedBitmap> {
    let snapshot = LIVE_SNAPSHOT.lock();
    let snapshot = snapshot.as_ref()?;
    let bitmap = create_bitmap(snapshot.width, snapshot.height)?;
    let len = snapshot.pixels.len();
    // SAFETY: `bitmap.bits` addresses exactly `len` bytes for its DIB, and the
    // snapshot pixels were copied from a DIB of the same size.
    unsafe {
        std::ptr::copy_nonoverlapping(snapshot.pixels.as_ptr(), bitmap.bits, len);
    }
    Some(bitmap)
}

/// Answer DWM's live preview (Peek) request with the actual app window instead
/// of the carousel. DWM shows a blank placeholder if the answer is late, so
/// the cached snapshot is returned at once and not replaced mid-Peek; only
/// if none exists yet is the first one taken synchronously.
fn handle_live_preview_request(hwnd: HWND) -> LRESULT {
    LAST_LIVE_REQUEST_MS.store(now_ms(), Ordering::Relaxed);
    // SAFETY: DWM sends this on the live window's owning thread; `IsIconic`
    // and the capture helpers only touch this live window.
    let minimized = unsafe { IsIconic(hwnd).as_bool() };
    let bitmap = match snapshot_bitmap() {
        Some(bitmap) => bitmap,
        None if !minimized => {
            // SAFETY: this DWM request carries the visible live window; the
            // window's thread is the caller.
            let captured = unsafe {
                remember_client_size(hwnd);
                refresh_snapshot(hwnd)
            };
            let Some(bitmap) = captured else {
                tracing::debug!(minimized, "thumbnail_live_preview_unavailable");
                return LRESULT(0);
            };
            bitmap
        }
        None => {
            tracing::debug!(minimized, "thumbnail_live_preview_unavailable");
            return LRESULT(0);
        }
    };
    tracing::debug!(
        minimized,
        width = bitmap.width,
        height = bitmap.height,
        "thumbnail_live_preview"
    );
    set_iconic_bitmap(hwnd, WM_DWMSENDICONICLIVEPREVIEWBITMAP, &bitmap)
}

/// Hands DWM a painted thumbnail, unless nothing was ever on screen: until the
/// first track DWM keeps its own placeholder, as it always did.
fn show(hwnd: HWND, bitmap: &CachedBitmap) -> LRESULT {
    if SHOWN.load(Ordering::SeqCst) {
        set_iconic_bitmap(hwnd, WM_DWMSENDICONICTHUMBNAIL, bitmap)
    } else {
        LRESULT(0)
    }
}

fn set_iconic_bitmap(hwnd: HWND, msg: u32, bitmap: &CachedBitmap) -> LRESULT {
    // SAFETY: `hwnd` is the live Flutter window (from a DWM request or
    // `MAIN_HWND`), and `bitmap` is not being written while DWM reads it
    // (`READY` is locked across thumbnail calls; live preview bitmaps are
    // local to the window thread). DWM copies the bitmap, so it stays valid
    // after the call returns.
    unsafe {
        let hbitmap = HBITMAP(bitmap.hbitmap as *mut _);
        let result = if msg == WM_DWMSENDICONICTHUMBNAIL {
            DwmSetIconicThumbnail(hwnd, hbitmap, 0)
        } else {
            DwmSetIconicLivePreviewBitmap(hwnd, hbitmap, None, 0)
        };
        if let Err(e) = result {
            tracing::warn!(
                ?e,
                live = msg != WM_DWMSENDICONICTHUMBNAIL,
                "thumbnail_set_iconic_failed"
            );
        }
    }
    LRESULT(0)
}

/// Hands DWM a freshly painted bitmap without waiting for it to pull: if
/// this size is the one DWM last asked for, set it proactively so DWM's
/// cached copy moves with the carousel even between its own redraws. Caller
/// holds `READY`, as `set_iconic_bitmap` requires.
fn push_to_dwm(bitmap: &CachedBitmap, width: u32, height: u32) {
    if !SHOWN.load(Ordering::SeqCst) {
        return;
    }
    let raw = MAIN_HWND.load(Ordering::Relaxed);
    if raw == 0 {
        return;
    }
    if LAST_THUMB_SIZE.load(Ordering::Relaxed) == pack_size(width, height) {
        let hwnd = HWND(raw as *mut _);
        set_iconic_bitmap(hwnd, WM_DWMSENDICONICTHUMBNAIL, bitmap);
    }
}

/// A zeroed top-down 32-bit DIB, the format `DwmSetIconicThumbnail` takes.
fn create_bitmap(width: u32, height: u32) -> Option<CachedBitmap> {
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: 0,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: plain GDI calls. `bmi` describes `width * height` 32-bit
    // pixels, which is the block `bits` then points into; the DC is released
    // right after the section is created.
    unsafe {
        let hdc = GetDC(None);
        if hdc.is_invalid() {
            return None;
        }
        let mut bits = std::ptr::null_mut();
        let hbitmap = CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0);
        ReleaseDC(None, hdc);
        let hbitmap = match hbitmap {
            Ok(hbitmap) => hbitmap,
            Err(_) => return None,
        };
        if bits.is_null() {
            let _ = DeleteObject(hbitmap.into());
            return None;
        }
        Some(CachedBitmap {
            hbitmap: hbitmap.0 as isize,
            width,
            height,
            bits: bits.cast(),
        })
    }
}

/// Paints `frame` over whatever the bitmap showed.
fn repaint(bitmap: &mut CachedBitmap, frame: &Frame) {
    let len = (bitmap.width as usize * bitmap.height as usize) * 4;
    // SAFETY: `bits` addresses the DIB section created for exactly this many
    // bytes; it stays mapped until `Drop` deletes the bitmap.
    let pixels = unsafe { std::slice::from_raw_parts_mut(bitmap.bits, len) };
    paint(frame, bitmap.width, bitmap.height, pixels);
}

/// Paints every change and every animation frame into the bitmaps DWM knows,
/// then makes DWM ask for them again.
///
/// Each lock is held for a single step and released before the next one: the
/// carousel and the bitmaps are never held across a decode or a wait, since
/// the window's thread comes for both between them.
fn render_loop(wake: Receiver<()>) {
    ensure_com();
    // Revision of the state the bitmaps were last painted from.
    let mut painted: u64 = 0;
    let mut last_frame: Option<Instant> = None;
    // Reused frame buffer, painted outside `READY` (see below).
    let mut scratch: Vec<u8> = Vec::new();
    let mut was_animating = false;

    loop {
        beat();
        let (revision, animating) = {
            let scene = SCENE.lock();
            (scene.revision(), scene.is_animating(Instant::now()))
        };
        let asked = !READY.lock().is_empty();
        if !asked {
            // DWM never asked for a bitmap: there is nothing to repaint or
            // invalidate. Decode queued artwork meanwhile, so it is ready
            // when DWM does ask; decoding never delays a due frame (below).
            painted = revision;
            last_frame = None;
            decode_pending();
            wake.recv().ok();
            continue;
        }
        // An animation is paced, a change is not: it goes out on the next
        // loop, at worst one frame later if one is already due.
        let now = Instant::now();
        let due = last_frame.map_or(now, |at| at + FRAME_INTERVAL);
        // A bitmap the window registered without painting it still shows its
        // blank first frame.
        let dirty = frame_dirty(
            revision,
            painted,
            REPINT.swap(false, Ordering::SeqCst),
            was_animating,
            animating,
        );
        was_animating = animating;
        let wait = match (animating, dirty) {
            (true, _) => Some(due),
            (false, true) => Some(now),
            (false, false) => None,
        };
        match wait {
            None => {
                // A cover that finished downloading while idle gets decoded
                // here; if that changed the scene, loop round to paint it
                // instead of blocking on a wake that already fired.
                decode_pending();
                if SCENE.lock().revision() != revision {
                    continue;
                }
                if wake.recv().is_err() {
                    return;
                }
                continue;
            }
            Some(at) if at > now => {
                // The pacing gap is idle time: spend it decoding.
                decode_pending();
                if wake.recv_timeout(at.saturating_duration_since(Instant::now()))
                    == Err(RecvTimeoutError::Disconnected)
                {
                    return;
                }
                continue;
            }
            Some(_) => {}
        }

        let frame_start = Instant::now();
        let (revision, frame) = {
            let mut scene = SCENE.lock();
            let now = Instant::now();
            scene.tidy(now);
            // Revision first: a change landing after this is still unpainted
            // for the next loop, however it raced with the sampling.
            (scene.revision(), scene.sample(now))
        };
        // Paint outside `READY`: holding it across a repaint makes the window
        // thread's `try_lock` miss on nearly every frame while animating
        // (back-to-back repaints leave it no gap), so DWM keeps the first
        // frame it got. Only the copy into each DIB needs the lock.
        let sizes: Vec<(u32, u32)> = READY
            .lock()
            .iter()
            .map(|bitmap| (bitmap.width, bitmap.height))
            .collect();
        for (width, height) in &sizes {
            let len = *width as usize * *height as usize * 4;
            scratch.resize(len, 0);
            paint(&frame, *width, *height, &mut scratch);
            let mut ready = READY.lock();
            if let Some(bitmap) = ready
                .iter_mut()
                .find(|bitmap| bitmap.width == *width && bitmap.height == *height)
            {
                // SAFETY: `bits` addresses the DIB created for exactly `len`
                // bytes, as in `repaint`.
                let pixels = unsafe { std::slice::from_raw_parts_mut(bitmap.bits, len) };
                pixels.copy_from_slice(&scratch[..len]);
                push_to_dwm(bitmap, *width, *height);
            }
        }
        tracing::debug!(revision, animating, "thumbnail_painted");
        invalidate();
        painted = revision;
        // Pace from the frame's start, not its end: the period stays at the
        // frame interval instead of interval-plus-paint-time, which judders
        // whenever the paint time varies.
        last_frame = Some(frame_start);
        // Decode after painting: a slow cover delays the next frame, never
        // this one.
        decode_pending();
    }
}

/// Decodes the artwork the feeder queued. WIC decode of a JPEG cover takes
/// tens of milliseconds; doing it on the platform thread used to stall DWM's
/// iconic-bitmap requests (the "loading" glass in the preview).
fn decode_pending() {
    Carousel::decode_pending(&SCENE, Instant::now(), |key, bytes| {
        decode_cover(bytes).or_else(|| {
            tracing::warn!(url = %key, "thumbnail_cover_decode_failed");
            None
        })
    });
}

/// Decodes artwork to a `COVER_SIZE` mip chain in premultiplied BGRA.
fn decode_cover(bytes: &[u8]) -> Option<MipImage> {
    // SAFETY: plain COM calls on objects created here, on the thread that ran
    // `ensure_com`. `pixels` is sized for `COVER_SIZE` rows of `stride` bytes
    // and only written by `CopyPixels` with that same stride.
    unsafe {
        let factory = wic_factory()?;
        let stream = SHCreateMemStream(Some(bytes))?;
        let decoder = factory
            .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;

        let scaler = factory.CreateBitmapScaler().ok()?;
        scaler
            .Initialize(
                &frame,
                COVER_SIZE,
                COVER_SIZE,
                WICBitmapInterpolationModeFant,
            )
            .ok()?;

        let converter = factory.CreateFormatConverter().ok()?;
        converter
            .Initialize(
                &scaler,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
            .ok()?;

        let stride = COVER_SIZE * 4;
        let mut pixels = vec![0u8; stride as usize * COVER_SIZE as usize];
        converter
            .CopyPixels(
                &WICRect {
                    X: 0,
                    Y: 0,
                    Width: COVER_SIZE as i32,
                    Height: COVER_SIZE as i32,
                },
                stride,
                &mut pixels,
            )
            .ok()?;
        MipImage::from_premultiplied_bgra(COVER_SIZE, COVER_SIZE, pixels)
    }
}

fn wic_factory() -> Option<IWICImagingFactory> {
    // Cached per thread because COM objects are apartment-bound; the render
    // thread is the only one decoding.
    WIC_FACTORY.with(|factory| {
        if factory.borrow().is_none() {
            // SAFETY: plain COM call that hands back a new object.
            *factory.borrow_mut() = unsafe {
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()
            };
        }
        factory.borrow().clone()
    })
}

fn ensure_com() {
    // CoInitializeEx is per-thread. WIC objects are free-threaded, so MTA is
    // enough for the render thread. Skipping CoUninitialize is intentional:
    // the thread lives as long as the process.
    // SAFETY: `CoInitializeEx` on an already-initialized thread just returns a
    // mode error, which is expected here and ignored.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED | COINIT_DISABLE_OLE1DDE);
    }
}

/// Sender of the render thread's wake channel, if a thread is (believed)
/// running. Serializes respawns: `wake_render` holds it across send+spawn.
static RENDER_TX: LazyLock<Mutex<Option<std::sync::mpsc::Sender<()>>>> =
    LazyLock::new(|| Mutex::new(None));

/// Wakes the render thread for a change outside its own frame clock,
/// starting it on first use — and restarting it when the previous thread
/// is gone (panicked or exited: its receiver was dropped, so the send
/// fails). A thread stuck in a native decode still accepts sends; the
/// window thread's heartbeat rescue covers that case instead.
fn wake_render() {
    let mut slot = RENDER_TX.lock();
    if let Some(tx) = slot.as_ref()
        && tx.send(()).is_ok()
    {
        return;
    }
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    match std::thread::Builder::new()
        .name("thumbnail-render".into())
        .spawn(move || render_loop(rx))
    {
        Ok(_) => {
            let _ = tx.send(());
            *slot = Some(tx);
        }
        Err(e) => {
            // Without the thread DWM still gets first frames and the
            // heartbeat rescue paints animating ones on its pulls.
            tracing::warn!(?e, "thumbnail_render_spawn_failed");
            *slot = None;
        }
    }
}

/// Tells DWM the bitmaps it has are out of date, so it asks again.
fn invalidate() {
    let raw = MAIN_HWND.load(Ordering::Relaxed);
    if raw == 0 {
        return;
    }
    let hwnd = HWND(raw as *mut _);
    // SAFETY: `raw` was captured from the live Flutter window; the call is
    // documented to accept a stale handle and return an error instead.
    if let Err(e) = unsafe { DwmInvalidateIconicBitmaps(hwnd) } {
        tracing::warn!(?e, "thumbnail_invalidate_failed");
    }
}

/// Follows the audio signals and keeps the carousel in step with playback.
async fn feed(ctx: AppContext, mut shutdown_rx: watch::Receiver<bool>) {
    let mut changed_rx = ctx.audio.signals.changed_rx.clone();
    let mut feed = Feed::default();
    feed.evaluate(&ctx);

    loop {
        tokio::select! {
            res = changed_rx.changed() => {
                if res.is_err() {
                    break;
                }
            }
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    break;
                }
            }
            // A pause that was only being waited out becomes visible now, and
            // a failed cover leaves its retry cooldown.
            _ = until(feed.wake_deadline()) => {}
        }
        feed.evaluate(&ctx);
    }
    // Shutdown (logout): take the last session's covers off the taskbar
    // preview instead of leaving them for DWM to show until the next login.
    SCENE.lock().clear();
    SHOWN.store(false, Ordering::SeqCst);
    wake_render();
    invalidate();
}

/// Resolves at `deadline`, or never without one.
async fn until(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline.into()).await,
        None => std::future::pending().await,
    }
}

/// What the feeder remembers between two signal changes.
#[derive(Default)]
struct Feed {
    stable: StablePlaying,
    /// Covers last handed to the carousel: previous, current, next.
    shown: Option<[Option<Slot>; 3]>,
    /// The current track as of the previous change of it.
    reported: Option<String>,
    /// Artwork being downloaded, shared with the tasks downloading it.
    loading: Arc<Mutex<HashSet<String>>>,
    /// When artwork last failed to download, so a dead URL is not retried on
    /// every signal but a dropped connection is not final either.
    failed: Arc<Mutex<HashMap<String, Instant>>>,
}

impl Feed {
    fn evaluate(&mut self, ctx: &AppContext) {
        let signals = &ctx.audio.signals;
        let now = Instant::now();

        let requested = signals.pause_requested.load(Ordering::SeqCst);
        // `update` first: with playback already resumed it clears the pending
        // deadline itself, so `expire` cannot fire a stale pause over it.
        let playing = self
            .stable
            .update(signals.is_playing.get(), requested, now)
            .or_else(|| self.stable.expire(now));
        if let Some(playing) = playing {
            SCENE.lock().set_playing(playing, now);
            wake_render();
        }

        let queue = signals.queue.get();
        let current = signals
            .current_track
            .with(|track| track.as_ref().map(Slot::from_track));
        let repeat = signals.repeat_mode.get();
        let (_, prev, next) =
            neighbours(&queue, current.as_ref(), signals.queue_index.get(), repeat);
        let shown = [prev, current, next];
        if self.shown.as_ref() != Some(&shown) {
            let current = shown[1].as_ref().map(|slot| slot.track_id.as_str());
            let reported = self.reported.as_deref();
            let direction = match current {
                Some(current) if Some(current) != reported => {
                    let ids: Vec<&str> = queue.iter().map(|track| track.id.as_str()).collect();
                    change_direction(&ids, reported, current)
                }
                _ => 0,
            };
            // No current track, no iconic bitmap: DWM falls back to its
            // default window preview instead of a faded-out transparent one.
            SHOWN.store(shown[1].is_some(), Ordering::SeqCst);
            tracing::debug!(
                track = ?shown[1].as_ref().map(|slot| slot.track_id.as_str()),
                direction,
                "thumbnail_tracks"
            );
            SCENE.lock().set_tracks(
                shown[0].clone(),
                shown[1].clone(),
                shown[2].clone(),
                direction,
                now,
            );
            wake_render();
            if current != reported {
                self.reported = current.map(str::to_owned);
            }
            self.shown = Some(shown);
        }
        self.load_covers(ctx);
    }

    /// Makes sure every cover on screen is decoded or on its way. A neighbour
    /// the app never showed is downloaded for it, the way the full player
    /// pre-warms the covers it can swipe to.
    fn load_covers(&mut self, ctx: &AppContext) {
        let cache = Arc::clone(&ctx.core.http_cache);
        let scene = SCENE.lock();
        let mut loading = self.loading.lock();
        let failed = self.failed.lock();
        for slot in self.shown.iter().flatten().flatten() {
            let Some(key) = &slot.cover else {
                continue;
            };
            let cooling_down = failed
                .get(key)
                .is_some_and(|failed| failed.elapsed() < COVER_RETRY_DELAY);
            if scene.has_cover(key)
                || scene.cover_failed(key, Instant::now(), COVER_RETRY_DELAY)
                || cooling_down
                || !loading.insert(key.clone())
            {
                continue;
            }
            tokio::spawn(download(
                Arc::clone(&cache),
                Arc::clone(&self.loading),
                Arc::clone(&self.failed),
                key.clone(),
            ));
        }
    }

    /// When the oldest failed cover still on screen leaves its retry
    /// cooldown, unless it is already being downloaded again. Without this
    /// wakeup a failed cover is only retried on the next signal change, which
    /// steady playback (progress ticks do not count) may not produce.
    fn retry_deadline(&self) -> Option<Instant> {
        // SCENE first, matching `load_covers`' lock order (SCENE -> loading
        // -> failed), and snapshot its decode failures before taking the
        // other two. A decode-failed cover becomes retryable at the same
        // cooldown as a download-failed one, so it needs a wakeup too.
        let scene_failed: Vec<(String, Instant)> = {
            let scene = SCENE.lock();
            self.shown
                .iter()
                .flatten()
                .flatten()
                .filter_map(|slot| slot.cover.as_ref())
                .filter_map(|key| scene.failed_at(key).map(|at| (key.clone(), at)))
                .collect()
        };
        let loading = self.loading.lock();
        let failed = self.failed.lock();
        let from_downloads = self
            .shown
            .iter()
            .flatten()
            .flatten()
            .filter_map(|slot| slot.cover.as_ref())
            .filter(|key| !loading.contains(*key))
            .filter_map(|key| failed.get(key))
            .map(|failed_at| *failed_at + COVER_RETRY_DELAY);
        let from_decodes = scene_failed
            .into_iter()
            .filter(|(key, _)| !loading.contains(key))
            .map(|(_, failed_at)| failed_at + COVER_RETRY_DELAY);
        from_downloads.chain(from_decodes).min()
    }

    /// The next instant at which waiting alone changes what is shown: a
    /// pending pause becoming visible, or a failed cover becoming retryable.
    fn wake_deadline(&self) -> Option<Instant> {
        self.stable
            .deadline()
            .into_iter()
            .chain(self.retry_deadline())
            .min()
    }
}

/// Brings one cover into the scene: from the HTTP cache when it is there
/// already, downloaded into it otherwise.
async fn download(
    cache: Arc<HttpCache>,
    loading: Arc<Mutex<HashSet<String>>>,
    failed: Arc<Mutex<HashMap<String, Instant>>>,
    key: String,
) {
    let bytes = match cache.get_file(&key).await {
        Ok(path) => tokio::fs::read(path).await.ok(),
        Err(error) => {
            tracing::debug!(error = %error, url = %key, "thumbnail_cover_unavailable");
            None
        }
    };
    match bytes {
        Some(bytes) => {
            failed.lock().remove(&key);
            SCENE.lock().queue_cover(&key, bytes);
            wake_render();
        }
        None => {
            failed.lock().insert(key.clone(), Instant::now());
        }
    }
    loading.lock().remove(&key);
}

/// The previous and next track around `current`, by the policy the app's
/// cover hints use. Returns the queue index of `current` with them.
fn neighbours(
    queue: &Vector<Track>,
    current: Option<&Slot>,
    signalled: usize,
    repeat: RepeatMode,
) -> (usize, Option<Slot>, Option<Slot>) {
    let count = queue.len();
    if count == 0 {
        return (signalled, None, None);
    }
    // The queue actor bumps `queue_index` just before playback publishes the
    // next track, so the signalled index can name a neighbour of the track
    // that plays. Anchor on the playing track instead: the occurrence of its
    // id nearest the signalled index (the actor is at most a step ahead),
    // which also picks the right copy when one track sits in the queue twice.
    let index = match current {
        Some(current) => queue
            .iter()
            .enumerate()
            .filter(|(_, track)| track.id == current.track_id)
            .min_by_key(|(position, _)| position.abs_diff(signalled))
            .map_or(signalled, |(position, _)| position),
        None => signalled,
    };
    let pick = |forward: bool| {
        preview_neighbor(count, index, repeat, forward)
            .and_then(|i| queue.get(i))
            .map(Slot::from_track)
            // Repeat-one replays the same track: there is no other cover to show.
            .filter(|slot| Some(&slot.track_id) != current.map(|c| &c.track_id))
    };
    (index, pick(false), pick(true))
}

impl Slot {
    fn from_track(track: &Track) -> Self {
        Self {
            track_id: track.id.clone(),
            cover: crate::model::cover_ref(track, COVER_PRESET),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::track::test_track;

    /// A 1x1 24-bit BMP: the smallest thing WIC decodes.
    fn tiny_bmp() -> Vec<u8> {
        let mut bmp = vec![b'B', b'M'];
        bmp.extend_from_slice(&58u32.to_le_bytes()); // file size
        bmp.extend_from_slice(&[0; 4]); // reserved
        bmp.extend_from_slice(&54u32.to_le_bytes()); // first pixel row
        bmp.extend_from_slice(&40u32.to_le_bytes()); // info header size
        bmp.extend_from_slice(&1i32.to_le_bytes()); // width
        bmp.extend_from_slice(&1i32.to_le_bytes()); // height
        bmp.extend_from_slice(&1u16.to_le_bytes()); // planes
        bmp.extend_from_slice(&24u16.to_le_bytes()); // bits per pixel
        bmp.extend_from_slice(&[0; 24]); // the rest of the header
        bmp.extend_from_slice(&[0, 0, 255, 0]); // one red pixel, the row padded
        bmp
    }

    #[test]
    fn decoding_a_cover_gives_the_carousel_back() {
        // The decode step runs on a thread of its own, as it does for real.
        // It must come back and leave the carousel free: stuck on it, it
        // would hold the one lock the window's thread asks for.
        SCENE.lock().queue_cover("test://cover", tiny_bmp());
        let (done, finished) = std::sync::mpsc::channel::<()>();
        std::thread::spawn(move || {
            ensure_com();
            decode_pending();
            let _ = done.send(());
        });
        finished
            .recv_timeout(Duration::from_secs(60))
            .expect("decode_pending did not return: it is stuck on the carousel");
        let mut scene = SCENE
            .try_lock()
            .expect("the carousel is still locked after decoding");
        assert!(scene.has_cover("test://cover"));
        assert!(scene.take_pending_covers().is_empty());
    }

    #[test]
    fn neighbours_follow_the_queue_of_the_track_that_plays() {
        let queue: Vector<Track> = (0..4).map(|i| test_track(&format!("t{i}"))).collect();
        let at = |i: usize| Slot::from_track(&queue[i]);

        let (index, prev, next) = neighbours(&queue, Some(&at(2)), 2, RepeatMode::None);
        assert_eq!(index, 2);
        assert_eq!(prev, Some(at(1)));
        assert_eq!(next, Some(at(3)));

        // The queue actor already bumped `queue_index` while the old track
        // still plays: the neighbours stay those of the track on screen.
        let (_, prev, next) = neighbours(&queue, Some(&at(2)), 3, RepeatMode::None);
        assert_eq!(prev, Some(at(1)));
        assert_eq!(next, Some(at(3)));

        // Nothing beyond the ends without repeat.
        let (_, prev, next) = neighbours(&queue, Some(&at(0)), 0, RepeatMode::None);
        assert_eq!((prev, next), (None, Some(at(1))));
        let (_, prev, next) = neighbours(&queue, Some(&at(3)), 3, RepeatMode::None);
        assert_eq!((prev, next), (Some(at(2)), None));

        // Repeat-all wraps around.
        let (_, _, next) = neighbours(&queue, Some(&at(3)), 3, RepeatMode::All);
        assert_eq!(next, Some(at(0)));
        let (_, prev, _) = neighbours(&queue, Some(&at(0)), 0, RepeatMode::All);
        assert_eq!(prev, Some(at(3)));

        // Repeat-one replays the same track: there is no other cover to show.
        let (_, _, next) = neighbours(&queue, Some(&at(2)), 2, RepeatMode::Single);
        assert_eq!(next, None);

        // An empty queue has no neighbours at all.
        let empty = Vector::new();
        assert_eq!(
            neighbours(&empty, None, 4, RepeatMode::All),
            (4, None, None)
        );
    }

    #[test]
    fn neighbours_anchor_on_the_nearest_copy_of_a_duplicated_track() {
        // The same track twice in the queue: the second copy plays, the
        // signalled index already points past it. The neighbours are the
        // second copy's, not the first one's.
        let queue: Vector<Track> = ["t0", "t1", "t0", "t2"]
            .iter()
            .map(|id| test_track(id))
            .collect();
        let at = |i: usize| Slot::from_track(&queue[i]);

        let (index, prev, next) = neighbours(&queue, Some(&at(2)), 3, RepeatMode::None);
        assert_eq!(index, 2);
        assert_eq!(prev, Some(at(1)));
        assert_eq!(next, Some(at(3)));
    }

    #[test]
    fn a_finished_animation_still_gets_its_resting_frame() {
        // Nothing changed, nothing animating any more — but this is the
        // first frame at rest, so it must be painted once.
        assert!(frame_dirty(7, 7, false, true, false));
        // Still animating: pacing decides, not dirtiness.
        assert!(!frame_dirty(7, 7, false, true, true));
        // At rest with nothing new: sleep.
        assert!(!frame_dirty(7, 7, false, false, false));
        // A state change or a repaint request always paints.
        assert!(frame_dirty(8, 7, false, false, false));
        assert!(frame_dirty(7, 7, true, false, false));
    }

    #[test]
    fn stall_detection_uses_the_heartbeat_age() {
        assert!(!render_stalled_at(1_000, 1_000));
        assert!(!render_stalled_at(1_000, 1_000 + RENDER_STALL_MS));
        assert!(render_stalled_at(1_000, 1_001 + RENDER_STALL_MS));
        // A heartbeat from the future (clock clamping) is never a stall.
        assert!(!render_stalled_at(2_000, 1_000));
    }
}
