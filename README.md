# FileAnaRust

FileAnaRust is a Rust desktop application for inspecting folder sizes, reviewing cleanup candidates, and checking storage health and performance. Its GPUI desktop app and CLI share the scanning and disk diagnostics in `fm-core`.

## Build and run

Follow the [build instructions](docs/build.md) for macOS, Windows, or Linux and for downloading native CI builds. To run from a local checkout after installing the platform prerequisites:

```sh
cargo +stable run --locked -p fm-app
cargo +stable run --locked -p fm-app -- /path/to/folder
```

### Analysis

Choose a folder to scan, or supply it at launch. The scan runs in the background and can be cancelled or repeated. The treemap and size-sorted list show the current folder's entries, with navigation to subfolders. The review panel reports filesystem errors from incomplete scans.

Use **Mark items** or Ctrl/Cmd-click to mark entries for review. A marked child is included once in the covered size when its parent is also marked. Marks are review-only and the app performs no cleanup operations.

Sizes are logical file lengths. Sparse files, hard links, and filesystem compression can make these totals differ from the allocated or reclaimable space reported by the filesystem. Directory symlinks are not followed.

### Disks

**Drive health** discovers devices and reads the selected drive using [smartmontools](https://www.smartmontools.org/) (version 7 or newer). Install it separately for this feature:

- macOS with Homebrew: `brew install smartmontools`
- Debian and Ubuntu: `sudo apt install smartmontools`
- Windows: install smartmontools from its distribution and make sure `smartctl.exe` can be located

FileAnaRust checks `PATH` and common install locations. Available fields depend on the drive, controller, and OS permissions. The view reports access errors and partial reads and displays the health result, model, firmware, temperature, power-on time, SATA SMART attributes, or NVMe wear and error counters when reported. SMART queries are read-only and the application does not elevate privileges. USB bridges, RAID controllers, and virtual disks may not expose the underlying drive's SMART data.

**Benchmark** measures I/O through the filesystem at the chosen folder. It starts only when you select **Run benchmark**, writes a 64 MiB temporary file on that volume, and releases it after the run. The benchmark reports sequential 1 MiB and random 4 KiB read/write throughput in MiB/s and random IOPS at queue depth one. It includes a final sync in each write measurement. Reads may come from the OS cache, so the results describe observed filesystem I/O and can differ from raw device throughput.

### CLI

Without arguments, `fm-cli` scans the current directory and prints logical size, file and directory counts, scan time, and the largest subfolders. Pass an explicit path to scan somewhere else.

```sh
cargo +stable run --locked -p fm-cli -- /path/to/folder
cargo +stable run --locked -p fm-cli -- disk health
cargo +stable run --locked -p fm-cli -- disk benchmark /path/to/writable/folder
```

`disk health` reads discovered drives. `disk benchmark` defaults to the current directory when no folder is given.
