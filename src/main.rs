use orbitalsync::scan_directory;
use std::env;
use std::path::Path;

fn main() {
    let dir = env::args().nth(1).unwrap_or_else(|| {
        eprintln!("usage: orbitalsync <directory>");
        std::process::exit(1);
    });

    let manifest = match scan_directory(Path::new(&dir)) {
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