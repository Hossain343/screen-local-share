pub mod discovery;
pub mod receiver;
pub mod sender;

pub use discovery::{
    detect_local_lan_ip, list_local_lan_ips, run_discovery_announcer, run_discovery_listener,
    DiscoveredHost,
};
pub use receiver::{ConnectionState, DecodedFrame, ReceiverHandle};
pub use sender::{ConnectedClient, SenderHandle, SenderSnapshot};
