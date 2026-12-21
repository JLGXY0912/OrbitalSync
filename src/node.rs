use crate::protocol::PROTOCOL_VERSION;
use crate::sync::{
    sync_client_on_stream_with_device_id, sync_server_on_stream_with_device_id,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

pub const DEFAULT_TCP_PORT: u16 = 47871;
pub const DEFAULT_UDP_PORT: u16 = 47870;

const ANNOUNCE_INTERVAL: Duration = Duration::from_secs(2);
const SYNC_INTERVAL: Duration = Duration::from_secs(5);
const PEER_TIMEOUT: Duration = Duration::from_secs(15);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const IO_TIMEOUT: Duration = Duration::from_secs(30);
const ANNOUNCE_BUFFER_SIZE: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Announcement {
    protocol_version: u32,
    share_id: String,
    device_id: String,
    tcp_port: u16,
}

struct Peer {
    address: SocketAddr,
    last_seen: Instant,
    last_sync: Option<Instant>,
}

pub fn run_node(
    root: &Path,
    store_root: &Path,
    share_id: &str,
    device_id: &str,
    access_token: &str,
    tcp_port: u16,
    udp_port: u16,
    announce_targets: &[SocketAddr],
) -> io::Result<()> {
    if share_id.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "share id must not be empty",
        ));
    }

    if access_token.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "access token must not be empty",
        ));
    }

    if tcp_port == 0 || udp_port == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "ports must be non-zero",
        ));
    }

    if !root.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("not a directory: {}", root.display()),
        ));
    }

    let tcp_listener = TcpListener::bind(SocketAddr::new(
        IpAddr::V4(Ipv4Addr::UNSPECIFIED),
        tcp_port,
    ))?;
    let tcp_port = tcp_listener.local_addr()?.port();
    tcp_listener.set_nonblocking(true)?;

    let udp_socket = UdpSocket::bind(SocketAddr::new(
        IpAddr::V4(Ipv4Addr::UNSPECIFIED),
        udp_port,
    ))?;
    let udp_port = udp_socket.local_addr()?.port();
    udp_socket.set_broadcast(true)?;
    udp_socket.set_nonblocking(true)?;

    let announcement = Announcement {
        protocol_version: PROTOCOL_VERSION,
        share_id: share_id.to_string(),
        device_id: device_id.to_string(),
        tcp_port,
    };
    let announcement_payload = serde_json::to_vec(&announcement).map_err(io::Error::other)?;

    let mut targets = announce_targets.to_vec();
    let broadcast_target = SocketAddr::new(
        IpAddr::V4(Ipv4Addr::new(255, 255, 255, 255)),
        udp_port,
    );
    if !targets.contains(&broadcast_target) {
        targets.push(broadcast_target);
    }

    eprintln!(
        "node listening: device={device_id}, share={share_id}, tcp={tcp_port}, udp={udp_port}"
    );

    let mut peers: BTreeMap<String, Peer> = BTreeMap::new();
    let mut last_announce: Option<Instant> = None;

    loop {
        let now = Instant::now();

        loop {
            match tcp_listener.accept() {
                Ok((mut stream, peer_addr)) => {
                    if let Err(err) = stream.set_nonblocking(false) {
                        eprintln!("failed to set blocking mode for {peer_addr}: {err}");
                        continue;
                    }

                    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
                    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));

                    match sync_server_on_stream_with_device_id(
                        &mut stream,
                        root,
                        store_root,
                        device_id,
                        access_token,
                    ) {
                        Ok(manifest) => eprintln!(
                            "incoming sync from {peer_addr}: {} manifest entries",
                            manifest.files.len()
                        ),
                        Err(err) => {
                            eprintln!("incoming sync from {peer_addr} failed: {err}");
                        }
                    }
                }
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => break,
                Err(err) => {
                    eprintln!("tcp accept error: {err}");
                    break;
                }
            }
        }

        loop {
            let mut buffer = [0u8; ANNOUNCE_BUFFER_SIZE];

            match udp_socket.recv_from(&mut buffer) {
                Ok((length, source)) => {
                    let Ok(announcement) =
                        serde_json::from_slice::<Announcement>(&buffer[..length])
                    else {
                        continue;
                    };

                    if announcement.protocol_version != PROTOCOL_VERSION
                        || announcement.share_id != share_id
                        || announcement.device_id.as_str() == device_id
                        || announcement.tcp_port == 0
                    {
                        continue;
                    }

                    let address = SocketAddr::new(source.ip(), announcement.tcp_port);

                    if let Some(peer) = peers.get_mut(&announcement.device_id) {
                        peer.address = address;
                        peer.last_seen = now;
                    } else {
                        eprintln!("discovered peer {} at {address}", announcement.device_id);
                        peers.insert(
                            announcement.device_id.clone(),
                            Peer {
                                address,
                                last_seen: now,
                                last_sync: None,
                            },
                        );
                    }
                }
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => break,
                Err(err)
                    if err.kind() == io::ErrorKind::ConnectionReset
                        || err.kind() == io::ErrorKind::ConnectionAborted
                        || err.raw_os_error() == Some(10054) =>
                {
                    continue;
                }
                Err(err) => {
                    eprintln!("udp receive error: {err}");
                    break;
                }
            }
        }

        peers.retain(|_, peer| now.duration_since(peer.last_seen) <= PEER_TIMEOUT);

        if last_announce.map_or(true, |last| now.duration_since(last) >= ANNOUNCE_INTERVAL) {
            for target in &targets {
                if let Err(err) = udp_socket.send_to(&announcement_payload, *target) {
                    eprintln!("announce to {target} failed: {err}");
                }
            }
            last_announce = Some(now);
        }

        for (peer_id, peer) in peers.iter_mut() {
            if device_id >= peer_id.as_str() {
                continue;
            }

            let should_sync = peer
                .last_sync
                .map_or(true, |last| now.duration_since(last) >= SYNC_INTERVAL);
            if !should_sync {
                continue;
            }

            let address = peer.address;

            match TcpStream::connect_timeout(&address, CONNECT_TIMEOUT) {
                Ok(mut stream) => {
                    let _ = stream.set_nonblocking(false);
                    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
                    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));

                    match sync_client_on_stream_with_device_id(
                        &mut stream,
                        root,
                        store_root,
                        device_id,
                        access_token,
                    ) {
                        Ok(manifest) => eprintln!(
                            "outbound sync with {address}: {} manifest entries",
                            manifest.files.len()
                        ),
                        Err(err) => {
                            eprintln!("outbound sync with {address} failed: {err}");
                        }
                    }
                }
                Err(err) => {
                    eprintln!("connect to {address} failed: {err}");
                }
            }

            peer.last_sync = Some(Instant::now());
        }

        thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(test)]
mod tests {
    use super::{Announcement, DEFAULT_TCP_PORT};
    use crate::protocol::PROTOCOL_VERSION;

    #[test]
    fn announcement_round_trips() {
        let announcement = Announcement {
            protocol_version: PROTOCOL_VERSION,
            share_id: "demo-share".to_string(),
            device_id: "device-a".to_string(),
            tcp_port: DEFAULT_TCP_PORT,
        };

        let encoded = serde_json::to_vec(&announcement).unwrap();
        let decoded: Announcement = serde_json::from_slice(&encoded).unwrap();

        assert_eq!(decoded, announcement);
    }
}