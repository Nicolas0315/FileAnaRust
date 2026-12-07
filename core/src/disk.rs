//! Read-only SMART inspection and bounded, buffered filesystem benchmarks.

use std::env;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::Value;

const SMART_TIMEOUT: Duration = Duration::from_secs(15);
const SMART_OUTPUT_LIMIT: u64 = 2 * 1024 * 1024;
const MIB: usize = 1024 * 1024;
const RANDOM_BLOCK_SIZE: usize = 4096;
pub const BENCHMARK_FILE_MIB: usize = 64;
pub const BENCHMARK_RANDOM_OPERATIONS: usize = 4096;
pub const BENCHMARK_DESCRIPTION: &str =
    "Buffered filesystem I/O (QD1). Reads can use the OS cache. Writes include a final file sync.";

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Drive {
    pub name: String,
    pub protocol: Option<String>,
    #[serde(rename = "type")]
    device_type: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HealthStatus {
    Passed,
    Warning,
    Failing,
    Unknown,
}

impl std::fmt::Display for HealthStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Passed => "Passed",
            Self::Warning => "Warning",
            Self::Failing => "Failing",
            Self::Unknown => "Unknown",
        })
    }
}

#[derive(Debug, PartialEq, Eq, Deserialize)]
pub struct AtaAttribute {
    pub id: u8,
    pub name: String,
    pub value: Option<u8>,
    pub worst: Option<u8>,
    pub thresh: Option<u8>,
    pub when_failed: Option<String>,
    raw: Option<AtaRaw>,
}

impl AtaAttribute {
    pub fn raw(&self) -> Option<&str> {
        self.raw.as_ref().map(|raw| raw.string.as_str())
    }
}

#[derive(Debug, PartialEq, Eq, Deserialize)]
struct AtaRaw {
    string: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct DriveHealth {
    pub status: HealthStatus,
    pub incomplete: bool,
    pub readings: Vec<(&'static str, String)>,
    pub attributes: Vec<AtaAttribute>,
    pub messages: Vec<String>,
}

#[derive(Debug)]
pub struct DriveDiscovery {
    pub drives: Vec<Drive>,
    pub messages: Vec<String>,
}

pub struct Smartctl {
    executable: PathBuf,
}

impl Smartctl {
    pub fn find() -> io::Result<Self> {
        let executable_name = if cfg!(windows) {
            "smartctl.exe"
        } else {
            "smartctl"
        };
        let mut directories = env::var_os("PATH")
            .map(|paths| env::split_paths(&paths).collect::<Vec<_>>())
            .unwrap_or_default();
        #[cfg(target_os = "macos")]
        directories.extend(
            [
                "/opt/homebrew/bin",
                "/opt/homebrew/sbin",
                "/usr/local/bin",
                "/usr/local/sbin",
            ]
            .map(PathBuf::from),
        );
        #[cfg(target_os = "linux")]
        directories.extend(["/usr/sbin", "/usr/local/sbin", "/usr/bin"].map(PathBuf::from));
        #[cfg(windows)]
        directories.extend(
            ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"]
                .into_iter()
                .filter_map(env::var_os)
                .map(|path| PathBuf::from(path).join("smartmontools").join("bin")),
        );
        let executable = directories
            .into_iter()
            .filter(|directory| directory.is_absolute())
            .map(|directory| directory.join(executable_name))
            .find(|path| path.is_file())
            .ok_or_else(|| io::Error::new(
                io::ErrorKind::NotFound,
                "smartctl was not found. Install smartmontools 7 or later and add smartctl to PATH.",
            ))?;
        Ok(Self { executable })
    }

    pub fn discover(&self) -> io::Result<DriveDiscovery> {
        let (status, json) = self.run(&["--json", "--scan-open"])?;
        let messages = messages(&json);
        if status != 0 {
            return Err(io::Error::other(format!(
                "SMART drive discovery failed (status {status}): {}",
                messages.join("; ")
            )));
        }
        let mut drives: Vec<Drive> = match json.get("devices") {
            Some(devices) => serde_json::from_value(devices.clone()).map_err(io::Error::other)?,
            None => Vec::new(),
        };
        drives.sort_by(|a, b| {
            a.name
                .cmp(&b.name)
                .then_with(|| a.device_type.cmp(&b.device_type))
        });
        drives.dedup();
        Ok(DriveDiscovery { drives, messages })
    }

    pub fn read(&self, drive: &Drive) -> io::Result<DriveHealth> {
        let mut args = vec![
            "--json=v",
            "--info",
            "--health",
            "--attributes",
            "--quietmode=noserial",
        ];
        let type_arg = drive
            .device_type
            .as_ref()
            .map(|kind| format!("--device={kind}"));
        args.extend(type_arg.as_deref());
        args.extend(["--", &drive.name]);
        let (status, json) = self.run(&args)?;
        parse_health(status, &json)
    }

    fn run(&self, args: &[&str]) -> io::Result<(i32, Value)> {
        // Files keep subprocess output from blocking the timeout loop on a full pipe.
        let mut stdout = tempfile::tempfile()?;
        let mut stderr = tempfile::tempfile()?;
        let mut command = Command::new(&self.executable);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(stdout.try_clone()?)
            .stderr(stderr.try_clone()?);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x08000000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = command.spawn()?;
        let start = Instant::now();
        let exit = loop {
            if let Some(exit) = child.try_wait()? {
                break exit;
            }
            if start.elapsed() >= SMART_TIMEOUT {
                let _ = child.kill();
                let _ = child.wait();
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "smartctl timed out after 15 seconds",
                ));
            }
            std::thread::sleep(Duration::from_millis(25));
        };
        let status = exit
            .code()
            .filter(|code| (0..=255).contains(code))
            .ok_or_else(|| io::Error::other(format!("smartctl exited unexpectedly ({exit})")))?;
        stdout.rewind()?;
        let mut output = Vec::new();
        stdout
            .take(SMART_OUTPUT_LIMIT + 1)
            .read_to_end(&mut output)?;
        if output.len() as u64 > SMART_OUTPUT_LIMIT {
            return Err(io::Error::other(
                "smartctl produced more than 2 MiB of output",
            ));
        }
        let json: Value = serde_json::from_slice(&output).map_err(|error| {
            let mut detail = Vec::new();
            let _ = stderr
                .rewind()
                .and_then(|()| stderr.take(512).read_to_end(&mut detail));
            let detail = String::from_utf8_lossy(&detail);
            io::Error::other(format!(
                "Invalid smartctl output (status {status}): {error} {}",
                detail.trim()
            ))
        })?;
        if !json["json_format_version"].is_array() || !json["smartctl"].is_object() {
            return Err(io::Error::other("Unrecognized smartctl JSON response"));
        }
        Ok((status, json))
    }
}

fn messages(json: &Value) -> Vec<String> {
    json["smartctl"]["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|message| message["string"].as_str().map(str::to_owned))
        .collect()
}

fn parse_health(exit: i32, json: &Value) -> io::Result<DriveHealth> {
    let mut messages = messages(json);
    if exit & 0b0000_0011 != 0 {
        return Err(io::Error::other(format!(
            "SMART access failed (status {exit}): {}",
            if messages.is_empty() {
                "Check drive support and device access permissions.".to_owned()
            } else {
                messages.join("; ")
            }
        )));
    }
    let incomplete = exit & 0b0000_0100 != 0;
    if incomplete {
        messages.push("Some SMART commands failed or returned incomplete data.".into());
    }
    let nvme = &json["nvme_smart_health_information_log"];
    let critical_warning = nvme["critical_warning"]
        .as_u64()
        .or_else(|| json["smart_status"]["nvme"]["value"].as_u64());
    let status = match json["smart_status"]["passed"].as_bool() {
        _ if exit & 0b0001_1000 != 0 || critical_warning.is_some_and(|value| value != 0) => {
            HealthStatus::Failing
        }
        Some(false) => HealthStatus::Failing,
        _ if exit & 0b1110_0000 != 0 => HealthStatus::Warning,
        Some(true) => HealthStatus::Passed,
        _ => HealthStatus::Unknown,
    };
    if exit & 0b0010_0000 != 0 {
        messages.push("A SMART attribute crossed its threshold in the past.".into());
    }
    if exit & 0b0100_0000 != 0 {
        messages.push("The drive reports errors in its SMART error log.".into());
    }
    if exit & 0b1000_0000 != 0 {
        messages.push("The drive reports errors in its SMART self-test log.".into());
    }

    let fields = [
        (
            "Model",
            json["model_name"]
                .as_str()
                .or_else(|| json["scsi_model_name"].as_str())
                .map(str::to_owned),
        ),
        (
            "Firmware",
            json["firmware_version"].as_str().map(str::to_owned),
        ),
        (
            "Capacity",
            json["user_capacity"]["bytes"]
                .as_u64()
                .map(crate::human_size),
        ),
        (
            "Temperature",
            json["temperature"]["current"]
                .as_i64()
                .or_else(|| nvme["temperature"].as_i64())
                .map(|value| format!("{value} °C")),
        ),
        (
            "Power-on hours",
            counter(&json["power_on_time"], "hours").or_else(|| counter(nvme, "power_on_hours")),
        ),
        (
            "Power cycles",
            counter(json, "power_cycle_count").or_else(|| counter(nvme, "power_cycles")),
        ),
        (
            "NVMe endurance used",
            nvme["percentage_used"]
                .as_u64()
                .map(|value| format!("{value}%")),
        ),
        (
            "NVMe available spare",
            nvme["available_spare"]
                .as_u64()
                .map(|value| format!("{value}%")),
        ),
        (
            "NVMe spare threshold",
            nvme["available_spare_threshold"]
                .as_u64()
                .map(|value| format!("{value}%")),
        ),
        (
            "NVMe critical warning",
            critical_warning.map(|value| format!("0x{value:02x}")),
        ),
        ("NVMe media/data errors", counter(nvme, "media_errors")),
        ("NVMe unsafe shutdowns", counter(nvme, "unsafe_shutdowns")),
        (
            "NVMe error log entries",
            counter(nvme, "num_err_log_entries"),
        ),
    ];
    let readings = fields
        .into_iter()
        .filter_map(|(label, value)| value.map(|value| (label, value)))
        .collect();
    let attributes = match json["ata_smart_attributes"].get("table") {
        Some(table) => serde_json::from_value(table.clone()).map_err(io::Error::other)?,
        None => Vec::new(),
    };
    Ok(DriveHealth {
        status,
        incomplete,
        readings,
        attributes,
        messages,
    })
}

fn counter(json: &Value, key: &str) -> Option<String> {
    json[format!("{key}_s")]
        .as_str()
        .map(str::to_owned)
        .or_else(|| json[key].as_u64().map(|value| value.to_string()))
}

#[derive(Debug, Clone, Copy)]
pub struct BenchmarkSample {
    pub bytes: u64,
    pub operations: u64,
    pub elapsed: Duration,
}

impl BenchmarkSample {
    pub fn mib_per_second(self) -> f64 {
        self.bytes as f64 / MIB as f64 / self.elapsed.as_secs_f64()
    }

    pub fn iops(self) -> f64 {
        self.operations as f64 / self.elapsed.as_secs_f64()
    }
}

#[derive(Debug)]
pub struct Benchmark {
    pub directory: PathBuf,
    pub sequential_read: BenchmarkSample,
    pub sequential_write: BenchmarkSample,
    pub random_read: BenchmarkSample,
    pub random_write: BenchmarkSample,
}

pub fn benchmark(directory: &Path) -> io::Result<Benchmark> {
    run_benchmark(directory, BENCHMARK_FILE_MIB, BENCHMARK_RANDOM_OPERATIONS)
}

fn run_benchmark(
    directory: &Path,
    file_mib: usize,
    random_operations: usize,
) -> io::Result<Benchmark> {
    let directory = directory.canonicalize()?;
    // The tempfile crate removes the file on close, including on early I/O failure.
    let mut file = tempfile::tempfile_in(&directory)?;
    let mut rng = fastrand::Rng::new();
    let file_bytes = file_mib * MIB;
    let mut content = vec![0; file_bytes];
    rng.fill(&mut content);
    let mut buffer = vec![0; MIB];
    let mut offsets: Vec<_> = (0..file_bytes).step_by(RANDOM_BLOCK_SIZE).collect();
    rng.shuffle(&mut offsets);
    let offsets = &offsets[..random_operations];

    let sequential_write = measure(file_bytes, file_mib, || {
        for block in content.as_chunks::<MIB>().0 {
            file.write_all(block)?;
        }
        file.sync_all()
    })?;

    file.rewind()?;
    let sequential_read = measure(file_bytes, file_mib, || {
        for _ in 0..file_mib {
            file.read_exact(&mut buffer)?;
        }
        Ok(())
    })?;

    let random_bytes = offsets.len() * RANDOM_BLOCK_SIZE;
    let random_read = measure(random_bytes, offsets.len(), || {
        for &offset in offsets {
            file.seek(SeekFrom::Start(offset as u64))?;
            file.read_exact(&mut buffer[..RANDOM_BLOCK_SIZE])?;
        }
        Ok(())
    })?;

    rng.fill(&mut content[..random_bytes]);
    let random_write = measure(random_bytes, offsets.len(), || {
        for (&offset, block) in offsets
            .iter()
            .zip(content.as_chunks::<RANDOM_BLOCK_SIZE>().0)
        {
            file.seek(SeekFrom::Start(offset as u64))?;
            file.write_all(block)?;
        }
        file.sync_all()
    })?;

    Ok(Benchmark {
        directory,
        sequential_read,
        sequential_write,
        random_read,
        random_write,
    })
}

fn measure(
    bytes: usize,
    operations: usize,
    work: impl FnOnce() -> io::Result<()>,
) -> io::Result<BenchmarkSample> {
    let start = Instant::now();
    work()?;
    Ok(BenchmarkSample {
        bytes: bytes as u64,
        operations: operations as u64,
        elapsed: start.elapsed().max(Duration::from_nanos(1)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_nvme_health_and_large_counters() {
        let json = json!({
            "model_name": "Fixture NVMe",
            "smart_status": { "passed": false },
            "nvme_smart_health_information_log": {
                "temperature": 43, "critical_warning": 4, "percentage_used": 13,
                "media_errors_s": "18446744073709551616"
            }
        });
        let health = parse_health(8, &json).unwrap();
        assert_eq!(health.status, HealthStatus::Failing);
        assert!(health.readings.contains(&("Temperature", "43 °C".into())));
        assert!(health
            .readings
            .contains(&("NVMe endurance used", "13%".into())));
        assert!(health
            .readings
            .contains(&("NVMe media/data errors", "18446744073709551616".into())));
    }

    #[test]
    fn preserves_ata_attributes_and_warning_bits() {
        let json = json!({
            "smart_status": { "passed": true },
            "ata_smart_attributes": { "table": [
                { "id": 5, "name": "Reallocated_Sector_Ct", "value": 100, "worst": 100,
                  "thresh": 10, "when_failed": "", "raw": { "string": "3" } }
            ] }
        });
        let health = parse_health(64, &json).unwrap();
        assert_eq!(health.status, HealthStatus::Warning);
        assert_eq!(health.attributes[0].raw(), Some("3"));
        assert_eq!(health.attributes[0].thresh, Some(10));
        assert_eq!(
            parse_health(16, &json).unwrap().status,
            HealthStatus::Failing
        );
        let incomplete = parse_health(4, &json).unwrap();
        assert_eq!(incomplete.status, HealthStatus::Passed);
        assert!(incomplete.incomplete);
        assert_eq!(parse_health(0, &json).unwrap().status, HealthStatus::Passed);
    }

    #[test]
    fn reports_unknown_and_permissions_separately() {
        assert_eq!(
            parse_health(0, &json!({})).unwrap().status,
            HealthStatus::Unknown
        );
        let json = json!({"smartctl": {"messages": [{"string": "Permission denied"}]}});
        assert!(parse_health(2, &json)
            .unwrap_err()
            .to_string()
            .contains("Permission denied"));
    }

    #[test]
    fn measures_scratch_file_and_preserves_existing_data() {
        let fixture = tempfile::tempdir().unwrap();
        let existing = fixture.path().join("keep");
        std::fs::write(&existing, b"preserve").unwrap();
        let result = run_benchmark(fixture.path(), 1, 32).unwrap();
        assert_eq!(result.sequential_read.bytes, MIB as u64);
        assert_eq!(result.sequential_write.bytes, MIB as u64);
        assert_eq!(result.random_read.bytes, (32 * RANDOM_BLOCK_SIZE) as u64);
        assert_eq!(result.random_write.operations, 32);
        assert!(result.sequential_write.mib_per_second().is_finite());
        assert!(result.random_read.iops() > 0.0);
        assert_eq!(fixture.path().read_dir().unwrap().count(), 1);
        assert_eq!(std::fs::read(&existing).unwrap(), b"preserve");
        assert!(benchmark(&existing).is_err());
        assert_eq!(std::fs::read(existing).unwrap(), b"preserve");
    }
}
