//! mDNS discovery of companion apps (`_droiddeck._tcp`, TXT `id=<device id>`).
//! Uses the pure-Rust mdns-sd responder, which coexists with Bonjour (Mac)
//! and Avahi (Fedora) on port 5353.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const SERVICE_TYPE: &str = "_droiddeck._tcp.local.";

#[derive(Debug, Clone)]
pub struct Found {
    pub device_id: String,
    pub name: String,
    pub addrs: Vec<SocketAddr>,
    pub seen: Instant,
    fullname: String,
}

pub struct Discovery {
    found: Arc<Mutex<HashMap<String, Found>>>,
    stop: Arc<AtomicBool>,
    daemon: Option<mdns_sd::ServiceDaemon>,
}

impl Discovery {
    /// Not listening yet: with nothing paired there is nobody to find, and on Windows
    /// listening makes the firewall ask its question the moment DroidDeck starts.
    pub fn idle() -> Self {
        Self { found: Arc::default(), stop: Arc::default(), daemon: None }
    }

    pub fn is_idle(&self) -> bool {
        self.daemon.is_none() && !self.stop.load(Ordering::SeqCst)
    }

    pub fn start() -> Self {
        let found: Arc<Mutex<HashMap<String, Found>>> = Arc::new(Mutex::new(HashMap::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let daemon = match mdns_sd::ServiceDaemon::new() {
            Ok(d) => d,
            Err(e) => {
                log::warn!("mDNS unavailable: {e}");
                stop.store(true, Ordering::SeqCst); // not tried again
                return Self { found, stop, daemon: None };
            }
        };
        match daemon.browse(SERVICE_TYPE) {
            Ok(rx) => {
                let f = Arc::clone(&found);
                let st = Arc::clone(&stop);
                let _ = std::thread::Builder::new().name("dd-mdns".into()).spawn(move || {
                    while !st.load(Ordering::SeqCst) {
                        match rx.recv_timeout(Duration::from_millis(500)) {
                            Ok(mdns_sd::ServiceEvent::ServiceResolved(info)) => {
                                let id = info.get_property_val_str("id").unwrap_or_default().to_string();
                                if id.is_empty() {
                                    continue;
                                }
                                let port = info.get_port();
                                let mut addrs: Vec<SocketAddr> = info.get_addresses().iter().map(|ip: &IpAddr| SocketAddr::new(*ip, port)).collect();
                                // Prefer IPv4 (phones often advertise link-local v6 first).
                                addrs.sort_by_key(|a| if a.is_ipv4() { 0 } else { 1 });
                                let name = info.get_property_val_str("name").unwrap_or_default().to_string();
                                f.lock().unwrap().insert(id.clone(), Found { device_id: id, name, addrs, seen: Instant::now(), fullname: info.get_fullname().to_string() });
                            }
                            Ok(mdns_sd::ServiceEvent::ServiceRemoved(_, fullname)) => {
                                f.lock().unwrap().retain(|_, v| v.fullname != fullname);
                            }
                            Ok(_) => {}
                            Err(_) => {}
                        }
                    }
                });
            }
            Err(e) => log::warn!("mDNS browse failed: {e}"),
        }
        Self { found, stop, daemon: Some(daemon) }
    }

    pub fn lookup(&self, device_id: &str) -> Option<Found> {
        self.found.lock().unwrap().get(device_id).cloned()
    }

    pub fn all(&self) -> Vec<Found> {
        self.found.lock().unwrap().values().cloned().collect()
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(d) = self.daemon.take() {
            let _ = d.shutdown();
        }
    }
}

impl Drop for Discovery {
    fn drop(&mut self) {
        self.stop();
    }
}
