//! fm-cli: headless file analysis.
//! Usage: fm-cli [path]   (default: current directory)

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

fn main() {
    let root = std::env::args_os()
        .nth(1)
        .map_or_else(|| PathBuf::from("."), PathBuf::from);

    let started = Instant::now();
    let report = match fm_core::scan_report(&root, &AtomicBool::new(false)) {
        Ok(report) => report,
        Err(e) => {
            eprintln!("scan failed for {}: {e}", root.display());
            std::process::exit(1);
        }
    };
    let elapsed = started.elapsed();
    let tree = report.root;
    if report.issue_count > 0 {
        eprintln!(
            "Incomplete scan: {} filesystem errors (showing {})",
            report.issue_count,
            report.issues.len()
        );
        for issue in report.issues {
            eprintln!("  {}: {}", issue.path.display(), issue.message);
        }
    }

    println!("path:        {}", tree.path.display());
    println!(
        "total size:  {} ({} bytes)",
        fm_core::human_size(tree.size),
        tree.size
    );
    println!("files:       {}", tree.file_count());
    println!("dirs:        {}", tree.dir_count());
    println!("scan time:   {:.3}s", elapsed.as_secs_f64());
    println!();
    println!("top 15 largest directories:");
    for (path, size) in fm_core::largest_dirs(&tree, 15) {
        println!("  {:>10}  {}", fm_core::human_size(size), path.display());
    }
}
