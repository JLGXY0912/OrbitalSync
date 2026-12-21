use orbitalsync::config::{self, Share};
use orbitalsync::node;
use orbitalsync::sync::{sync_client_on_stream, sync_server_on_stream};
use orbitalsync::{index_directory, load_or_create_device_id, scan_directory};
use std::env;
use std::io;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();

    if let Err(err) = run(args) {
        eprintln!("{err}");
        std::process::exit(1);
    }
}

fn run(args: Vec<String>) -> Result<(), Box<dyn std::error::Error>> {
    if args.first().map(String::as_str) == Some("share") {
        return run_share_command(&args[1..]);
    }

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
        [command, dir, store, address, token] if command.as_str() == "sync" => {
            let mut stream = TcpStream::connect(address.as_str())?;
            let manifest = sync_client_on_stream(
                &mut stream,
                Path::new(dir.as_str()),
                Path::new(store.as_str()),
                token,
            )?;
            eprintln!("sync complete: {} manifest entries", manifest.files.len());
        }
        [command, dir, store, address, token] if command.as_str() == "serve" => {
            let listener = TcpListener::bind(address.as_str())?;
            let actual_address = listener.local_addr()?;
            eprintln!("listening on {actual_address}");

            let (mut stream, peer) = listener.accept()?;
            eprintln!("connected: {peer}");

            let manifest = sync_server_on_stream(
                &mut stream,
                Path::new(dir.as_str()),
                Path::new(store.as_str()),
                token,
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

fn run_share_command(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let config_dir = config::default_config_dir()?;
    let mut config = config::load_or_create_config(&config_dir)?;

    match args {
        [action, name, directory, store] if action.as_str() == "add" => {
            let share_id = config::generate_share_id();
            let access_token = config::generate_access_token();
            let share = make_share(
                share_id,
                access_token,
                name.as_str(),
                directory.as_str(),
                store.as_str(),
            )?;

            config.add_share(share.clone())?;
            config::save_config(&config_dir, &config)?;

            println!("share added: {}", share.share_id);
            println!("access-token: {}", share.access_token);
            println!("name: {}", share.name);
            println!("directory: {}", share.root.display());
            println!("store: {}", share.store_root.display());
        }
        [action, share_id, access_token, name, directory, store]
            if action.as_str() == "join" =>
        {
            let share = make_share(
                share_id.to_string(),
                access_token.to_string(),
                name.as_str(),
                directory.as_str(),
                store.as_str(),
            )?;

            config.add_share(share.clone())?;
            config::save_config(&config_dir, &config)?;

            println!("share joined: {}", share.share_id);
            println!("name: {}", share.name);
            println!("directory: {}", share.root.display());
            println!("store: {}", share.store_root.display());
        }
        [action] if action.as_str() == "list" => {
            println!("config: {}", config::config_file(&config_dir).display());
            println!("device-id: {}", config.device_id);
            println!("shares: {}", config.shares.len());

            for share in &config.shares {
                println!("{}", share.share_id);
                println!("  access-token: {}", share.access_token);
                println!("  name: {}", share.name);
                println!("  directory: {}", share.root.display());
                println!("  store: {}", share.store_root.display());
            }
        }
        [action, share_id] if action.as_str() == "remove" => {
            if !config.remove_share(share_id) {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("share not found: {share_id}"),
                )
                .into());
            }

            config::save_config(&config_dir, &config)?;
            println!("share removed: {share_id}");
        }
        _ => {
            return Err(share_usage("invalid share command").into());
        }
    }

    Ok(())
}

fn make_share(
    share_id: String,
    access_token: String,
    name: &str,
    directory: &str,
    store: &str,
) -> io::Result<Share> {
    let root = absolute_path(Path::new(directory))?;

    if !root.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("not a directory: {}", root.display()),
        ));
    }

    let store_root = absolute_path(Path::new(store))?;

    Ok(Share {
        share_id,
        access_token,
        name: name.to_string(),
        root,
        store_root,
    })
}

fn absolute_path(path: &Path) -> io::Result<PathBuf> {
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        Ok(env::current_dir()?.join(path))
    }
}

fn run_node_command(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let mut positional: Vec<&str> = Vec::new();
    let mut tcp_port = node::DEFAULT_TCP_PORT;
    let mut udp_port = node::DEFAULT_UDP_PORT;
    let mut announce_targets: Vec<SocketAddr> = Vec::new();
    let mut token_from_cli: Option<String> = None;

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
            "--token" => {
                i += 1;
                let value = args
                    .get(i)
                    .ok_or_else(|| node_usage("missing value for --token"))?;
                token_from_cli = Some(value.to_string());
            }
            value if value.starts_with("--") => {
                return Err(node_usage(&format!("unknown option: {value}")).into());
            }
            value => positional.push(value),
        }
        i += 1;
    }

    if tcp_port == 0 || udp_port == 0 {
        return Err(node_usage("ports must be non-zero").into());
    }

    let (root, store_root, share_id, device_id, access_token) = if positional.len() == 1 {
        let configured_share_id = positional[0];
        let config_dir = config::default_config_dir()?;
        let config = config::load_or_create_config(&config_dir)?;
        let share = config
            .find_share(configured_share_id)
            .cloned()
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("share not configured: {configured_share_id}"),
                )
            })?;

        let access_token = token_from_cli.unwrap_or(share.access_token);

        (
            share.root,
            share.store_root,
            share.share_id,
            config.device_id,
            access_token,
        )
    } else if positional.len() == 3 {
        let root = PathBuf::from(positional[0]);
        let store_root = PathBuf::from(positional[1]);
        let share_id = positional[2].to_string();
        let device_id = load_or_create_device_id(&store_root)?;
        let access_token = token_from_cli
            .ok_or_else(|| node_usage("manual node mode requires --token"))?;

        (root, store_root, share_id, device_id, access_token)
    } else {
        return Err(node_usage(
            "expected either <share-id> or <directory> <store-directory> <share-id>",
        )
        .into());
    };

    if access_token.is_empty() {
        return Err(node_usage("access token must not be empty").into());
    }

    node::run_node(
        &root,
        &store_root,
        &share_id,
        &device_id,
        &access_token,
        tcp_port,
        udp_port,
        &announce_targets,
    )?;

    Ok(())
}

fn share_usage(message: &str) -> io::Error {
    eprintln!("share: {message}");
    eprintln!("usage:");
    eprintln!("  orbitalsync share add <name> <directory> <store-directory>");
    eprintln!(
        "  orbitalsync share join <share-id> <access-token> <name> <directory> <store-directory>"
    );
    eprintln!("  orbitalsync share list");
    eprintln!("  orbitalsync share remove <share-id>");
    io::Error::new(io::ErrorKind::InvalidInput, message.to_string())
}

fn node_usage(message: &str) -> io::Error {
    eprintln!("node: {message}");
    eprintln!("usage:");
    eprintln!(
        "  orbitalsync node <share-id> [--token TOKEN] \
         [--tcp-port N] [--udp-port N] [--announce ADDR:PORT]"
    );
    eprintln!(
        "  orbitalsync node <directory> <store-directory> <share-id> --token TOKEN \
         [--tcp-port N] [--udp-port N] [--announce ADDR:PORT]"
    );
    io::Error::new(io::ErrorKind::InvalidInput, message.to_string())
}

fn print_usage() {
    eprintln!("usage:");
    eprintln!("  orbitalsync <directory>");
    eprintln!("  orbitalsync <directory> <store-directory>");
    eprintln!(
        "  orbitalsync sync <directory> <store-directory> <remote-address> <access-token>"
    );
    eprintln!(
        "  orbitalsync serve <directory> <store-directory> <listen-address> <access-token>"
    );
    eprintln!("  orbitalsync share add <name> <directory> <store-directory>");
    eprintln!(
        "  orbitalsync share join <share-id> <access-token> <name> <directory> <store-directory>"
    );
    eprintln!("  orbitalsync share list");
    eprintln!("  orbitalsync share remove <share-id>");
    eprintln!(
        "  orbitalsync node <share-id> [--token TOKEN] \
         [--tcp-port N] [--udp-port N] [--announce ADDR:PORT]"
    );
    eprintln!(
        "  orbitalsync node <directory> <store-directory> <share-id> --token TOKEN \
         [--tcp-port N] [--udp-port N] [--announce ADDR:PORT]"
    );
}