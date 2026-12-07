//! fm-core: UI-independent file analysis.
//!
//! - Parallel directory scanning into a size-aggregated tree.
//! - Squarified treemap layout as a pure function.
//! - A mark list (data model only; no file operations).

pub mod disk;

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

/// Coarse file classification, derived from the extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Code,
    Doc,
    Image,
    Video,
    Audio,
    Archive,
    Dir,
    Other,
}

impl Kind {
    pub fn from_path(path: &Path, is_dir: bool) -> Kind {
        if is_dir {
            return Kind::Dir;
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        match ext.as_str() {
            "rs" | "py" | "js" | "ts" | "tsx" | "jsx" | "mjs" | "go" | "c" | "h" | "cc" | "cpp"
            | "hpp" | "java" | "kt" | "swift" | "rb" | "php" | "sh" | "zsh" | "toml" | "html"
            | "css" | "scss" => Kind::Code,
            "md" | "txt" | "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "csv"
            | "odt" | "epub" | "rtf" => Kind::Doc,
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "avif" | "bmp" | "ico" | "heic"
            | "tif" | "tiff" => Kind::Image,
            "mp4" | "mkv" | "mov" | "webm" | "avi" | "m4v" | "mpg" | "mpeg" => Kind::Video,
            "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" | "opus" | "aif" | "aiff" => Kind::Audio,
            "zip" | "tar" | "gz" | "bz2" | "xz" | "zst" | "7z" | "rar" | "dmg" | "iso" | "tgz" => {
                Kind::Archive
            }
            _ => Kind::Other,
        }
    }
}

/// One node of the scanned tree. For directories, `size` is the subtree total.
#[derive(Debug, Clone)]
pub struct Node {
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
    pub kind: Kind,
    pub mtime: Option<SystemTime>,
    pub is_dir: bool,
    pub children: Vec<Node>,
}

impl Node {
    /// Total number of files (non-directories) in this subtree.
    pub fn file_count(&self) -> u64 {
        if !self.is_dir {
            return 1;
        }
        self.children.iter().map(|c| c.file_count()).sum()
    }

    /// Total number of directories in this subtree, including self if a dir.
    pub fn dir_count(&self) -> u64 {
        if !self.is_dir {
            return 0;
        }
        1 + self.children.iter().map(|c| c.dir_count()).sum::<u64>()
    }

    /// Find a descendant (or self) by path.
    pub fn find(&self, path: &Path) -> Option<&Node> {
        if self.path == path {
            return Some(self);
        }
        for c in &self.children {
            if path.starts_with(&c.path) {
                if let Some(n) = c.find(path) {
                    return Some(n);
                }
            }
        }
        None
    }
}

/// A completed scan, including bounded samples of any omissions.
#[derive(Debug)]
pub struct ScanReport {
    pub root: Node,
    pub issue_count: usize,
    pub issues: Vec<ScanIssue>,
}

#[derive(Debug)]
pub struct ScanIssue {
    pub path: PathBuf,
    pub message: String,
}

#[derive(Default)]
struct ScanIssues {
    count: usize,
    samples: Vec<ScanIssue>,
}

impl ScanIssues {
    fn record(&mut self, path: &Path, error: impl std::fmt::Display) {
        self.count += 1;
        if self.samples.len() < 20 {
            self.samples.push(ScanIssue {
                path: path.to_path_buf(),
                message: error.to_string(),
            });
        }
    }
}

/// Scan a file or directory and return its size-aggregated tree.
/// Use [`scan_report`] to inspect omitted entries.
pub fn scan(root: &Path) -> io::Result<Node> {
    Ok(scan_report(root, &AtomicBool::new(false))?.root)
}

/// Scan in parallel without following nested symlinks. Sizes are logical bytes.
/// A cancelled scan returns [`io::ErrorKind::Interrupted`] instead of a partial snapshot.
/// Failure to read the root is fatal. Descendant errors are counted and sampled.
pub fn scan_report(root: &Path, cancelled: &AtomicBool) -> io::Result<ScanReport> {
    check_cancelled(cancelled)?;
    let root = root.canonicalize()?;
    let walk = jwalk::WalkDir::new(&root)
        .skip_hidden(false)
        .sort(true)
        .follow_links(false);
    #[cfg(windows)]
    let walk = walk.process_read_dir(|depth, _, _, entries| {
        if depth.is_some() {
            use std::os::windows::fs::MetadataExt;
            const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
            for entry in entries.iter_mut().filter_map(|entry| entry.as_mut().ok()) {
                // Junctions can have the directory bit and create cycles.
                if entry.read_children_path.is_some()
                    && std::fs::symlink_metadata(entry.path()).map_or(true, |metadata| {
                        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
                    })
                {
                    entry.read_children_path = None;
                }
            }
        }
    });

    let mut issues = ScanIssues::default();
    let mut ancestors: Vec<Node> = Vec::new();
    for entry in walk {
        check_cancelled(cancelled)?;
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) if error.depth() == 0 || error.is_busy() => return Err(error.into()),
            Err(error) => {
                let parent = ancestors
                    .get(error.depth().saturating_sub(1))
                    .map_or(root.as_path(), |node| node.path.as_path());
                issues.record(error.path().unwrap_or(parent), &error);
                continue;
            }
        };
        let depth = entry.depth();
        let file_type = entry.file_type();
        let path = entry.path();
        if let Some(error) = entry.read_children_error {
            if depth == 0 {
                return Err(error.into());
            }
            issues.record(&path, &error);
        }
        while ancestors.len() > depth {
            finish_child(&mut ancestors);
        }
        if depth > 0 && ancestors.last().map(|node| node.path.as_path()) != path.parent() {
            // A parent vanished or its metadata changed during traversal.
            continue;
        }
        let metadata = match std::fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if depth == 0 => return Err(error),
            Err(error) => {
                issues.record(&path, error);
                continue;
            }
        };
        if metadata.file_type() != file_type {
            let message = "file type changed during scan";
            if depth == 0 {
                return Err(io::Error::other(message));
            }
            issues.record(&path, message);
            continue;
        }
        let is_dir = metadata.is_dir();
        ancestors.push(Node {
            name: path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into_owned(),
            size: if is_dir { 0 } else { metadata.len() },
            kind: Kind::from_path(&path, is_dir),
            mtime: metadata.modified().ok(),
            is_dir,
            path,
            children: Vec::new(),
        });
    }

    check_cancelled(cancelled)?;
    while ancestors.len() > 1 {
        finish_child(&mut ancestors);
    }
    Ok(ScanReport {
        root: ancestors
            .pop()
            .ok_or_else(|| io::Error::other("scan produced no entries"))?,
        issue_count: issues.count,
        issues: issues.samples,
    })
}

fn check_cancelled(cancelled: &AtomicBool) -> io::Result<()> {
    if cancelled.load(Ordering::Relaxed) {
        return Err(io::Error::new(io::ErrorKind::Interrupted, "scan cancelled"));
    }
    Ok(())
}

fn finish_child(ancestors: &mut Vec<Node>) {
    let child = ancestors.pop().expect("child on traversal stack");
    let parent = ancestors.last_mut().expect("parent on traversal stack");
    parent.size = parent.size.saturating_add(child.size);
    parent.children.push(child);
}

/// Collect (path, subtree size) for every directory, sorted descending.
pub fn largest_dirs(root: &Node, limit: usize) -> Vec<(PathBuf, u64)> {
    let mut out = Vec::new();
    fn walk(n: &Node, out: &mut Vec<(PathBuf, u64)>) {
        if n.is_dir {
            out.push((n.path.clone(), n.size));
            for c in &n.children {
                walk(c, out);
            }
        }
    }
    walk(root, &mut out);
    out.sort_by_key(|entry| std::cmp::Reverse(entry.1));
    out.truncate(limit);
    out
}

// ---------------------------------------------------------------------------
// Squarified treemap layout (Bruls, Huijsen & van Wijk), as a pure function.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub fn area(&self) -> f64 {
        self.w.max(0.0) * self.h.max(0.0)
    }
}

#[derive(Debug, Clone)]
pub struct LeafRect {
    pub path: PathBuf,
    pub kind: Kind,
    pub size: u64,
    pub rect: Rect,
}

/// Lay out `node`'s subtree into `rect`. Directories recurse; files are leaves.
/// Zero-size entries are omitted.
pub fn layout(node: &Node, rect: Rect) -> Vec<LeafRect> {
    let mut out = Vec::new();
    layout_into(node, rect, &mut out);
    out
}

fn layout_into(node: &Node, rect: Rect, out: &mut Vec<LeafRect>) {
    if !node.is_dir {
        if node.size > 0 {
            out.push(LeafRect {
                path: node.path.clone(),
                kind: node.kind,
                size: node.size,
                rect,
            });
        }
        return;
    }
    let items: Vec<&Node> = node.children.iter().filter(|c| c.size > 0).collect();
    if items.is_empty() {
        return;
    }
    let rects = squarify(
        &items.iter().map(|c| c.size as f64).collect::<Vec<_>>(),
        rect,
    );
    for (child, r) in items.iter().zip(rects) {
        layout_into(child, r, out);
    }
}

/// Squarified layout of `weights` inside `rect`; one rect per weight, in order.
pub fn squarify(weights: &[f64], rect: Rect) -> Vec<Rect> {
    let total: f64 = weights.iter().sum();
    if total <= 0.0 || rect.area() <= 0.0 {
        return weights
            .iter()
            .map(|_| Rect {
                w: 0.0,
                h: 0.0,
                ..rect
            })
            .collect();
    }
    let scale = rect.area() / total;
    let areas: Vec<f64> = weights.iter().map(|w| w * scale).collect();
    let mut result = vec![
        Rect {
            x: rect.x,
            y: rect.y,
            w: 0.0,
            h: 0.0
        };
        weights.len()
    ];
    let mut remaining: Vec<usize> = (0..weights.len()).collect();
    // Process in descending weight order for better aspect ratios, but keep
    // results indexed to the original order.
    remaining.sort_by(|&a, &b| areas[b].partial_cmp(&areas[a]).unwrap());
    let mut free = rect;
    let mut i = 0;
    while i < remaining.len() {
        let side = free.w.min(free.h);
        // Grow the current row while it improves the worst aspect ratio.
        let mut row: Vec<usize> = vec![remaining[i]];
        let mut row_area = areas[remaining[i]];
        while i + row.len() < remaining.len() {
            let next = remaining[i + row.len()];
            let cur_worst = worst_ratio(&row, &areas, side);
            let mut trial = row.clone();
            trial.push(next);
            let trial_area = row_area + areas[next];
            if worst_ratio_area(&trial, &areas, side, trial_area) <= cur_worst {
                row = trial;
                row_area = trial_area;
            } else {
                break;
            }
        }
        let _ = row_area;
        // Place the row.
        if free.w <= free.h {
            // Row along the top, full width.
            let row_h = row.iter().map(|&j| areas[j]).sum::<f64>() / free.w;
            let mut x = free.x;
            for &j in &row {
                let w = areas[j] / row_h.max(f64::MIN_POSITIVE);
                result[j] = Rect {
                    x,
                    y: free.y,
                    w,
                    h: row_h,
                };
                x += w;
            }
            free.y += row_h;
            free.h -= row_h;
        } else {
            // Row along the left, full height.
            let row_w = row.iter().map(|&j| areas[j]).sum::<f64>() / free.h;
            let mut y = free.y;
            for &j in &row {
                let h = areas[j] / row_w.max(f64::MIN_POSITIVE);
                result[j] = Rect {
                    x: free.x,
                    y,
                    w: row_w,
                    h,
                };
                y += h;
            }
            free.x += row_w;
            free.w -= row_w;
        }
        i += row.len();
    }
    result
}

fn worst_ratio(row: &[usize], areas: &[f64], side: f64) -> f64 {
    let s: f64 = row.iter().map(|&j| areas[j]).sum();
    worst_ratio_area(row, areas, side, s)
}

fn worst_ratio_area(row: &[usize], areas: &[f64], side: f64, s: f64) -> f64 {
    if s <= 0.0 || side <= 0.0 {
        return f64::INFINITY;
    }
    let mut worst = 0.0f64;
    for &j in row {
        let r = areas[j];
        if r <= 0.0 {
            continue;
        }
        let ratio = ((side * side * r) / (s * s)).max((s * s) / (side * side * r));
        if ratio > worst {
            worst = ratio;
        }
    }
    worst
}

// ---------------------------------------------------------------------------
// Mark list: data model only. Marking never touches the file system.
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone)]
pub struct MarkList {
    marked: HashSet<PathBuf>,
}

impl MarkList {
    pub fn new() -> Self {
        Self::default()
    }

    /// Toggle a path; returns the new marked state.
    pub fn toggle(&mut self, path: &Path) -> bool {
        if self.marked.contains(path) {
            self.marked.remove(path);
            false
        } else {
            self.marked.insert(path.to_path_buf());
            true
        }
    }

    pub fn is_marked(&self, path: &Path) -> bool {
        self.marked.contains(path)
    }

    pub fn len(&self) -> usize {
        self.marked.len()
    }

    pub fn is_empty(&self) -> bool {
        self.marked.is_empty()
    }

    /// Keep explicit marks that are still present in the replacement scan.
    pub fn retain_present(&mut self, root: &Node) {
        self.marked.retain(|path| root.find(path).is_some());
    }

    /// Logical bytes covered by marks. A marked ancestor already contains its descendants.
    pub fn covered_size(&self, root: &Node) -> u64 {
        self.marked
            .iter()
            .filter(|path| !self.has_marked_ancestor(path))
            .filter_map(|path| root.find(path))
            .fold(0u64, |total, node| total.saturating_add(node.size))
    }

    pub fn has_marked_ancestor(&self, path: &Path) -> bool {
        path.ancestors()
            .skip(1)
            .any(|parent| self.is_marked(parent))
    }

    /// Marked paths, sorted for stable display.
    pub fn sorted(&self) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = self.marked.iter().cloned().collect();
        v.sort();
        v
    }
}

/// Human-readable byte size.
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut v = bytes as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    format!("{v:.1} {}", UNITS[u])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn fixture_tree(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("fm-core-test-{}-{}", std::process::id(), tag));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("a/sub")).unwrap();
        fs::create_dir_all(dir.join("b")).unwrap();
        fs::write(dir.join("a/f1.rs"), vec![0u8; 100]).unwrap();
        fs::write(dir.join("a/sub/f2.png"), vec![0u8; 300]).unwrap();
        fs::write(dir.join("b/f3.mp4"), vec![0u8; 1000]).unwrap();
        fs::write(dir.join("top.md"), vec![0u8; 50]).unwrap();
        dir
    }

    #[test]
    fn scan_aggregates_subtree_sizes() {
        let dir = fixture_tree("agg");
        let root = scan(&dir).unwrap();
        assert_eq!(root.size, 1450);
        assert_eq!(root.file_count(), 4);
        let dir = dir.canonicalize().unwrap();
        let a = root.find(&dir.join("a")).unwrap();
        assert_eq!(a.size, 400);
        let sub = root.find(&dir.join("a/sub")).unwrap();
        assert_eq!(sub.size, 300);
        assert_eq!(sub.kind, Kind::Dir);
        let f2 = root.find(&dir.join("a/sub/f2.png")).unwrap();
        assert_eq!(f2.kind, Kind::Image);
        let f3 = root.find(&dir.join("b/f3.mp4")).unwrap();
        assert_eq!(f3.kind, Kind::Video);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn largest_dirs_sorted() {
        let dir = fixture_tree("dirs");
        let root = scan(&dir).unwrap();
        let dirs = largest_dirs(&root, 2);
        assert_eq!(dirs.len(), 2);
        assert_eq!(dirs[0].1, 1450); // root
        assert_eq!(dirs[1].1, 1000); // b
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn treemap_conserves_area_and_does_not_overlap() {
        let dir = fixture_tree("tree");
        let root = scan(&dir).unwrap();
        let rect = Rect {
            x: 0.0,
            y: 0.0,
            w: 800.0,
            h: 600.0,
        };
        let leaves = layout(&root, rect);
        assert_eq!(leaves.len(), 4);
        let total: f64 = leaves.iter().map(|l| l.rect.area()).sum();
        assert!(
            (total - rect.area()).abs() < 1.0,
            "leaf area {total} != rect area {}",
            rect.area()
        );
        for i in 0..leaves.len() {
            for j in (i + 1)..leaves.len() {
                let a = leaves[i].rect;
                let b = leaves[j].rect;
                let ox = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
                let oy = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
                let overlap = if ox > 0.0 && oy > 0.0 { ox * oy } else { 0.0 };
                assert!(overlap < 1.0, "leaves {i} and {j} overlap by {overlap}");
            }
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn squarify_proportional_areas() {
        let rects = squarify(
            &[1.0, 1.0, 2.0],
            Rect {
                x: 0.0,
                y: 0.0,
                w: 100.0,
                h: 100.0,
            },
        );
        assert_eq!(rects.len(), 3);
        let areas: Vec<f64> = rects.iter().map(|r| r.area()).collect();
        assert!((areas[0] - 2500.0).abs() < 1.0);
        assert!((areas[2] - 5000.0).abs() < 1.0);
    }

    #[test]
    fn mark_list_toggles() {
        let mut m = MarkList::new();
        let p = Path::new("/tmp/x");
        assert!(m.toggle(p));
        assert!(m.is_marked(p));
        assert_eq!(m.len(), 1);
        assert!(!m.toggle(p));
        assert!(m.is_empty());
    }

    #[test]
    fn nested_marks_cover_bytes_once_and_keep_explicit_descendants() {
        let dir = fixture_tree("marks");
        let root = scan(&dir).unwrap();
        let parent = root.path.join("a");
        let child = parent.join("sub/f2.png");
        let mut marks = MarkList::new();
        marks.toggle(&parent);
        marks.toggle(&child);
        marks.toggle(&root.path.join("b"));
        assert_eq!(marks.covered_size(&root), 1400);
        assert!(marks.has_marked_ancestor(&child));

        marks.toggle(&parent);
        assert!(marks.is_marked(&child));
        assert_eq!(marks.covered_size(&root), 1300);

        fs::remove_file(&child).unwrap();
        marks.retain_present(&scan(&dir).unwrap());
        assert!(!marks.is_marked(&child));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn scan_reports_cancellation_and_missing_root() {
        let dir = fixture_tree("scan-errors");
        let report = scan_report(&dir, &AtomicBool::new(false)).unwrap();
        assert_eq!(report.issue_count, 0);
        assert!(report.issues.is_empty());
        assert_eq!(
            scan_report(&dir, &AtomicBool::new(true))
                .unwrap_err()
                .kind(),
            io::ErrorKind::Interrupted
        );
        assert_eq!(
            scan(&dir.join("missing")).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn reports_unreadable_subdirectory_without_following_symlinks() {
        use std::os::unix::fs::{symlink, PermissionsExt};

        let dir = fixture_tree("partial");
        let restricted = dir.join("a");
        symlink(&dir, dir.join("loop")).unwrap();
        fs::set_permissions(&restricted, fs::Permissions::from_mode(0o000)).unwrap();
        let denied = fs::read_dir(&restricted).is_err();
        let result = scan_report(&dir, &AtomicBool::new(false));
        fs::set_permissions(&restricted, fs::Permissions::from_mode(0o700)).unwrap();

        let report = result.unwrap();
        let link = report.root.find(&report.root.path.join("loop")).unwrap();
        assert!(!link.is_dir);
        assert!(link.children.is_empty());
        if denied {
            assert_eq!(report.issue_count, 1);
            assert_eq!(report.issues[0].path, report.root.path.join("a"));
            assert_eq!(report.root.find(&report.issues[0].path).unwrap().size, 0);
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn kind_classification() {
        assert_eq!(Kind::from_path(Path::new("a/b.rs"), false), Kind::Code);
        assert_eq!(Kind::from_path(Path::new("a/b.MP4"), false), Kind::Video);
        assert_eq!(Kind::from_path(Path::new("a/b.zip"), false), Kind::Archive);
        assert_eq!(Kind::from_path(Path::new("a/b"), true), Kind::Dir);
        assert_eq!(Kind::from_path(Path::new("a/b.zzz"), false), Kind::Other);
    }
}
