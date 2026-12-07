//! fm-app: GPUI treemap front-end for fm-core (PoC).
//!
//! - Scans a path (argument, default ".") and renders one directory level
//!   as a squarified treemap, rects colored by kind.
//! - Click a directory rect to drill in; "Up" goes back.
//! - Ctrl/Cmd-click (or Mark mode) toggles a mark on the clicked item.
//! - The side panel is the review list. There is NO deletion in the PoC:
//!   marking is a data model only.

mod disk;

use std::path::{Path, PathBuf};

use fm_core::{human_size, squarify, Kind, MarkList, Node, Rect};
use gpui::*;

const PANEL_W: f64 = 300.0;
const HEADER_H: f64 = 44.0;

fn kind_color(kind: Kind) -> u32 {
    match kind {
        Kind::Code => 0x3b6ea5,
        Kind::Doc => 0x7fb069,
        Kind::Image => 0x9b5de5,
        Kind::Video => 0xef476f,
        Kind::Audio => 0xf78c6b,
        Kind::Archive => 0xd9a441,
        Kind::Dir => 0x4a5568,
        Kind::Other => 0x6c757d,
    }
}

struct TreemapApp {
    root: Node,
    current: PathBuf,
    history: Vec<PathBuf>,
    marks: MarkList,
    mark_mode: bool,
    selected: Option<PathBuf>,
}

impl TreemapApp {
    fn new(root: Node) -> Self {
        let current = root.path.clone();
        Self {
            root,
            current,
            history: Vec::new(),
            marks: MarkList::new(),
            mark_mode: false,
            selected: None,
        }
    }

    fn current_node(&self) -> &Node {
        self.root
            .find(&self.current)
            .expect("current dir must exist in the scanned tree")
    }

    fn on_rect_click(&mut self, path: &Path, modifiers: Modifiers, cx: &mut Context<Self>) {
        let marking = self.mark_mode || modifiers.control || modifiers.platform;
        if marking {
            self.marks.toggle(path);
            cx.notify();
            return;
        }
        let is_dir = self.root.find(path).map(|n| n.is_dir).unwrap_or(false);
        if is_dir {
            let prev = std::mem::replace(&mut self.current, path.to_path_buf());
            self.history.push(prev);
            self.selected = None;
        } else {
            self.selected = Some(path.to_path_buf());
        }
        cx.notify();
    }

    fn go_up(&mut self, cx: &mut Context<Self>) {
        if let Some(prev) = self.history.pop() {
            self.current = prev;
            self.selected = None;
            cx.notify();
        }
    }

    fn marked_total(&self) -> u64 {
        self.marks
            .sorted()
            .iter()
            .filter_map(|p| self.root.find(p))
            .map(|n| n.size)
            .sum()
    }
}

impl Render for TreemapApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        let area_w = (f32::from(viewport.width) as f64 - PANEL_W).max(50.0);
        let area_h = (f32::from(viewport.height) as f64 - HEADER_H).max(50.0);

        // --- treemap rects for the current directory's children ---
        let node = self.current_node();
        let mut children: Vec<&Node> = node.children.iter().filter(|c| c.size > 0).collect();
        children.sort_by(|a, b| b.size.cmp(&a.size));
        let weights: Vec<f64> = children.iter().map(|c| c.size as f64).collect();
        let rects = squarify(&weights, Rect { x: 0.0, y: 0.0, w: area_w, h: area_h });

        let mut map = div().relative().flex_1();
        if children.is_empty() {
            map = map.child(
                div()
                    .absolute()
                    .left(px(12.0))
                    .top(px(12.0))
                    .text_color(rgb(0x9aa0a6))
                    .child("(no sized entries in this directory)"),
            );
        }
        for (child, r) in children.iter().zip(rects.iter()) {
            let path = child.path.clone();
            let marked = self.marks.is_marked(&child.path);
            let is_selected = self.selected.as_deref() == Some(child.path.as_path());
            let border = if marked {
                0xffd166
            } else if is_selected {
                0xffffff
            } else {
                0x1e1e24
            };
            let mut cell = div()
                .absolute()
                .left(px(r.x as f32))
                .top(px(r.y as f32))
                .w(px(r.w as f32))
                .h(px(r.h as f32))
                .bg(rgb(kind_color(child.kind)))
                .border_2()
                .border_color(rgb(border))
                .overflow_hidden()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, _window, cx| {
                        this.on_rect_click(&path, ev.modifiers, cx);
                    }),
                );
            if r.w > 64.0 && r.h > 30.0 {
                cell = cell.child(
                    div()
                        .p(px(4.0))
                        .text_sm()
                        .text_color(rgb(0xffffff))
                        .child(format!("{}  ({})", child.name, human_size(child.size))),
                );
            }
            map = map.child(cell);
        }

        // --- header ---
        let header = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .h(px(HEADER_H as f32))
            .px(px(10.0))
            .bg(rgb(0x2a2a32))
            .text_color(rgb(0xffffff))
            .child(
                div()
                    .px(px(8.0))
                    .py(px(3.0))
                    .bg(rgb(0x3a3a44))
                    .rounded(px(4.0))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _ev: &MouseDownEvent, _window, cx| this.go_up(cx)),
                    )
                    .child("Up"),
            )
            .child(
                div()
                    .px(px(8.0))
                    .py(px(3.0))
                    .bg(if self.mark_mode { rgb(0x8a6d1d) } else { rgb(0x3a3a44) })
                    .rounded(px(4.0))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _ev: &MouseDownEvent, _window, cx| {
                            this.mark_mode = !this.mark_mode;
                            cx.notify();
                        }),
                    )
                    .child(if self.mark_mode { "Mark: ON" } else { "Mark: OFF" }),
            )
            .child(
                div()
                    .id("open-disk-tools")
                    .px(px(8.0))
                    .py(px(3.0))
                    .bg(rgb(0x3a3a44))
                    .rounded(px(4.0))
                    .on_click(cx.listener(|this, _, _, cx| disk::open(this.current.clone(), cx)))
                    .child("Disk tools"),
            )
            .child(div().child(format!(
                "{} - {} total, {} marked ({})",
                self.current.display(),
                human_size(self.current_node().size),
                self.marks.len(),
                human_size(self.marked_total()),
            )));

        // --- side panel: the review list (mark & review only) ---
        let mut panel = div()
            .flex()
            .flex_col()
            .w(px(PANEL_W as f32))
            .h_full()
            .bg(rgb(0x24242c))
            .text_color(rgb(0xe8e8e8))
            .p(px(10.0))
            .gap(px(4.0))
            .child(div().text_sm().child("Marked for review (no deletion in PoC)"));
        for p in self.marks.sorted() {
            let size = self.root.find(&p).map(|n| n.size).unwrap_or(0);
            panel = panel.child(
                div()
                    .text_sm()
                    .child(format!("{} ({})", p.display(), human_size(size))),
            );
        }

        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(0x1e1e24))
            .child(header)
            .child(div().flex().flex_row().flex_1().child(map).child(panel))
    }
}

fn main() {
    let arg = std::env::args().nth(1).unwrap_or_else(|| ".".to_string());
    let tree = fm_core::scan(Path::new(&arg)).unwrap_or_else(|e| {
        eprintln!("fm-app: scan of {arg} failed: {e}");
        std::process::exit(1);
    });

    Application::new().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1280.0), px(840.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |_, cx| cx.new(|_| TreemapApp::new(tree)),
        )
        .unwrap();
    });
}
