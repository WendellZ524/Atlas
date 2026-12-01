fn main() {
    if let Err(e) = atlas_rust::commands::run(std::env::args_os().skip(1).collect(), false) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
