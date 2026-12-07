//! fm-cli: headless proof of fm-core.
//! Usage: fm-cli [path]   (default: current directory)

mod disk;

use std::path::PathBuf;
use std::time::Instant;

fn main() {
    if let Some(code) = disk::handle(std::env::args_os().skip(1)) {
        std::process::exit(code);
    }

    let arg = std::env::args().nth(1).unwrap_or_else(|| ".".to_string());
    let root = PathBuf::from(&arg);

    let started = Instant::now();
    let tree = match fm_core::scan(&root) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("scan failed for {}: {e}", root.display());
            std::process::exit(1);
        }
    };
    let elapsed = started.elapsed();

    println!("path:        {}", tree.path.display());
    println!("total size:  {} ({} bytes)", fm_core::human_size(tree.size), tree.size);
    println!("files:       {}", tree.file_count());
    println!("dirs:        {}", tree.dir_count());
    println!("scan time:   {:.3}s", elapsed.as_secs_f64());
    println!();
    println!("top 15 largest directories:");
    for (path, size) in fm_core::largest_dirs(&tree, 15) {
        println!("  {:>10}  {}", fm_core::human_size(size), path.display());
    }
}
