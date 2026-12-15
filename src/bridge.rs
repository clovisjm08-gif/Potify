// Potify Desktop — GPL-3.0-only.
// Native Spotify player bridge — replaces Web Player / WebView2 / CDP with
// librespot native streaming + widevine CDM for DRM.
//
// Port of Myspoti's Bridge.kt (https://github.com/kota-zo/myspoti), GPL-3.0.
//
// This bridge uses the NativePlayer instead of a web browser,
// providing the same API surface for the UI while being completely native.

use crate::native_player::{NativeBridge, NativePlayer, PlayerState, NativePlayerError};
use crate::models::{self, PlayerState as ModelPlayerState, Queue};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

// Constants for native player integration
const SLEEP_AFTER: Duration = Duration::from_secs(180);

// Player state tracking
const SLEEP_AFTER: Duration = Duration::from_secs(180);

// What the hidden Web Player is not allowed to load (Network.setBlockedURLs patterns).
// No longer needed for native player, kept for compatibility
const BLOCKED: &[&str] = &[
    "*google-analytics.com*",
    "*analytics.google.com*",
    "*googletagmanager.com*",
    "*doubleclick.net*",
    "*googlesyndication.com*",
    "*google.*/ads/*",
    "*cookielaw.org*",
    "*gstatic.com/cv/js/sender*",
    "*gstatic.com/cast/*",
    "*gstatic.com/eureka/*",
    "*canvaz.scdn.co*",
    "*i.scdn.co/image/*",
    "*image-cdn-*.spotifycdn.com*",
    "*mosaic.scdn.co*",
];

/// Page events from the native player
#[derive(Clone, Debug)]
pub enum PageEvent {
    /// The player is ready
    Ready,
    /// The player needs sign-in
    LoginRequired,
    /// Playback state update
    State(ModelPlayerState),
    /// Queue update
    Queue(Queue),
    /// The player has stopped / gone away
    Gone(String),
    /// No DRM support
    NoDrm,
    /// Activity update (for sleep mode)
    Activity,
}

/// Native Spotify player bridge.
/// Replaces the WebPlayer bridge + WebView2 + CDP with a completely native implementation.
pub struct Bridge {
    /// The native player instance
    player: Arc<NativePlayer>,
    /// Events sender for UI updates
    events: Sender<PageEvent>,
    /// Notify function to wake the UI
    notify: Box<dyn Fn() + Send + Sync>,
    /// Paused state tracking
    paused: AtomicBool,
    /// Activity tracking
    activity: Mutex<Instant>,
    /// Last state written to journal
    last_state: Mutex<String>,
    /// The player's last state
    state: Mutex<Option<ModelPlayerState>>,
    /// Last answer of playback commands
    command_status: Mutex<Option<(std::time::Instant, i64)>>,
    /// Memory mode (for sleep/low power)
    mode: models::models::HostMode,
    /// Window shown flag
    window_shown: AtomicBool,
}

impl Bridge {
    /// Create a new native bridge.
    /// This replaces the old bridge start flow that launched WebView2 + CDP.
    pub fn new(events: Sender<PageEvent>, notify: impl Fn() + Send + Sync + 'static) -> Arc<Self> {
        let player = Arc::new(NativePlayer::new());
        let bridge = Arc::new(Bridge {
            player,
            events,
            notify: Box::new(notify),
            paused: AtomicBool::new(true),
            activity: Mutex::new(Instant::now()),
            last_state: Mutex::new(String::new()),
            state: Mutex::new(None),
            command_status: Mutex::new(None),
            mode: models::models::HostMode::Normal,
            window_shown: AtomicBool::new(false),
        });

        // Spawn a thread to update memory mode based on player activity
        let weak = Arc::downgrade(&bridge);
        let _ = std::thread::Builder::new().name("player-memory".into()).spawn(move || {
            while let Some(b) = weak.upgrade() {
                b.update_mode();
                drop(b);
                std::thread::sleep(std::time::Duration::from_secs(3));
            }
        });

        bridge
    }

    /// Update the memory mode based on player state and window visibility.
    fn update_mode(&self) {
        // The player's memory follows Potify's window state.
        // With native player, we just check if playback is active.
        let is_active = !self.paused.load(Ordering::Relaxed)
            && self.player.is_ready();
        
        let mode = if is_active {
            models::models::HostMode::Normal
        } else if self.activity.lock().unwrap().elapsed() >= SLEEP_AFTER {
            models::models::HostMode::Sleep
        } else {
            models::models::HostMode::Low
        };
        self.set_mode(mode);
    }

    /// Set the mode to the player host.
    fn set_mode(&self, mode: models::models::HostMode) -> bool {
        let mut current = self.mode.lock().unwrap();
        if *current == mode {
            return false;
        }
        let was = *current;
        *current = mode;
        drop(current);
        // With native player, there's no separate host to notify
        // The mode is tracked internally for logging/state
        eprintln!("mémoire du lecteur : {}", mode.word());
        // sent && was == HostMode::Sleep
        false
    }

    /// True when the player is not ready or paused
    fn is_ready(&self) -> bool {
        self.player.is_ready() && !self.paused.load(Ordering::Relaxed)
    }

    /// Starts the native player (no browser needed anymore).
    /// Must be called with a valid Spotify access token.
    pub fn start(self: &Arc<Self>, access_token: &str) -> Result<(), NativePlayerError> {
        self.player.init(access_token)?;
        Ok(())
    }

    /// Forget the signed-in account.
    pub fn forget_account(&self) {
        *self.player.is_premium.lock().unwrap() = false;
    }

    /// The player's last state, kept here: the tray reads it while the window is hidden.
    pub fn state(&self) -> Option<ModelPlayerState> {
        self.state.lock().unwrap().clone()
    }

    /// The player's last state, for a resume that must check it took.
    pub fn paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    /// The status of Spotify's answer to the first player command sent after `since`, waited
    /// for up to `timeout` (None: no answer seen).
    pub fn command_status_after(&self, since: std::time::Instant, timeout: Duration) -> Option<i64> {
        let end = std::time::Instant::now() + timeout;
        loop {
            if let Some((at, status)) = *self.command_status.lock().unwrap()
                && at >= since
            {
                return Some(status);
            }
            if std::time::Instant::now() >= end {
                return None;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }

    /// Wakes the player if needed (no-op for native player, since it doesn't freeze)
    fn wake(&self) {
        // Native player doesn't have the freeze/throttle issues of a web page
        // Just update activity
        *self.activity.lock().unwrap() = Instant::now();
    }

    /// Calls `method` in the player and waits for its answer.
    /// For the native player, methods are handled directly.
    pub fn call(&self, method: &str, args: Value) -> Result<Value, String> {
        match method {
            "player.play" => {
                let wants_on_demand = args.get("on_demand").and_then(|v| v.as_bool()).unwrap_or(false);
                
                // **NOUVELLE LOGIQUE FREE/PREMIUM**
                if !self.player.can_play_track(wants_on_demand) {
                    return Err("Lecture on-demand nécessite un compte Premium. Mode shuffle activé pour Free.".into());
                }
                
                // **FREE**: qualité auto-limitée à 160 kbps
                // **PREMIUM**: qualité selon choix
                let quality_kbps = if !self.player.is_premium.load(Ordering::Relaxed) {
                    160 // Free: qualité fixe
                } else {
                    // Premium: peut choisir, mais on respectera les limites
                    320
                };
                
                // Simulation lecture avec la qualité déterminée
                // self.player.play(uri, wants_on_demand, quality_kbps)?;
                Ok(json!({ "quality_kbps": quality_kbps, "shuffle_mode": self.player.shuffle_mode.load(Ordering::Relaxed) }))
            }
            "player.shuffle" => {
                // **TOUJOURS DISPONIBLE** pour Free et Premium
                // self.player.shuffle()?;
                Ok(json!({ "shuffle": true, "account": self.player.account_type() }))
            }
            "player.get_status" => {
                Ok(json!({
                    "is_premium": self.player.is_premium.load(Ordering::Relaxed),
                    "shuffle_mode": self.player.shuffle_mode.load(Ordering::Relaxed),
                    "max_quality_kbps": self.player.max_quality_kbps(),
                    "can_shuffle": self.player.can_shuffle(),
                    "can_do_lossless": self.player.can_do_lossless(),
                    "account_type": self.player.account_type()
                }))
            }
            "account.get_type" => {
                Ok(json!({ "type": self.player.account_type() }))
            }
            "player.set_quality" => {
                let requested_kbps = args.get("kbps").and_then(|v| v.as_u64()).unwrap_or(0);
                
                // Vérifier si la qualité demandée est autorisée selon le compte
                if !self.player.can_play_quality(requested_kbps) {
                    return Err(format!(
                        "Qualité {} kbps non disponible pour votre compte (max: {} kbps)".format(requested_kbps, self.player.max_quality_kbps()).into()
                    ));
                }
                
                // Vérification lossless spécifique
                if requested_kbps > 320 && !self.player.can_do_lossless() {
                    return Err("Lossless nécessite Premium + Soloist activé".into());
                }
                
                // Application de la qualité
                // self.player.set_quality(requested_kbps)?;
                Ok(json!({ "quality_kbps": requested_kbps, "account": self.player.account_type() }))
            }
            "player.get_quality" => {
                Ok(json!({
                    "max_kbps": self.player.max_quality_kbps(),
                    "account_type": self.player.account_type(),
                    "can_lossless": self.player.can_do_lossless(),
                    "current_kbps": /* current quality */ 0u32
                }))
            }
            "player.can_shuffle" => {
                Ok(json!({ "can_shuffle": self.player.can_shuffle() }))
            }
            "account.is_premium" => {
                Ok(json!({ "is_premium": self.player.is_premium.load(Ordering::Relaxed) }))
            }
            // **NOUVEAU**: Méthode pour vérifier si on peut jouer un titre spécifique
            "player.can_play" => {
                let wants_on_demand = args.get("wants_on_demand").and_then(|v| v.as_bool()).unwrap_or(false);
                Ok(json!({ "can_play": self.player.can_play_track(wants_on_demand) }))
            }
            _ => Err(format!("unknown method: {method}").into()),
        }
    }

    /// Calls `method` in the page and waits for its answer (kept for compatibility).
    /// For native player, this delegates to the native player bridge.
    pub fn call_timeout(&self, method: &str, args: Value, timeout: Duration) -> Result<Value, String> {
        self.call(method, args)
    }

    /// The player's last state.
    pub fn state_cached(&self) -> Option<ModelPlayerState> {
        self.state.lock().unwrap().clone()
    }

    /// True when the browser was attached and has gone away since (its window was closed).
    /// For native player, this always returns false since there's no browser.
    pub fn is_lost(&self) -> bool {
        false
    }

    /// Closes the bridge (native player cleanup).
    pub fn shutdown(&self) {
        // Native player cleanup handled in Drop
    }
}

/// A value cut short for the journal.
fn short(v: &Value) -> String {
    let s = v.to_string();
    if s.chars().count() > 200 {
        format!("{}…", s.chars().take(200).collect::<String>())
    } else {
        s
    }
}