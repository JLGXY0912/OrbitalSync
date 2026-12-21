use crate::merge::merge_manifests;
use crate::protocol::{receive_message, send_message, Message, PROTOCOL_VERSION};
use crate::store::{is_valid_sha256, ObjectStore};
use crate::Manifest;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::collections::BTreeSet;
use std::fs::File;
use std::io::{self, Read, Write};
use std::net::TcpStream;

type HmacSha256 = Hmac<Sha256>;

pub fn handshake_client(stream: &mut TcpStream, local_device_id: &str) -> io::Result<String> {
    send_message(
        stream,
        &Message::Hello {
            protocol_version: PROTOCOL_VERSION,
            device_id: local_device_id.to_string(),
        },
    )?;

    match receive_message(stream)? {
        Message::Hello {
            protocol_version,
            device_id,
        } => {
            if protocol_version != PROTOCOL_VERSION {
                let message = format!("unsupported protocol version: {protocol_version}");
                let _ = send_message(stream, &Message::Error { message: message.clone() });
                return Err(io::Error::new(io::ErrorKind::InvalidData, message));
            }
            Ok(device_id)
        }
        Message::Error { message } => Err(io::Error::new(io::ErrorKind::InvalidData, message)),
        other => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unexpected message during handshake: {other:?}"),
        )),
    }
}

pub fn handshake_server(stream: &mut TcpStream, local_device_id: &str) -> io::Result<String> {
    let remote_device_id = match receive_message(stream)? {
        Message::Hello {
            protocol_version,
            device_id,
        } => {
            if protocol_version != PROTOCOL_VERSION {
                let message = format!("unsupported protocol version: {protocol_version}");
                let _ = send_message(stream, &Message::Error { message: message.clone() });
                return Err(io::Error::new(io::ErrorKind::InvalidData, message));
            }
            device_id
        }
        Message::Error { message } => return Err(io::Error::new(io::ErrorKind::InvalidData, message)),
        other => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unexpected message during handshake: {other:?}"),
            ));
        }
    };

    send_message(
        stream,
        &Message::Hello {
            protocol_version: PROTOCOL_VERSION,
            device_id: local_device_id.to_string(),
        },
    )?;

    Ok(remote_device_id)
}

fn auth_payload(role: &str, client_id: &str, server_id: &str, nonce: &str) -> Vec<u8> {
    let mut data = Vec::new();
    data.extend_from_slice(role.as_bytes());
    data.push(0);
    data.extend_from_slice(client_id.as_bytes());
    data.push(0);
    data.extend_from_slice(server_id.as_bytes());
    data.push(0);
    data.extend_from_slice(nonce.as_bytes());
    data
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }

    let mut diff = 0u8;
    for (a, b) in left.iter().zip(right.iter()) {
        diff |= a ^ b;
    }
    diff == 0
}

fn auth_proof(
    token: &str,
    role: &str,
    client_id: &str,
    server_id: &str,
    nonce: &str,
) -> io::Result<String> {
    let mut mac = HmacSha256::new_from_slice(token.as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid HMAC key"))?;
    mac.update(&auth_payload(role, client_id, server_id, nonce));
    let bytes = mac.finalize().into_bytes();

    Ok(bytes.iter().map(|byte| format!("{:02x}", *byte)).collect())
}

pub fn authenticate_client(
    stream: &mut TcpStream,
    local_device_id: &str,
    remote_device_id: &str,
    token: &str,
) -> io::Result<()> {
    if token.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "access token must not be empty",
        ));
    }

    let nonce = match receive_message(stream)? {
        Message::AuthChallenge { nonce } => nonce,
        Message::Error { message } => {
            return Err(io::Error::new(io::ErrorKind::InvalidData, message));
        }
        other => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("expected auth challenge, got: {other:?}"),
            ));
        }
    };

    let proof = auth_proof(
        token,
        "client",
        local_device_id,
        remote_device_id,
        &nonce,
    )?;
    send_message(stream, &Message::AuthResponse { proof })?;

    let server_proof = match receive_message(stream)? {
        Message::AuthResponse { proof } => proof,
        Message::Error { message } => {
            return Err(io::Error::new(io::ErrorKind::InvalidData, message));
        }
        other => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("expected auth response, got: {other:?}"),
            ));
        }
    };

    let expected = auth_proof(
        token,
        "server",
        local_device_id,
        remote_device_id,
        &nonce,
    )?;

    if !constant_time_eq(server_proof.as_bytes(), expected.as_bytes()) {
        let _ = send_message(
            stream,
            &Message::Error {
                message: "server authentication failed".to_string(),
            },
        );
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "server authentication failed",
        ));
    }

    Ok(())
}

pub fn authenticate_server(
    stream: &mut TcpStream,
    local_device_id: &str,
    remote_device_id: &str,
    token: &str,
) -> io::Result<()> {
    if token.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "access token must not be empty",
        ));
    }

    let nonce = uuid::Uuid::new_v4().to_string();
    send_message(stream, &Message::AuthChallenge { nonce: nonce.clone() })?;

    let client_proof = match receive_message(stream)? {
        Message::AuthResponse { proof } => proof,
        Message::Error { message } => {
            return Err(io::Error::new(io::ErrorKind::InvalidData, message));
        }
        other => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("expected auth response, got: {other:?}"),
            ));
        }
    };

    let expected_client = auth_proof(
        token,
        "client",
        remote_device_id,
        local_device_id,
        &nonce,
    )?;

    if !constant_time_eq(client_proof.as_bytes(), expected_client.as_bytes()) {
        let _ = send_message(
            stream,
            &Message::Error {
                message: "authentication failed".to_string(),
            },
        );
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "authentication failed",
        ));
    }

    let server_proof = auth_proof(
        token,
        "server",
        remote_device_id,
        local_device_id,
        &nonce,
    )?;
    send_message(
        stream,
        &Message::AuthResponse {
            proof: server_proof,
        },
    )?;

    Ok(())
}

pub fn authenticated_handshake_client(
    stream: &mut TcpStream,
    local_device_id: &str,
    token: &str,
) -> io::Result<String> {
    if token.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "access token must not be empty",
        ));
    }

    let remote_device_id = handshake_client(stream, local_device_id)?;
    authenticate_client(stream, local_device_id, &remote_device_id, token)?;
    Ok(remote_device_id)
}

pub fn authenticated_handshake_server(
    stream: &mut TcpStream,
    local_device_id: &str,
    token: &str,
) -> io::Result<String> {
    if token.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "access token must not be empty",
        ));
    }

    let remote_device_id = handshake_server(stream, local_device_id)?;
    authenticate_server(stream, local_device_id, &remote_device_id, token)?;
    Ok(remote_device_id)
}

pub fn exchange_manifests_client(
    stream: &mut TcpStream,
    local_manifest: &Manifest,
) -> io::Result<Manifest> {
    send_message(
        stream,
        &Message::Manifest {
            manifest: local_manifest.clone(),
        },
    )?;

    match receive_message(stream)? {
        Message::Manifest { manifest } => Ok(merge_manifests(local_manifest, &manifest)),
        Message::Error { message } => Err(io::Error::new(io::ErrorKind::InvalidData, message)),
        other => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unexpected message: {other:?}"),
        )),
    }
}

pub fn exchange_manifests_server(
    stream: &mut TcpStream,
    local_manifest: &Manifest,
) -> io::Result<Manifest> {
    let remote_manifest = match receive_message(stream)? {
        Message::Manifest { manifest } => manifest,
        Message::Error { message } => {
            return Err(io::Error::new(io::ErrorKind::InvalidData, message));
        }
        other => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unexpected message: {other:?}"),
            ));
        }
    };

    send_message(
        stream,
        &Message::Manifest {
            manifest: local_manifest.clone(),
        },
    )?;

    Ok(merge_manifests(local_manifest, &remote_manifest))
}

fn missing_object_hashes(
    manifest: &Manifest,
    store: &ObjectStore,
) -> io::Result<Vec<String>> {
    let mut hashes = BTreeSet::new();

    for entry in &manifest.files {
        let Some(content) = &entry.content else {
            continue;
        };

        if !is_valid_sha256(&content.sha256) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("invalid object hash in manifest: {}", content.sha256),
            ));
        }

        if !store.contains(&content.sha256) {
            hashes.insert(content.sha256.clone());
        }
    }

    Ok(hashes.into_iter().collect())
}

fn send_requested_objects<W: Write>(
    stream: &mut W,
    store: &ObjectStore,
    hashes: &[String],
) -> io::Result<()> {
    for hash in hashes {
        if !is_valid_sha256(hash) || !store.contains(hash) {
            let message = format!("requested object is not available: {hash}");
            let _ = send_message(stream, &Message::Error { message: message.clone() });
            return Err(io::Error::new(io::ErrorKind::NotFound, message));
        }
    }

    for hash in hashes {
        let path = store.object_path(hash);
        let mut file = File::open(&path)?;
        let size = file.metadata()?.len();

        send_message(
            stream,
            &Message::Object {
                sha256: hash.clone(),
                size,
            },
        )?;

        let copied = io::copy(&mut file, stream)?;
        if copied != size {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                format!("object changed while it was being sent: {hash}"),
            ));
        }
    }

    send_message(stream, &Message::ObjectsDone)
}

fn receive_requested_objects<R: Read>(
    stream: &mut R,
    store: &ObjectStore,
    requested: &[String],
) -> io::Result<()> {
    let mut remaining: BTreeSet<String> = requested.iter().cloned().collect();

    loop {
        match receive_message(stream)? {
            Message::Object { sha256, size } => {
                if !remaining.remove(&sha256) {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("unexpected object received: {sha256}"),
                    ));
                }

                store.put_verified_reader(stream, &sha256, size)?;
            }
            Message::ObjectsDone => {
                if remaining.is_empty() {
                    return Ok(());
                }

                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    format!("{} requested objects were not received", remaining.len()),
                ));
            }
            Message::Error { message } => {
                return Err(io::Error::new(io::ErrorKind::InvalidData, message));
            }
            other => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("unexpected message while receiving objects: {other:?}"),
                ));
            }
        }
    }
}

pub fn exchange_missing_objects_client(
    stream: &mut TcpStream,
    merged_manifest: &Manifest,
    store: &ObjectStore,
) -> io::Result<()> {
    let client_needs = missing_object_hashes(merged_manifest, store)?;

    send_message(
        stream,
        &Message::NeedObjects {
            hashes: client_needs.clone(),
        },
    )?;
    receive_requested_objects(stream, store, &client_needs)?;

    let server_needs = match receive_message(stream)? {
        Message::NeedObjects { hashes } => hashes,
        Message::Error { message } => {
            return Err(io::Error::new(io::ErrorKind::InvalidData, message));
        }
        other => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unexpected message while waiting for object request: {other:?}"),
            ));
        }
    };

    send_requested_objects(stream, store, &server_needs)
}

pub fn exchange_missing_objects_server(
    stream: &mut TcpStream,
    merged_manifest: &Manifest,
    store: &ObjectStore,
) -> io::Result<()> {
    let server_needs = missing_object_hashes(merged_manifest, store)?;

    let client_needs = match receive_message(stream)? {
        Message::NeedObjects { hashes } => hashes,
        Message::Error { message } => {
            return Err(io::Error::new(io::ErrorKind::InvalidData, message));
        }
        other => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unexpected message while waiting for object request: {other:?}"),
            ));
        }
    };

    send_requested_objects(stream, store, &client_needs)?;

    send_message(
        stream,
        &Message::NeedObjects {
            hashes: server_needs.clone(),
        },
    )?;

    receive_requested_objects(stream, store, &server_needs)
}

#[cfg(test)]
mod tests {
    use super::{
        authenticated_handshake_client, authenticated_handshake_server,
        exchange_manifests_client, exchange_manifests_server, exchange_missing_objects_client,
        exchange_missing_objects_server, handshake_client, handshake_server,
    };
    use crate::index_directory;
    use crate::protocol::{receive_message, send_message, Message, PROTOCOL_VERSION};
    use crate::sha256_file;
    use crate::store::ObjectStore;
    use crate::version::VersionVector;
    use crate::{ContentRef, FileEntry, Manifest, MANIFEST_SCHEMA_VERSION};
    use std::net::{TcpListener, TcpStream};
    use std::thread;
    use tempfile::tempdir;

    const HASH_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const HASH_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    fn manifest_with(path: &str, hash: &str) -> Manifest {
        let mut version = VersionVector::new();
        version.increment("test-device");

        Manifest {
            schema_version: MANIFEST_SCHEMA_VERSION,
            files: vec![FileEntry {
                path: path.to_string(),
                version,
                content: Some(ContentRef {
                    size: 1,
                    sha256: hash.to_string(),
                }),
            }],
        }
    }

    #[test]
    fn handshake_exchanges_device_ids() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();

        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            handshake_server(&mut stream, "server-device").unwrap()
        });

        let mut client_stream = TcpStream::connect(address).unwrap();
        let remote_from_client = handshake_client(&mut client_stream, "client-device").unwrap();

        assert_eq!(remote_from_client, "server-device");
        assert_eq!(server.join().unwrap(), "client-device");
    }

    #[test]
    fn handshake_rejects_unsupported_protocol_version() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();

        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            handshake_server(&mut stream, "server-device")
        });

        let mut client_stream = TcpStream::connect(address).unwrap();
        send_message(
            &mut client_stream,
            &Message::Hello {
                protocol_version: PROTOCOL_VERSION + 1,
                device_id: "client-device".to_string(),
            },
        )
        .unwrap();

        let reply = receive_message(&mut client_stream).unwrap();
        assert_eq!(
            reply,
            Message::Error {
                message: format!("unsupported protocol version: {}", PROTOCOL_VERSION + 1)
            }
        );
        assert!(server.join().unwrap().is_err());
    }

    #[test]
    fn authenticated_handshake_accepts_matching_token() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();

        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            authenticated_handshake_server(&mut stream, "server-device", "shared-token").unwrap()
        });

        let mut client_stream = TcpStream::connect(address).unwrap();
        let remote = authenticated_handshake_client(
            &mut client_stream,
            "client-device",
            "shared-token",
        )
        .unwrap();

        assert_eq!(remote, "server-device");
        assert_eq!(server.join().unwrap(), "client-device");
    }

    #[test]
    fn authenticated_handshake_rejects_wrong_token() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();

        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            authenticated_handshake_server(&mut stream, "server-device", "server-token")
        });

        let mut client_stream = TcpStream::connect(address).unwrap();
        assert!(authenticated_handshake_client(
            &mut client_stream,
            "client-device",
            "client-token",
        )
        .is_err());
        assert!(server.join().unwrap().is_err());
    }

    #[test]
    fn manifest_exchange_merges_both_sides() {
        let client_manifest = manifest_with("client.txt", HASH_A);
        let server_manifest = manifest_with("server.txt", HASH_B);

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();

        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            handshake_server(&mut stream, "server-device").unwrap();
            exchange_manifests_server(&mut stream, &server_manifest).unwrap()
        });

        let mut client_stream = TcpStream::connect(address).unwrap();
        let remote_device = handshake_client(&mut client_stream, "client-device").unwrap();
        assert_eq!(remote_device, "server-device");

        let client_merged =
            exchange_manifests_client(&mut client_stream, &client_manifest).unwrap();
        let server_merged = server.join().unwrap();

        assert_eq!(client_merged, server_merged);
        assert_eq!(client_merged.files.len(), 2);
        assert!(client_merged.files.iter().any(|e| e.path == "client.txt"));
        assert!(client_merged.files.iter().any(|e| e.path == "server.txt"));
    }

    #[test]
    fn object_exchange_transfers_missing_objects() {
        let client_dir = tempdir().unwrap();
        let server_dir = tempdir().unwrap();
        let client_store_dir = tempdir().unwrap();
        let server_store_dir = tempdir().unwrap();

        std::fs::write(client_dir.path().join("client.txt"), b"client content").unwrap();
        std::fs::write(server_dir.path().join("server.txt"), b"server content").unwrap();

        let client_manifest =
            index_directory(client_dir.path(), client_store_dir.path()).unwrap();
        let server_manifest =
            index_directory(server_dir.path(), server_store_dir.path()).unwrap();
        let client_store = ObjectStore::new(client_store_dir.path());

        let server_store_path = server_store_dir.path().to_path_buf();
        let server_manifest_for_thread = server_manifest.clone();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();

        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let server_store = ObjectStore::new(&server_store_path);

            assert_eq!(
                handshake_server(&mut stream, "server-device").unwrap(),
                "client-device"
            );

            let server_merged =
                exchange_manifests_server(&mut stream, &server_manifest_for_thread).unwrap();
            exchange_missing_objects_server(&mut stream, &server_merged, &server_store).unwrap();

            server_merged
        });

        let mut client_stream = TcpStream::connect(address).unwrap();
        let remote_device = handshake_client(&mut client_stream, "client-device").unwrap();
        assert_eq!(remote_device, "server-device");

        let client_merged =
            exchange_manifests_client(&mut client_stream, &client_manifest).unwrap();
        exchange_missing_objects_client(&mut client_stream, &client_merged, &client_store)
            .unwrap();

        let server_merged = server.join().unwrap();
        assert_eq!(client_merged, server_merged);

        let client_hash = sha256_file(&client_dir.path().join("client.txt")).unwrap();
        let server_hash = sha256_file(&server_dir.path().join("server.txt")).unwrap();

        assert!(client_store.contains(&client_hash));
        assert!(client_store.contains(&server_hash));

        let server_store = ObjectStore::new(server_store_dir.path());
        assert!(server_store.contains(&client_hash));
        assert!(server_store.contains(&server_hash));

        assert_eq!(
            std::fs::read(client_store.object_path(&server_hash)).unwrap(),
            b"server content"
        );
        assert_eq!(
            std::fs::read(server_store.object_path(&client_hash)).unwrap(),
            b"client content"
        );
    }
}