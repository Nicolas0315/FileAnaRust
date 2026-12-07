# Building FileAnaRust

Use the stable Rust toolchain. Build both the GPUI desktop application and CLI from the repository root.

```text
cargo +stable test --locked --workspace
cargo +stable build --locked --release --workspace
```

The binaries are in `target/release/` as `fm-app` and `fm-cli`, with an `.exe` extension on Windows. For the CLI alone, pass `-p fm-cli` in place of `--workspace` to skip the GPUI build dependencies below.

## macOS

Install the Xcode Command Line Tools with `xcode-select --install`. The desktop application uses Metal.

Run a local build from Terminal with `target/release/fm-app`. The CI archive also includes a double-clickable `FileAnaRust.app` and a separate `fm-cli`. macOS Gatekeeper may block the downloaded bundle because it has no Developer ID signature or notarization. Use the local Terminal build if Gatekeeper blocks the CI copy.

## Windows

Install the MSVC Rust toolchain and Visual Studio Build Tools with the **Desktop development with C++** workload and Windows SDK. The Windows build uses Direct3D 11. The GPUI release build requires the SDK's x64 `fxc.exe`.

Set `GPUI_FXC_PATH` to the full path of your SDK's shader compiler if Cargo cannot find it. In PowerShell, for example, with Windows SDK 10.0.26100.0 installed:

```powershell
$env:GPUI_FXC_PATH = Join-Path "${env:ProgramFiles(x86)}" 'Windows Kits\10\bin\10.0.26100.0\x64\fxc.exe'
```

## Linux

On Ubuntu 24.04, install the development packages before building GPUI.

```sh
sudo apt-get install libasound2-dev libfontconfig1-dev libfreetype6-dev libudev-dev libvulkan-dev libwayland-dev libx11-dev libxcb1-dev libxkbcommon-dev libxkbcommon-x11-dev pkg-config
```

The desktop application requires an X11 or Wayland session with a working Vulkan driver. The folder picker uses XDG Desktop Portal with a backend for your desktop session.

## Downloading CI builds

The [Desktop builds workflow](../.github/workflows/desktop.yml) builds and tests natively on arm64 and x64 macOS, x64 Windows, and arm64 and x64 Ubuntu Linux. Open a successful run in the repository's Actions tab to download the archive for your system. On macOS and Linux, extract the enclosed `.tar.gz` file to retain executable permissions. On Windows, extract the Actions archive and run the enclosed executables.
