use std::ffi::OsString;
use std::path::PathBuf;

use fm_core::disk::{
    self, Smartctl, BENCHMARK_DESCRIPTION, BENCHMARK_FILE_MIB, BENCHMARK_RANDOM_OPERATIONS,
};

pub fn handle(mut args: impl Iterator<Item = OsString>) -> Option<i32> {
    if args.next()?.as_os_str() != "disk" {
        return None;
    }
    let action = args.next()?;
    let result = match action.to_str()? {
        "health" => match args.next() {
            None => health(),
            Some(_) => Err("Usage: fm-cli disk health".into()),
        },
        "benchmark" => {
            let directory = args
                .next()
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."));
            if args.next().is_some() {
                Err("Usage: fm-cli disk benchmark [directory]".into())
            } else {
                benchmark(directory)
            }
        }
        _ => return None,
    };
    Some(match result {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("fm-cli: {error}");
            1
        }
    })
}

fn health() -> Result<(), Box<dyn std::error::Error>> {
    let smartctl = Smartctl::find()?;
    let discovery = smartctl.discover()?;
    for message in discovery.messages {
        eprintln!("{message}");
    }
    if discovery.drives.is_empty() {
        return Err("No SMART devices found. Check the drive connection, controller support, and device access permissions.".into());
    }
    let mut unreadable = false;
    for drive in discovery.drives {
        println!(
            "{} ({})",
            drive.name,
            drive.protocol.as_deref().unwrap_or("unknown protocol")
        );
        match smartctl.read(&drive) {
            Ok(health) => {
                println!(
                    "  SMART: {}{}",
                    health.status,
                    if health.incomplete {
                        " (partial data)"
                    } else {
                        ""
                    }
                );
                for (label, value) in health.readings {
                    println!("  {label}: {value}");
                }
                for attribute in health.attributes {
                    println!(
                        "  #{:03} {:30} value {:>3} worst {:>3} threshold {:>3} raw {} {}",
                        attribute.id,
                        attribute.name,
                        attribute
                            .value
                            .map_or_else(|| "–".into(), |v| v.to_string()),
                        attribute
                            .worst
                            .map_or_else(|| "–".into(), |v| v.to_string()),
                        attribute
                            .thresh
                            .map_or_else(|| "–".into(), |v| v.to_string()),
                        attribute.raw().unwrap_or("–"),
                        attribute.when_failed.as_deref().unwrap_or(""),
                    );
                }
                for message in health.messages {
                    println!("  {message}");
                }
            }
            Err(error) => {
                unreadable = true;
                eprintln!("  SMART unavailable: {error}");
            }
        }
    }
    if unreadable {
        return Err("One or more devices could not be read.".into());
    }
    Ok(())
}

fn benchmark(directory: PathBuf) -> Result<(), Box<dyn std::error::Error>> {
    let result = disk::benchmark(&directory)
        .map_err(|error| format!("Benchmark failed for {}: {error}", directory.display()))?;
    println!("Directory: {}", result.directory.display());
    println!("Temporary file: {BENCHMARK_FILE_MIB} MiB, {BENCHMARK_RANDOM_OPERATIONS} random operations per direction");
    println!("{BENCHMARK_DESCRIPTION}");
    println!(
        "Sequential 1 MiB   read {:>10.1} MiB/s   write {:>10.1} MiB/s",
        result.sequential_read.mib_per_second(),
        result.sequential_write.mib_per_second(),
    );
    println!(
        "Random 4 KiB       read {:>10.1} MiB/s   write {:>10.1} MiB/s",
        result.random_read.mib_per_second(),
        result.random_write.mib_per_second(),
    );
    println!(
        "                   read {:>10.0} IOPS    write {:>10.0} IOPS",
        result.random_read.iops(),
        result.random_write.iops(),
    );
    Ok(())
}
