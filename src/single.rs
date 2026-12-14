// Potify Desktop — GPL-3.0-only.
// One Potify at a time. A second launch (a double click while Potify sits by the clock) only
// brings the running one forward: two Potify would start two Web Players on the same account,
// which take the music from each other (and the second could not open the integrated player,
// whose profile the first one holds).

/// True when this is the only Potify: it goes on. False: another one runs and was shown.
pub fn first() -> bool {
    imp::first()
}

#[cfg(windows)]
mod imp {
    use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
    use windows_sys::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForSingleObject};

    pub fn first() -> bool {
        let name: Vec<u16> = "Local\\PotifyDesktop-show\0".encode_utf16().collect();
        let event = unsafe { CreateEventW(std::ptr::null(), 0, 0, name.as_ptr()) };
        if event.is_null() {
            return true;
        }
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            unsafe { SetEvent(event) };
            return false;
        }
        // Kept open for Potify's whole life; each signal shows the window.
        let event = event as usize;
        std::thread::spawn(move || loop {
            unsafe { WaitForSingleObject(event as _, INFINITE) };
            crate::log::log("Potify relancé : la fenêtre déjà ouverte est affichée");
            crate::tray::show_window();
        });
        true
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use std::os::linux::net::SocketAddrExt;
    use std::os::unix::net::{SocketAddr, UnixListener, UnixStream};

    pub fn first() -> bool {
        let Ok(addr) = SocketAddr::from_abstract_name(b"potify-desktop-instance") else { return true };
        match UnixListener::bind_addr(&addr) {
            Ok(listener) => {
                std::thread::spawn(move || {
                    for _ in listener.incoming() {
                        crate::log::log("Potify relancé : une seule instance reste ouverte");
                    }
                });
                true
            }
            Err(_) => UnixStream::connect_addr(&addr).is_err(),
        }
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod imp {
    pub fn first() -> bool {
        true
    }
}
