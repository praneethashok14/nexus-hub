//! mDNS announcement of `_nexus-vd._tcp` and the `<hostname>-nexus.local` name, for
//! native clients later and for typing an address that survives IP changes. Browsers
//! can't browse mDNS, so the PWA pairs by QR code or typed address instead.

use crate::proto::MDNS_SERVICE;
use mdns_sd::{ServiceDaemon, ServiceInfo};

#[derive(Default)]
pub struct Mdns {
    daemon: Option<ServiceDaemon>,
    fullname: Option<String>,
    key: String,
    pub error: Option<String>,
}

impl Mdns {
    pub fn active(&self) -> bool {
        self.fullname.is_some()
    }

    pub fn announce(&mut self, instance: &str, host: &str, port: u16, host_id: &str) {
        let key = format!("{instance}|{host}|{port}|{:?}", super::net::lan_addresses());
        if self.active() && self.key == key {
            return;
        }
        self.stop();
        let daemon = match self.daemon.take() {
            Some(d) => d,
            None => match ServiceDaemon::new() {
                Ok(d) => d,
                Err(e) => {
                    self.error = Some(format!("mDNS couldn't start: {e}"));
                    log::warn!("mDNS: {e}");
                    return;
                }
            },
        };
        let ips: Vec<std::net::IpAddr> = super::net::lan_addresses().into_iter().map(|(_, ip)| ip).collect();
        let props = [("proto", crate::proto::PROTO_VERSION.to_string()), ("id", host_id.to_string()), ("path", "/ws".to_string())];
        let instance: String = instance.chars().filter(|c| *c != '.').take(60).collect();
        match ServiceInfo::new(MDNS_SERVICE, &instance, &format!("{host}."), &ips[..], port, &props[..]) {
            Ok(info) => {
                let fullname = info.get_fullname().to_string();
                match daemon.register(info) {
                    Ok(()) => {
                        log::info!("announced {fullname} on port {port}");
                        self.fullname = Some(fullname);
                        self.error = None;
                        self.key = key;
                    }
                    Err(e) => self.error = Some(format!("mDNS announcement failed: {e}")),
                }
            }
            Err(e) => self.error = Some(format!("mDNS announcement failed: {e}")),
        }
        self.daemon = Some(daemon);
    }

    pub fn stop(&mut self) {
        if let (Some(d), Some(name)) = (&self.daemon, self.fullname.take()) {
            let _ = d.unregister(&name);
        }
        self.key.clear();
    }
}
