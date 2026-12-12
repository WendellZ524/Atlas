use std::{env, io, path::PathBuf};

fn main() -> io::Result<()> {
    let mut args = env::args_os().skip(1);
    let parent = args.next().map(PathBuf::from).unwrap_or_else(env::temp_dir);
    if args.next().is_some() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "usage: sibling_copy_check [existing fixture parent directory]",
        ));
    }
    atlas_rust::transfer::sibling::run_check(&parent)
}
