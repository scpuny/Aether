#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if let Err(err) = aether_desktop::run() {
        eprintln!("Aether error: {err:#}");
        std::process::exit(1);
    }
}
