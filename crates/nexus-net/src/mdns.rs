use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use tracing::{debug, warn};

pub const MDNS_SERVICE_TYPE: &str = "_nexusmesh._udp.local.";

/// Peer discovered automatically on the local Wi-Fi / Ethernet LAN via mDNS-SD.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveredLanPeer {
    pub node_id: String,
    pub device_name: String,
    pub ip: String,
    pub port: u16,
    pub endpoint_addr_json: String,
    pub last_seen_unix: i64,
}

/// Manages mDNS LAN announcement + zero-config discovery of other Rift PCs on the same network.
pub struct LanDiscovery {
    _daemon: Option<ServiceDaemon>,
    peers: Arc<RwLock<HashMap<String, DiscoveredLanPeer>>>,
}

impl LanDiscovery {
    pub fn start(
        local_node_id: String,
        device_name: String,
        quic_port: u16,
        endpoint_addr_json: String,
    ) -> Self {
        let peers: Arc<RwLock<HashMap<String, DiscoveredLanPeer>>> =
            Arc::new(RwLock::new(HashMap::new()));

        let daemon = match ServiceDaemon::new() {
            Ok(d) => d,
            Err(e) => {
                warn!(error = %e, "mDNS daemon unavailable; WAN/ticket pairing still active");
                return Self {
                    _daemon: None,
                    peers,
                };
            }
        };

        let instance_name = format!("rift-{}", &local_node_id[..12.min(local_node_id.len())]);
        let host_name = format!("{}.local.", instance_name);

        let mut props = HashMap::new();
        props.insert("node_id".to_string(), local_node_id.clone());
        props.insert("name".to_string(), device_name);
        // Keep TXT record concise; full addr JSON fits easily (<1KB)
        if endpoint_addr_json.len() < 900 {
            props.insert("addr".to_string(), endpoint_addr_json);
        }

        if let Ok(info) = ServiceInfo::new(
            MDNS_SERVICE_TYPE,
            &instance_name,
            &host_name,
            "",
            quic_port.max(1),
            props,
        ) {
            let info = info.enable_addr_auto();
            if let Err(e) = daemon.register(info) {
                warn!(error = %e, "Failed to register mDNS LAN service");
            }
        }

        if let Ok(receiver) = daemon.browse(MDNS_SERVICE_TYPE) {
            let peers_clone = peers.clone();
            let my_id = local_node_id;
            std::thread::spawn(move || {
                while let Ok(event) = receiver.recv() {
                    if let ServiceEvent::ServiceResolved(info) = event {
                        let props = info.get_properties();
                        let node_id = match props.get_property_val_str("node_id") {
                            Some(id) if id != my_id => id.to_string(),
                            _ => continue,
                        };
                        let name = props
                            .get_property_val_str("name")
                            .unwrap_or("Rift Peer")
                            .to_string();
                        let addr_json = props
                            .get_property_val_str("addr")
                            .unwrap_or("")
                            .to_string();
                        let ip = info
                            .get_addresses_v4()
                            .into_iter()
                            .next()
                            .map(|a| a.to_string())
                            .unwrap_or_default();

                        debug!(%node_id, %name, %ip, "Discovered Rift LAN peer via mDNS");
                        if let Ok(mut map) = peers_clone.write() {
                            map.insert(
                                node_id.clone(),
                                DiscoveredLanPeer {
                                    node_id,
                                    device_name: name,
                                    ip,
                                    port: info.get_port(),
                                    endpoint_addr_json: addr_json,
                                    last_seen_unix: chrono::Utc::now().timestamp(),
                                },
                            );
                        }
                    }
                }
            });
        }

        Self {
            _daemon: Some(daemon),
            peers,
        }
    }

    pub fn list_peers(&self) -> Vec<DiscoveredLanPeer> {
        let now = chrono::Utc::now().timestamp();
        self.peers
            .read()
            .map(|map| {
                map.values()
                    .filter(|p| now - p.last_seen_unix < 300)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }
}
