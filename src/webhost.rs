// Potify Desktop — GPL-3.0-only.
// Windows: the Web Player inside Potify itself, in WebView2 (Edge's engine, part of Windows, with
// its own Widevine and PlayReady). No outside browser: Potify starts itself again in this mode
// ("--player-host"), a window of its own that holds the page; the rest of Potify drives that page
// over the DevTools protocol exactly as it drove a browser's.

use tao::dpi::{LogicalPosition, LogicalSize};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop};
use tao::window::WindowBuilder;
use wry::{NewWindowResponse, Rect, WebContext, WebViewBuilder, WebViewBuilderExtWindows};

pub const ARG: &str = "--player-host";

/// Runs the host: `Potify.exe --player-host <port> <profile>`. Returns when its window closes.
pub fn run(port: u16, profile: std::path::PathBuf) {
    let event_loop = EventLoop::new();
    let window = match WindowBuilder::new()
        .with_title("Potify — lecteur Spotify")
        .with_inner_size(LogicalSize::new(480.0, 720.0))
        // Off the screen: Potify hides it at once, and shows it only to sign in.
        .with_position(LogicalPosition::new(-32000.0, -32000.0))
        .with_window_icon(tao::window::Icon::from_rgba(crate::icon::rgba(32), 32, 32).ok())
        .build(&event_loop)
    {
        Ok(w) => w,
        Err(_) => return,
    };
    let mut context = WebContext::new(Some(profile));
    // wry's own options, plus the DevTools port and what keeps a hidden page playing.
    let args = format!(
        "--remote-debugging-port={port} --autoplay-policy=no-user-gesture-required \
         --disable-background-timer-throttling --disable-renderer-backgrounding \
         --disable-backgrounding-occluded-windows \
         --disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,CalculateNativeWinOcclusion,IntensiveWakeUpThrottling"
    );
    let webview = match WebViewBuilder::new_with_web_context(&mut context)
        .with_url(crate::cdp::WEB_PLAYER)
        .with_autoplay(true)
        .with_additional_browser_args(args)
        // Sign-in with Google, Apple or Facebook opens a window of its own.
        .with_new_window_req_handler(|_, _| NewWindowResponse::Allow)
        .build(&window)
    {
        Ok(v) => v,
        Err(_) => return,
    };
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
            _ => {}
        }
    });
}
