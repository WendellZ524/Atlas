#![windows_subsystem = "windows"]
fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let interactive = !args
        .first()
        .is_some_and(|s| s == "--mft-helper" || s == "--disk-info");
    if let Err(e) = atlas_rust::commands::run(args, true) {
        if interactive {
            atlas_rust::commands::show_error(&e);
        }
        std::process::exit(1);
    }
}
