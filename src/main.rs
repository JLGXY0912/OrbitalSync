use orbitalsync::sync::{sync_client_on_stream, sync_server_on_stream};
use orbitalsync::{index_directory, scan_directory};
use std::env;
use std::net::{TcpListener, TcpStream};
use std::path::Path;

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();

    if let Err(err) = run(args) {
        eprintln!("{err}");
        std::process::exit(1);
    }
}

fn run(args: Vec<String>) -> Result<(), Box<dyn std::error::Error>> {
    match args.as_slice() {
        [dir] => {
            let manifest = scan_directory(Path::new(dir.as_str()))?;
            println!("{}", serde_json::to_string_pretty(&manifest)?);
        }
        [dir, store] => {
            let manifest =
                index_directory(Path::new(dir.as_str()), Path::new(store.as_str()))?;
            println!("{}", serde_json::to_string_pretty(&manifest)?);
        }
        [command, dir, store, address] if command.as_str() == "sync" => {
            let mut stream = TcpStream::connect(address.as_str())?;
            let manifest =
                sync_client_on_stream(&mut stream, Path::new(dir.as_str()), Path::new(store.as_str()))?;
            eprintln!("sync complete: {} manifest entries", manifest.files.len());
        }
        [command, dir, store, address] if command.as_str() == "serve" => {
            let listener = TcpListener::bind(address.as_str())?;
            let actual_address = listener.local_addr()?;
            eprintln!("listening on {actual_address}");

            let (mut stream, peer) = listener.accept()?;
            eprintln!("connected: {peer}");

            let manifest =
                sync_server_on_stream(&mut stream, Path::new(dir.as_str()), Path::new(store.as_str()))?;
            eprintln!("sync complete: {} manifest entries", manifest.files.len());
        }
        _ => {
            eprintln!("usage:");
            eprintln!("  orbitalsync <directory>");
            eprintln!("  orbitalsync <directory> <store-directory>");
            eprintln!("  orbitalsync sync <directory> <store-directory> <remote-address>");
            eprintln!("  orbitalsync serve <directory> <store-directory> <listen-address>");
            std::process::exit(1);
        }
    }

    Ok(())
}