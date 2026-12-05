# file-manager-poc — Rust + GPUI file-manager PoC

A minimal proof of concept combining two ideas:

- **disktree** (tobi/disktree, MIT): treemap disk visualization and a
  mark → review → commit flow for safe cleanup.
- **rustyfiles** (gelenmedya/rustyfiles, MIT): a non-blocking, index-driven
  file manager.

The PoC proves the UI-independent core plus one GPUI screen. All code here is
fresh and small; the reference projects were consulted for the treemap
approach only.

## Layout

```
core/   fm-core library (no UI dependencies)
  - parallel scanner (jwalk): path, size, kind (from extension), mtime
  - subtree size aggregation, largest-dirs query
  - squarified treemap layout as a pure function (fm_core::squarify / layout)
  - MarkList: a set of marked paths — data model only, no file operations
cli/    fm-cli binary: headless proof of the core
app/    fm-app binary: GPUI window with the treemap
vendor/ vendored xattr 0.2.3 with a one-line fix (see "Build notes")
```

## The app (fm-app)

- Scans a path argument (default `.`) and renders the current directory's
  children as a squarified treemap, colored by kind, labeled with name + size.
- Click a directory rect to drill in; **Up** in the header goes back.
- Ctrl/Cmd-click a rect — or toggle **Mark: ON** and click — to mark/unmark.
- The side panel is the review list: marked paths, sizes, and totals.
- **There is deliberately no deletion (nor move/copy) in the PoC.**
  Mark and review only, mirroring disktree's mark → review → commit shape
  with the commit step left out.

## Build & test results (this VM, 2026-12-06)

Toolchain: `cargo 1.100.1` / `rustc 1.100.1` (via `~/.cargo/bin`).
Builds were run with `CARGO_BUILD_JOBS=2` to fit the small VM.

| Command | Result |
|---|---|
| `cargo test --workspace` | **ok** — fm-core: 6 passed, 0 failed (scanner aggregation on a temp fixture tree, largest-dirs order, treemap area conservation + non-overlap, squarify proportions, mark toggle, kind classification) |
| `cargo build --workspace` | **ok** — `target/debug/fm-cli` (8.7 MB) and `target/debug/fm-app` (321 MB, debug) produced |
| `cargo build --release -p fm-cli` | **ok** |

### CLI measurement — `fm-cli /home/hatch/workspace`

| Build | Files | Dirs | Total size | Scan time |
|---|---|---|---|---|
| debug | 121,453 | 22,893 | 93.2 GiB (100,046,470,906 B) | 23.34 s (cold cache) |
| release | 121,595 | 22,974 | 93.2 GiB (100,055,672,583 B) | **4.34 s** |

(Counts differ slightly between runs because the tree itself changed —
this workspace's own `target/` grew in between.) The scan is I/O-bound:
in the debug run, wall time was 23.4 s against ~1.4 s user CPU.

Top of the release run's output, for flavor: the largest subtree was
`viszcham-review-2026-12-01` at 79.6 GiB, almost all of it a Rust
`target/debug` directory — exactly the class of thing the mark/review
flow is meant to surface.

## Build notes

- **GPUI source**: `gpui = "0.2"` from crates.io — Zed now publishes the
  gpui crate there (resolved to 0.2.2), so no git clone of the zed
  monorepo was needed. (Current disktree likewise takes GPUI from
  crates.io, via gpui-kit 0.6.6.)
- **xattr patch**: gpui 0.2.2 → gpui_http_client → zed-async-tar →
  xattr 0.2.3, which references `libc::ENOATTR`; current libc (0.2.191)
  removed that constant on Linux, and libc cannot be pinned down
  (rustix requires `^0.2.182`). xattr 0.2.3 is vendored under `vendor/`
  with a one-line cfg fix (use `ENODATA` on Linux/Android) and wired in
  via `[patch.crates-io]` in the workspace `Cargo.toml`.
- **System packages installed via apt for the GPUI build**:
  `libfontconfig1-dev`, `libfreetype-dev`, `libvulkan-dev`,
  `libxkbcommon-x11-dev`. Already present and used: `libxkbcommon-dev`,
  `libwayland-dev`, `libasound2-dev`, `libx11-dev`, `libxcb1-dev`,
  `libudev-dev`, `pkg-config`. The final link failed once with
  `unable to find library -lxkbcommon-x11` before the last package went in;
  after that the workspace build passed.

## What is NOT proven

- **GUI runtime.** This VM has no display or GPU. Running
  `target/debug/fm-app <dir>` gets through the scan and GPUI startup and
  then stops at window creation with
  `neither DISPLAY nor WAYLAND_DISPLAY is set` (panic at the
  `open_window` unwrap, app/src/main.rs) — i.e. the binary works up to
  the platform boundary, but rendering, drill-down, and marking have
  never been exercised on a real display. Run it on a Mac or a Linux
  desktop to verify the interaction.
- Treemap rendering is one directory level at a time (drill-down model),
  not disktree's fully-nested mosaic.
- No incremental index, no fs watching, no copy/move engine yet —
  those are the rustyfiles-side next steps if this goes further.
