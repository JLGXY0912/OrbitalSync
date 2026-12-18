use orbitalsync::node;
use orbitalsync::sync::{sync_client_on_stream, sync_server_on_stream};
use orbitalsync::{index_directory, scan_directory};
use std::env;
use std::io;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();

    if let Err(err) = run(args) {
        eprintln!("{err}");
        std::process::exit(1);
    }
}

fn run(args: Vec<String>) -> Result<(), Box<dyn std::error::Error>> {
    if args.first().map(String::as_str) == Some("node") {
        return run_node_command(&args[1..]);
    }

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
            let manifest = sync_client_on_stream(
                &mut stream,
                Path::new(dir.as_str()),
                Path::new(store.as_str()),
            )?;
            eprintln!("sync complete: {} manifest entries", manifest.files.len());
        }
        [command, dir, store, address] if command.as_str() == "serve" => {
            let listener = TcpListener::bind(address.as_str())?;
            let actual_address = listener.local_addr()?;
            eprintln!("listening on {actual_address}");

            let (mut stream, peer) = listener.accept()?;
            eprintln!("connected: {peer}");

            let manifest = sync_server_on_stream(
                &mut stream,
                Path::new(dir.as_str()),
                Path::new(store.as_str()),
            )?;
            eprintln!("sync complete: {} manifest entries", manifest.files.len());
        }
        _ => {
            print_usage();
            std::process::exit(1);
        }
    }

    Ok(())
}

fn run_node_command(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let mut positional: Vec<&str> = Vec::new();
    let mut tcp_port = node::DEFAULT_TCP_PORT;
    let mut udp_port = node::DEFAULT_UDP_PORT;
    let mut announce_targets: Vec<SocketAddr> = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--tcp-port" => {
                i += 1;
                let value = args
                    .get(i)
                    .ok_or_else(|| node_usage("missing value for --tcp-port"))?;
                tcp_port = value.parse::<u16>().map_err(|err| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!("invalid --tcp-port: {err}"),
                    )
                })?;
            }
            "--udp-port" => {
                i += 1;
                let value = args
                    .get(i)
                    .ok_or_else(|| node_usage("missing value for --udp-port"))?;
                udp_port = value.parse::<u16>().map_err(|err| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!("invalid --udp-port: {err}"),
                    )
                })?;
            }
            "--announce" => {
                i += 1;
                let value = args
                    .get(i)
                    .ok_or_else(|| node_usage("missing value for --announce"))?;
                let target = value.parse::<SocketAddr>().map_err(|err| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!("invalid --announce address: {err}"),
                    )
                })?;
                announce_targets.push(target);
            }
            value if value.starts_with("--") => {
                return Err(node_usage(&format!("unknown option: {value}")).into());
            }
            value => positional.push(value),
        }
        i += 1;
    }

    if positional.len() != 3 {
        return Err(node_usage("expected <directory> <store-directory> <share-id>").into());
    }

    if tcp_port == 0 || udp_port == 0 {
        return Err(node_usage("ports must be non-zero").into());
    }

    node::run_node(
        Path::new(positional[0]),
        Path::new(positional[1]),
        positional[2],
        tcp_port,
        udp_port,
        &announce_targets,
    )?;

    Ok(())
}

fn node_usage(message: &str) -> io::Error {
    eprintln!("node: {message}");
    eprintln!(
        "usage: orbitalsync node <directory> <store-directory> <share-id> \
         [--tcp-port N] [--udp-port N] [--announce ADDR:PORT]"
    );
    io::Error::new(io::ErrorKind::InvalidInput, message.to_string())
}

fn print_usage() {
    eprintln!("usage:");
    eprintln!("  orbitalsync <directory>");
    eprintln!("  orbitalsync <directory> <store-directory>");
    eprintln!("  orbitalsync sync <directory> <store-directory> <remote-address>");
    eprintln!("  orbitalsync serve <directory> <store-directory> <listen-address>");
    eprintln!(
        "  orbitalsync node <directory> <store-directory> <share-id> \
         [--tcp-port N] [--udp-port N] [--announce ADDR:PORT]"
    );
}