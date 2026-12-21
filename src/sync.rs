use crate::apply::apply_manifest;
use crate::net::{
    authenticated_handshake_client, authenticated_handshake_server,
    exchange_manifests_client, exchange_manifests_server, exchange_missing_objects_client,
    exchange_missing_objects_server,
};
use crate::store::ObjectStore;
use crate::{index_directory, load_or_create_device_id, save_manifest, Manifest};
use std::io;
use std::net::TcpStream;
use std::path::Path;

pub fn sync_client_on_stream(
    stream: &mut TcpStream,
    root: &Path,
    store_root: &Path,
    access_token: &str,
) -> io::Result<Manifest> {
    let device_id = load_or_create_device_id(store_root)?;
    sync_client_on_stream_with_device_id(stream, root, store_root, &device_id, access_token)
}

pub fn sync_client_on_stream_with_device_id(
    stream: &mut TcpStream,
    root: &Path,
    store_root: &Path,
    device_id: &str,
    access_token: &str,
) -> io::Result<Manifest> {
    let local_manifest = index_directory(root, store_root)?;

    authenticated_handshake_client(stream, device_id, access_token)?;
    let merged_manifest = exchange_manifests_client(stream, &local_manifest)?;

    let store = ObjectStore::new(store_root);
    exchange_missing_objects_client(stream, &merged_manifest, &store)?;

    apply_manifest(root, &merged_manifest, &store)?;
    save_manifest(&store_root.join("manifest.json"), &merged_manifest)?;

    Ok(merged_manifest)
}

pub fn sync_server_on_stream(
    stream: &mut TcpStream,
    root: &Path,
    store_root: &Path,
    access_token: &str,
) -> io::Result<Manifest> {
    let device_id = load_or_create_device_id(store_root)?;
    sync_server_on_stream_with_device_id(stream, root, store_root, &device_id, access_token)
}

pub fn sync_server_on_stream_with_device_id(
    stream: &mut TcpStream,
    root: &Path,
    store_root: &Path,
    device_id: &str,
    access_token: &str,
) -> io::Result<Manifest> {
    let local_manifest = index_directory(root, store_root)?;

    authenticated_handshake_server(stream, device_id, access_token)?;
    let merged_manifest = exchange_manifests_server(stream, &local_manifest)?;

    let store = ObjectStore::new(store_root);
    exchange_missing_objects_server(stream, &merged_manifest, &store)?;

    apply_manifest(root, &merged_manifest, &store)?;
    save_manifest(&store_root.join("manifest.json"), &merged_manifest)?;

    Ok(merged_manifest)
}

#[cfg(test)]
mod tests {
    use super::{sync_client_on_stream, sync_server_on_stream};
    use crate::load_manifest;
    use std::fs;
    use std::net::{TcpListener, TcpStream};
    use std::thread;
    use tempfile::tempdir;

    #[test]
    fn two_nodes_converge_over_tcp() {
        let client_dir = tempdir().unwrap();
        let server_dir = tempdir().unwrap();
        let client_store_dir = tempdir().unwrap();
        let server_store_dir = tempdir().unwrap();

        fs::write(client_dir.path().join("from-client.txt"), b"client").unwrap();
        fs::write(server_dir.path().join("from-server.txt"), b"server").unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();

        let server_root = server_dir.path().to_path_buf();
        let server_store_root = server_store_dir.path().to_path_buf();

        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            sync_server_on_stream(
                &mut stream,
                &server_root,
                &server_store_root,
                "test-access-token",
            )
            .unwrap()
        });

        let mut client_stream = TcpStream::connect(address).unwrap();
        let client_merged = sync_client_on_stream(
            &mut client_stream,
            client_dir.path(),
            client_store_dir.path(),
            "test-access-token",
        )
        .unwrap();

        let server_merged = server.join().unwrap();
        assert_eq!(client_merged, server_merged);
        assert_eq!(client_merged.files.len(), 2);

        assert_eq!(
            fs::read(client_dir.path().join("from-client.txt")).unwrap(),
            b"client"
        );
        assert_eq!(
            fs::read(client_dir.path().join("from-server.txt")).unwrap(),
            b"server"
        );
        assert_eq!(
            fs::read(server_dir.path().join("from-client.txt")).unwrap(),
            b"client"
        );
        assert_eq!(
            fs::read(server_dir.path().join("from-server.txt")).unwrap(),
            b"server"
        );

        let client_manifest =
            load_manifest(&client_store_dir.path().join("manifest.json")).unwrap();
        let server_manifest =
            load_manifest(&server_store_dir.path().join("manifest.json")).unwrap();

        assert_eq!(client_manifest, server_manifest);
        assert_eq!(client_manifest, client_merged);
    }
}