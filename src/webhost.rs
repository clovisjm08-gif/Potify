// Potify Desktop — GPL-3.0-only.
// Windows: the Web Player inside Potify itself, in WebView2 (Edge's engine, part of Windows, with
// its own Widevine and PlayReady). No outside browser: Potify starts itself again in this mode
// ("--player-host"), a window of its own that holds the page; the rest of Potify drives that page
// over the DevTools protocol exactly as it drove a browser's.

use tao::dpi::{LogicalPosition, LogicalSize};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::window::WindowBuilder;
use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_3;
use webview2_com::TrySuspendCompletedHandler;
use windows_core::Interface;
use wry::{MemoryUsageLevel, NewWindowResponse, Rect, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows, WebViewExtWindows};

use crate::cdp::HostMode as Mode;

pub const ARG: &str = "--player-host";
/// The order, on the host's input, to trim the WebView2 processes' memory.
pub const TRIM: &str = "trim";

/// Puts the WebView in `mode`. Waking always comes first: a frozen page answers nothing.
fn apply(webview: &WebView, mode: Mode) {
    let level = if mode == Mode::Normal { MemoryUsageLevel::Normal } else { MemoryUsageLevel::Low };
    let r: Result<(), String> = (|| {
        let wv = webview.webview().cast::<ICoreWebView2_3>().map_err(|e| e.to_string())?;
        let controller = webview.controller();
        if mode == Mode::Sleep {
            webview.set_memory_usage_level(level).map_err(|e| e.to_string())?;
            // WebView2 freezes only a WebView that is not visible, and refuses while sound plays.
            unsafe {
                controller.SetIsVisible(false).map_err(|e| e.to_string())?;
                let done = TrySuspendCompletedHandler::create(Box::new(|_hr, _ok| Ok(())));
                wv.TrySuspend(&done).map_err(|e| e.to_string())?;
            }
        } else {
            unsafe {
                wv.Resume().map_err(|e| e.to_string())?;
                controller.SetIsVisible(true).map_err(|e| e.to_string())?;
            }
            webview.set_memory_usage_level(level).map_err(|e| e.to_string())?;
        }
        Ok(())
    })();
    if let Err(e) = r {
        fail(&format!("mode {}", mode.word()), e);
    }
}

/// Why the host stopped, for Potify's own journal (the host has none).
fn fail(what: &str, e: impl std::fmt::Display) {
    let _ = std::fs::write(crate::cdp::data_dir().join("webview2-host.log"), format!("{what} : {e}"));
}

/// Runs the host: `Potify.exe --player-host <port> <profile> [page]`. Returns when its window
/// closes. `page`: another page than Spotify's (SoundCloud's player or site), whose window is hidden at first.
pub fn run(port: u16, profile: std::path::PathBuf, page: Option<String>) {
    let event_loop = EventLoopBuilder::<Mode>::with_user_event().build();
    // Potify's orders, on the host's input (nothing more once Potify is gone).
    let proxy = event_loop.create_proxy();
    std::thread::spawn(move || {
        for line in std::io::stdin().lines() {
            let Ok(line) = line else { break };
            // Right after MoodWave asked the page to free what it can: the pages it let go of
            // are handed back to Windows (the WebView2 processes are this host's children).
            if line.trim() == TRIM {
                crate::memtrim::trim_children();
                continue;
            }
            if let Some(m) = Mode::parse(&line)
                && proxy.send_event(m).is_err()
            {
                break;
            }
        }
    });
    let window = match WindowBuilder::new()
        .with_title(if page.is_some() { "MoodWave — SoundCloud" } else { "MoodWave — lecteur Spotify" })
        // SoundCloud's site needs a wider one than Spotify's sign-in.
        .with_inner_size(if page.is_some() { LogicalSize::new(1040.0, 700.0) } else { LogicalSize::new(480.0, 720.0) })
        // Off the screen: Potify hides it at once, and shows it only to sign in.
        .with_position(LogicalPosition::new(-32000.0, -32000.0))
        .with_window_icon(tao::window::Icon::from_rgba(crate::icon::rgba(32), 32, 32).ok())
        .build(&event_loop)
    {
        Ok(w) => w,
        Err(e) => return fail("fenêtre impossible", e),
    };
    let mut context = WebContext::new(Some(profile));
    // wry's own options, plus the DevTools port and what keeps a hidden page playing.
    // Lighter: one page process for the page and its frames (no site isolation: the window only
    // ever shows Spotify), nothing Edge adds for a browser (shopping, translation, casting, hints,
    // smart screen, PDF), no spare processes kept warm. No graphics card either: the page is never
    // looked at but to sign in, drawn by the processor then, and what is left of the GPU process
    // runs inside the browser process instead of a process of its own. The music's decryption
    // (Widevine) does not use the GPU. No media keys: MoodWave answers them itself (keys.rs). The page's JavaScript favours memory over speed (V8's
    // --optimize-for-size): the page only plays music, nothing in it needs to be fast.
    let args = format!(
        "--remote-debugging-port={port} --autoplay-policy=no-user-gesture-required \
         --disable-background-timer-throttling --disable-renderer-backgrounding \
         --disable-backgrounding-occluded-windows --renderer-process-limit=1 \
         --disable-spare-renderer-for-site-per-process --no-pings --disable-breakpad \
         --disable-gpu --disable-gpu-compositing --in-process-gpu --disable-site-isolation-trials \
         --disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,CalculateNativeWinOcclusion,IntensiveWakeUpThrottling,\
Translate,MediaRouter,OptimizationHints,AutofillServerCommunication,msEdgeShoppingAssistant,msEdgeCollections,SpareRendererForSitePerProcess,HardwareMediaKeyHandling,\
IsolateOrigins,site-per-process,BackForwardCache \
         --js-flags=--optimize-for-size"
    );
    let webview = match WebViewBuilder::new_with_web_context(&mut context)
        .with_url(page.as_deref().unwrap_or(crate::cdp::WEB_PLAYER))
        .with_autoplay(true)
        .with_additional_browser_args(args)
        // Sign-in with Google, Apple or Facebook opens a window of its own.
        .with_new_window_req_handler(|_, _| NewWindowResponse::Allow)
        .build(&window)
    {
        Ok(v) => v,
        Err(e) => return fail("WebView2 impossible", e),
    };
    if page.is_some() {
        window.set_visible(false);
    }
    // The mixer shows the player's sound as MoodWave, not as WebView2.
    crate::audioname::watch();
    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent { event: WindowEvent::Resized(size), .. } => {
                let _ = webview.set_bounds(Rect {
                    position: tao::dpi::PhysicalPosition::new(0, 0).into(),
                    size: size.into(),
                });
            }
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => *control_flow = ControlFlow::Exit,
            Event::UserEvent(mode) => apply(&webview, mode),
            _ => {}
        }
    });
}
