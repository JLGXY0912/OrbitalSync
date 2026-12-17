use orbitalsync::{index_directory, scan_directory};
use std::env;
use std::path::Path;

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();

    let (dir, store_dir) = match args.as_slice() {
        [dir] => (dir.as_str(), None),
        [dir, store] => (dir.as_str(), Some(store.as_str())),
        _ => {
            eprintln!("usage:");
            eprintln!("  orbitalsync <directory>");
            eprintln!("  orbitalsync <directory> <store-directory>");
            std::process::exit(1);
        }
    };

    let manifest = match store_dir {
        Some(store_dir) => index_directory(Path::new(dir), Path::new(store_dir)),
        None => scan_directory(Path::new(dir)),
    };

    let manifest = match manifest {
        Ok(manifest) => manifest,
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(1);
        }
    };

    match serde_json::to_string_pretty(&manifest) {
        Ok(json) => println!("{json}"),
        Err(err) => {
            eprintln!("json error: {err}");
            std::process::exit(1);
        }
    }
}