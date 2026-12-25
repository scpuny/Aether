fn main() {
    // Re-embed the frontend whenever the Vite output changes.
    println!("cargo:rerun-if-changed=../../ui/dist");
    tauri_build::build()
}
