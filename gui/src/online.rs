//! Whether the computer can reach the internet, for what needs a download: an app's Install
//! (Discover, an app's page, Search's), the screen reader's Add. NetworkManager says, its
//! Connectivity heard as it changes (no polling); no network, and a captive portal (a hotel's
//! sign-in page), count as no internet. "Limited" (its check failed, but there's a network) is
//! tried: a company's network may block the check's server and still reach the downloads. Without NetworkManager, whether there's a way
//! out at all (a default route). Where it can't be told (a Mac): taken as online, and tried.
//! What works offline stays as it is: removing an app, going back in History.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use futures::channel::mpsc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Net {
    /// Not known yet, or can't be told: tried.
    Unknown = 0,
    None = 1,
    /// A captive portal: the network wants a sign-in first.
    Portal = 2,
    /// Connected to a network that doesn't reach the internet.
    Limited = 3,
    Full = 4,
}

impl Net {
    /// NetworkManager's NMConnectivityState.
    pub fn of_nm(state: u32) -> Net {
        match state {
            1 => Net::None,
            2 => Net::Portal,
            3 => Net::Limited,
            4 => Net::Full,
            _ => Net::Unknown,
        }
    }

    fn of_u8(n: u8) -> Net {
        Net::of_nm(n as u32)
    }

    /// `NAMI_NET` (none, portal, limited, full): as if the network said so, for tests and
    /// screenshots.
    fn named(name: &str) -> Option<Net> {
        Some(match name.trim() {
            "none" | "offline" => Net::None,
            "portal" => Net::Portal,
            "limited" => Net::Limited,
            "full" | "online" => Net::Full,
            _ => return None,
        })
    }

    /// Whether a download surely can't go now.
    pub fn offline(self) -> bool {
        matches!(self, Net::None | Net::Portal)
    }

    /// Beside a greyed Install: why, and what to do, in a sentence or two. None when online.
    #[allow(dead_code)]
    pub fn why(self, to: &str) -> Option<String> {
        match self {
            Net::None => Some(format!("No internet connection. Connect to the internet to {to}.")),
            Net::Portal => Some(format!("This network needs you to sign in. Sign in to the network in your browser to {to}.")),
            Net::Unknown | Net::Limited | Net::Full => None,
        }
    }

    /// Short, where there's room for a few words only (Search's lines).
    #[allow(dead_code)]
    pub fn short(self) -> Option<&'static str> {
        match self {
            Net::None => Some("No internet connection"),
            Net::Portal => Some("Sign in to the network"),
            Net::Unknown | Net::Limited | Net::Full => None,
        }
    }
}

static NOW: AtomicU8 = AtomicU8::new(Net::Unknown as u8);
static TOLD: Mutex<Vec<mpsc::UnboundedSender<()>>> = Mutex::new(Vec::new());
static HEARING: AtomicBool = AtomicBool::new(false);
#[cfg(test)]
static SET_FOR_TEST: AtomicBool = AtomicBool::new(false);

/// As it is now (heard from then on).
pub fn now() -> Net {
    hear();
    Net::of_u8(NOW.load(Ordering::Relaxed))
}

pub fn offline() -> bool {
    now().offline()
}

/// A word each time it changes, for a window to be drawn again.
pub fn changes() -> mpsc::UnboundedReceiver<()> {
    hear();
    let (tx, rx) = mpsc::unbounded();
    if let Ok(mut told) = TOLD.lock() {
        told.push(tx);
    }
    rx
}

fn set(net: Net) {
    if NOW.swap(net as u8, Ordering::Relaxed) != net as u8 {
        if let Ok(mut told) = TOLD.lock() {
            told.retain(|t| t.unbounded_send(()).is_ok());
        }
    }
}

#[cfg(test)]
pub fn set_for_test(net: Net) {
    SET_FOR_TEST.store(true, Ordering::Relaxed);
    set(net);
}

/// Once: a thread that hears NetworkManager (or looks at the routes, without it).
fn hear() {
    #[cfg(test)]
    if SET_FOR_TEST.load(Ordering::Relaxed) {
        return;
    }
    if HEARING.swap(true, Ordering::AcqRel) {
        return;
    }
    if let Some(net) = std::env::var("NAMI_NET").ok().and_then(|n| Net::named(&n)) {
        set(net);
        return;
    }
    #[cfg(target_os = "linux")]
    std::thread::spawn(|| {
        loop {
            // (NetworkManager gone, or never there: the routes, every so often, till it's back.)
            if nm::hear(set).is_err() {
                set(match crate::net::way_out() {
                    Some(false) => Net::None,
                    _ => Net::Unknown,
                });
            }
            std::thread::sleep(std::time::Duration::from_secs(10));
        }
    });
}

#[cfg(target_os = "linux")]
mod nm {
    use super::Net;

    /// Its Connectivity, then each change of it, till NetworkManager goes away.
    pub fn hear(set: fn(Net)) -> zbus::Result<()> {
        let bus = zbus::blocking::Connection::system()?;
        let nm = zbus::blocking::Proxy::new(&bus, "org.freedesktop.NetworkManager", "/org/freedesktop/NetworkManager", "org.freedesktop.NetworkManager")?;
        let changes = nm.receive_property_changed::<u32>("Connectivity");
        let state = Net::of_nm(nm.get_property::<u32>("Connectivity")?);
        set(state);
        // (A portal signed in to, or a network that's come back: looked at again now, not at
        // NetworkManager's next check, minutes away. Its answer comes as a change.)
        if state.offline() {
            let _ = nm.call_method("CheckConnectivity", &());
        }
        for change in changes {
            if let Ok(state) = change.get() {
                set(Net::of_nm(state));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_network_and_a_portal_are_offline_and_limited_or_not_knowing_is_tried() {
        assert!(Net::of_nm(1).offline());
        assert!(Net::of_nm(2).offline());
        // Limited: the check failed, but there's a network (a company's may block the check's
        // server and still reach the downloads).
        assert!(!Net::of_nm(3).offline());
        assert!(!Net::of_nm(4).offline());
        // NetworkManager's "unknown" (its check off, or not done yet), and no NetworkManager: tried.
        assert!(!Net::of_nm(0).offline());
        assert!(!Net::of_nm(9).offline());
        assert!(!Net::Unknown.offline());
    }

    #[test]
    fn it_says_why_and_what_to_do() {
        assert_eq!(Net::None.why("install apps").as_deref(), Some("No internet connection. Connect to the internet to install apps."));
        assert_eq!(Net::Limited.why("install apps"), None);
        assert_eq!(Net::Limited.short(), None);
        assert_eq!(Net::Portal.why("install apps").as_deref(), Some("This network needs you to sign in. Sign in to the network in your browser to install apps."));
        assert_eq!(Net::Full.why("install apps"), None);
        assert_eq!(Net::Unknown.short(), None);
        assert_eq!(Net::None.short(), Some("No internet connection"));
    }

    #[test]
    fn named_for_tests() {
        assert_eq!(Net::named("none"), Some(Net::None));
        assert_eq!(Net::named("portal\n"), Some(Net::Portal));
        assert_eq!(Net::named("full"), Some(Net::Full));
        assert_eq!(Net::named("maybe"), None);
    }
}
