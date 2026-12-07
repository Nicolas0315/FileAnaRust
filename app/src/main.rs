//! GPUI front end for FileAnaRust.

mod disk;

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use fm_core::{human_size, squarify, Kind, MarkList, Node, Rect, ScanReport};
use gpui::{prelude::FluentBuilder, *};

const PAGE_SIZE: usize = 100;
const REVIEW_WIDTH: f32 = 280.0;
const SURFACE: u32 = 0x141d2b;
const BACKGROUND: u32 = 0x0c1420;
const BORDER: u32 = 0x2c3b50;
const TEXT: u32 = 0xe9eff7;
const MUTED: u32 = 0x9fb0c5;
const ACCENT: u32 = 0x75d1f1;
const MARKED: u32 = 0xffcf80;

fn kind_color(kind: Kind) -> u32 {
    match kind {
        Kind::Code => 0x24578b,
        Kind::Doc => 0x315a3c,
        Kind::Image => 0x684792,
        Kind::Video => 0x803947,
        Kind::Audio => 0x734625,
        Kind::Archive => 0x685424,
        Kind::Dir => 0x315370,
        Kind::Other => 0x435067,
    }
}

fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    enabled: bool,
    active: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex_shrink_0()
        .px_2()
        .py_1()
        .rounded_md()
        .border_1()
        .border_color(rgb(if active { ACCENT } else { BORDER }))
        .bg(rgb(SURFACE))
        .text_color(rgb(if active || enabled { TEXT } else { MUTED }))
        .when(enabled, |el| {
            el.cursor_pointer()
                .hover(|style| style.bg(rgb(0x24354a)))
                .on_click(on_click)
        })
        .child(div().truncate().child(label.into()))
}

struct TreemapApp {
    disks: Entity<disk::DiskView>,
    show_disks: bool,
    requested: Option<PathBuf>,
    scan: Option<ScanReport>,
    pending: Option<Arc<AtomicBool>>,
    status: Option<String>,
    choosing_folder: bool,
    current: PathBuf,
    selected: Option<PathBuf>,
    marks: MarkList,
    mark_mode: bool,
    list_mode: bool,
    page: usize,
}

impl TreemapApp {
    fn new(path: Option<PathBuf>, cx: &mut Context<Self>) -> Self {
        let mut app = Self {
            disks: cx.new(|_| disk::DiskView::new(PathBuf::from("."))),
            show_disks: false,
            requested: None,
            scan: None,
            pending: None,
            status: None,
            choosing_folder: false,
            current: PathBuf::new(),
            selected: None,
            marks: MarkList::new(),
            mark_mode: false,
            list_mode: false,
            page: 0,
        };
        if let Some(path) = path {
            app.start_scan(path, cx);
        }
        app
    }

    fn start_scan(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.cancel();
        self.requested = Some(path.clone());
        self.status = None;
        let token = Arc::new(AtomicBool::new(false));
        self.pending = Some(token.clone());
        let worker_token = token.clone();
        let worker_path = path.clone();
        let worker = cx.background_executor().spawn(async move {
            let mut report = fm_core::scan_report(&worker_path, &worker_token)?;
            sort_by_size(&mut report.root, &worker_token)?;
            Ok::<_, io::Error>(report)
        });
        cx.spawn(async move |this, cx| {
            let result = worker.await;
            this.update(cx, |this, cx| {
                if this
                    .pending
                    .as_ref()
                    .is_none_or(|current| !Arc::ptr_eq(current, &token))
                {
                    return;
                }
                this.pending = None;
                match result {
                    Ok(report) => {
                        this.replace_scan(report);
                        if this.show_disks {
                            this.update_benchmark_directory(cx);
                        }
                    }
                    Err(error) => {
                        this.status = Some(format!("Scan failed for {}: {error}", path.display()));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn cancel(&mut self) {
        if let Some(pending) = self.pending.take() {
            pending.store(true, Ordering::Relaxed);
        }
    }

    fn replace_scan(&mut self, report: ScanReport) {
        let root = &report.root;
        self.requested = Some(root.path.clone());
        if self
            .scan
            .as_ref()
            .is_some_and(|old| old.root.path == root.path)
        {
            self.marks.retain_present(root);
        } else {
            self.marks = MarkList::new();
        }
        if root.find(&self.current).is_none() {
            self.current = root.path.clone();
        }
        self.selected = None;
        self.page = 0;
        self.scan = Some(report);
    }

    fn choose_folder(&mut self, cx: &mut Context<Self>) {
        self.choosing_folder = true;
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose a folder to scan".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = prompt.await;
            this.update(cx, |this, cx| {
                this.choosing_folder = false;
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.into_iter().next() {
                            this.start_scan(path, cx);
                        }
                    }
                    Ok(Ok(None)) => {}
                    Ok(Err(error)) => {
                        this.status = Some(format!("Could not open folder picker: {error}"))
                    }
                    Err(_) => this.status = Some("The folder picker closed unexpectedly.".into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn current_node(&self) -> Option<&Node> {
        self.scan.as_ref()?.root.find(&self.current)
    }

    fn selected_directory(&self) -> Option<&Path> {
        self.current_node()
            .filter(|node| node.is_dir)
            .map(|node| node.path.as_path())
    }

    fn update_benchmark_directory(&self, cx: &mut Context<Self>) {
        if let Some(directory) = self.selected_directory() {
            self.disks.update(cx, |disks, cx| {
                disks.set_default_directory(directory, cx);
            });
        }
    }

    fn click_entry(
        &mut self,
        path: &Path,
        is_dir: bool,
        event: &ClickEvent,
        cx: &mut Context<Self>,
    ) {
        let modifiers = event.modifiers();
        if self.mark_mode || modifiers.control || modifiers.platform {
            self.marks.toggle(path);
        } else if is_dir {
            self.navigate(path.to_path_buf());
        } else {
            self.selected = Some(path.to_path_buf());
        }
        cx.notify();
    }

    fn navigate(&mut self, path: PathBuf) {
        self.current = path;
        self.selected = None;
        self.page = 0;
    }

    fn render_analysis(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let current = self.current_node();
        let scanning = self.pending.is_some();
        let entry_count = current.map_or(0, |node| node.children.len());
        let last_page = entry_count.saturating_sub(1) / PAGE_SIZE;
        let page_start = self.page * PAGE_SIZE;
        let page_end = (page_start + PAGE_SIZE).min(entry_count);
        let children = current.map_or(&[][..], |node| &node.children[page_start..page_end]);

        let commands = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .child(button(
                "choose-folder",
                "Choose folder…",
                !self.choosing_folder,
                false,
                cx.listener(|this, _, _, cx| this.choose_folder(cx)),
            ))
            .child(button(
                "scan-refresh",
                "Rescan",
                self.requested.is_some() && !scanning,
                false,
                cx.listener(|this, _, _, cx| {
                    if let Some(path) = this.requested.clone() {
                        this.start_scan(path, cx);
                    }
                }),
            ))
            .when(scanning, |el| {
                el.child(button(
                    "scan-cancel",
                    "Cancel scan",
                    true,
                    false,
                    cx.listener(|this, _, _, cx| {
                        this.cancel();
                        this.status = Some("Scan cancelled.".into());
                        cx.notify();
                    }),
                ))
            });
        let status = if scanning {
            self.requested
                .as_ref()
                .map(|path| format!("Scanning {}…", path.display()))
        } else {
            self.status.clone()
        };

        let toolbar = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .child(button(
                "navigate-up",
                "Up",
                self.selected_directory()
                    .zip(self.scan.as_ref())
                    .is_some_and(|(directory, scan)| scan.root.path != directory),
                false,
                cx.listener(|this, _, _, cx| {
                    if let Some(parent) = this.current.parent().map(Path::to_path_buf) {
                        this.navigate(parent);
                        cx.notify();
                    }
                }),
            ))
            .child(button(
                "view-map",
                "Treemap",
                true,
                !self.list_mode,
                cx.listener(|this, _, _, cx| {
                    this.list_mode = false;
                    cx.notify();
                }),
            ))
            .child(button(
                "view-list",
                "List",
                true,
                self.list_mode,
                cx.listener(|this, _, _, cx| {
                    this.list_mode = true;
                    cx.notify();
                }),
            ))
            .child(button(
                "mark-mode",
                if self.mark_mode {
                    "Marking on"
                } else {
                    "Mark items"
                },
                current.is_some(),
                self.mark_mode,
                cx.listener(|this, _, _, cx| {
                    this.mark_mode = !this.mark_mode;
                    cx.notify();
                }),
            ))
            .when(last_page > 0, |el| {
                el.child(button(
                    "page-previous",
                    "Previous",
                    self.page > 0,
                    false,
                    cx.listener(|this, _, _, cx| {
                        this.page = this.page.saturating_sub(1);
                        cx.notify();
                    }),
                ))
                .child(div().text_color(rgb(MUTED)).child(format!(
                    "{}–{} of {entry_count}",
                    page_start + 1,
                    page_end
                )))
                .child(button(
                    "page-next",
                    "Next",
                    self.page < last_page,
                    false,
                    cx.listener(move |this, _, _, cx| {
                        if this.page < last_page {
                            this.page += 1;
                            cx.notify();
                        }
                    }),
                ))
            });

        let details = current.map(|node| {
            let selected = self
                .selected
                .as_deref()
                .and_then(|path| self.scan.as_ref()?.root.find(path));
            let summary = selected.map_or_else(
                || format!("{} logical · {entry_count} entries", human_size(node.size)),
                |file| format!("{} · {}", file.name, human_size(file.size)),
            );
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(node.path.display().to_string()),
                )
                .child(div().flex_shrink_0().text_color(rgb(MUTED)).child(summary))
        });

        div()
            .flex()
            .flex_1()
            .min_h_0()
            .flex_col()
            .bg(rgb(BACKGROUND))
            .text_color(rgb(TEXT))
            .text_sm()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(commands)
                    .children(status.map(|status| div().text_color(rgb(MARKED)).child(status)))
                    .children(details),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap_3()
                    .p_3()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .gap_3()
                            .child(toolbar)
                            .child(if self.list_mode {
                                self.render_list(children, cx)
                            } else {
                                self.render_map(children, window, cx)
                            }),
                    )
                    .child(self.render_review(cx)),
            )
    }

    fn render_map(&self, nodes: &[Node], window: &Window, cx: &Context<Self>) -> AnyElement {
        let mut map = div()
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .rounded_md()
            .bg(rgb(SURFACE));
        let visible: Vec<_> = nodes.iter().filter(|node| node.size > 0).collect();
        if visible.is_empty() {
            let message = if self.scan.is_none() {
                "Choose a folder to view its contents."
            } else {
                "This page has no sized entries. Use List to see zero-byte entries."
            };
            return map
                .child(div().p_4().text_color(rgb(MUTED)).child(message))
                .into_any_element();
        }

        let viewport = window.viewport_size();
        let area = Rect {
            x: 0.0,
            y: 0.0,
            w: f64::from((f32::from(viewport.width) - REVIEW_WIDTH - 36.0).max(1.0)),
            h: f64::from((f32::from(viewport.height) - 160.0).max(1.0)),
        };
        let weights: Vec<_> = visible.iter().map(|node| node.size as f64).collect();
        let rects = squarify(&weights, area);
        for (index, (node, rect)) in visible.into_iter().zip(rects).enumerate() {
            let path = node.path.clone();
            let is_dir = node.is_dir;
            let border = if self.marks.is_marked(&path) {
                MARKED
            } else if self.selected.as_deref() == Some(path.as_path()) {
                ACCENT
            } else {
                BACKGROUND
            };
            map = map.child(
                div()
                    .id(("map-entry", index))
                    .absolute()
                    .left(relative((rect.x / area.w) as f32))
                    .top(relative((rect.y / area.h) as f32))
                    .w(relative((rect.w / area.w) as f32))
                    .h(relative((rect.h / area.h) as f32))
                    .bg(rgb(kind_color(node.kind)))
                    .border_1()
                    .border_color(rgb(border))
                    .overflow_hidden()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, event, _, cx| {
                        this.click_entry(&path, is_dir, event, cx)
                    }))
                    .when(rect.w > 64.0 && rect.h > 32.0, |cell| {
                        cell.child(div().p_2().truncate().child(node.name.clone()))
                            .when(rect.h > 55.0, |cell| {
                                cell.child(div().px_2().child(human_size(node.size)))
                            })
                    }),
            );
        }
        map.into_any_element()
    }

    fn render_list(&self, nodes: &[Node], cx: &Context<Self>) -> AnyElement {
        div()
            .id(("entry-list", self.page))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .rounded_md()
            .bg(rgb(SURFACE))
            .children(nodes.iter().enumerate().map(|(index, node)| {
                let path = node.path.clone();
                let is_dir = node.is_dir;
                let badge = if self.marks.is_marked(&path) {
                    "Marked"
                } else if is_dir {
                    "Folder"
                } else {
                    "File"
                };
                div()
                    .id(("list-entry", index))
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(0x24354a)))
                    .on_click(cx.listener(move |this, event, _, cx| {
                        this.click_entry(&path, is_dir, event, cx)
                    }))
                    .child(div().w(px(62.)).text_color(rgb(MUTED)).child(badge))
                    .child(div().flex_1().min_w_0().truncate().child(node.name.clone()))
                    .child(div().flex_shrink_0().child(human_size(node.size)))
            }))
            .when(nodes.is_empty(), |el| {
                el.child(
                    div()
                        .p_4()
                        .text_color(rgb(MUTED))
                        .child("No entries to display."),
                )
            })
            .into_any_element()
    }

    fn render_review(&self, cx: &Context<Self>) -> Stateful<Div> {
        let mut panel = div()
            .id("review-panel")
            .w(px(REVIEW_WIDTH))
            .flex_shrink_0()
            .min_h_0()
            .overflow_y_scroll()
            .p_3()
            .rounded_md()
            .bg(rgb(SURFACE))
            .child(
                div()
                    .text_base()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Marked for review"),
            )
            .child(
                div()
                    .mt_1()
                    .text_color(rgb(MUTED))
                    .child("Use Mark items or Ctrl/Cmd-click."),
            )
            .when(!self.marks.is_empty(), |el| {
                el.child(div().my_2().child(button(
                    "clear-marks",
                    "Clear marks",
                    true,
                    false,
                    cx.listener(|this, _, _, cx| {
                        this.marks = MarkList::new();
                        cx.notify();
                    }),
                )))
            });
        if let Some(scan) = &self.scan {
            panel = panel.child(div().my_2().text_color(rgb(ACCENT)).child(format!(
                "{} marked · {} covered",
                self.marks.len(),
                human_size(self.marks.covered_size(&scan.root))
            )));
            for (index, path) in self.marks.sorted().into_iter().enumerate() {
                let Some(node) = scan.root.find(&path) else {
                    continue;
                };
                let size = if self.marks.has_marked_ancestor(&path) {
                    format!("{} · included in marked parent", human_size(node.size))
                } else {
                    human_size(node.size)
                };
                panel = panel.child(
                    div()
                        .id(("review-item", index))
                        .border_t_1()
                        .border_color(rgb(BORDER))
                        .py_2()
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(0x24354a)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.marks.toggle(&path);
                            cx.notify();
                        }))
                        .child(div().truncate().child(node.name.clone()))
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(MUTED))
                                .truncate()
                                .child(node.path.display().to_string()),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(MARKED))
                                .child(format!("{size} · click to unmark")),
                        ),
                );
            }
            if scan.issue_count > 0 {
                panel = panel.child(div().mt_4().text_color(rgb(MARKED)).child(format!(
                    "Incomplete scan · {} errors ({} shown)",
                    scan.issue_count,
                    scan.issues.len()
                )));
                for issue in &scan.issues {
                    panel = panel.child(div().mt_2().text_xs().child(format!(
                        "{}: {}",
                        issue.path.display(),
                        issue.message
                    )));
                }
            }
        }
        panel
    }
}

impl Drop for TreemapApp {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Render for TreemapApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs = div()
            .flex()
            .items_center()
            .gap_2()
            .p_3()
            .border_b_1()
            .border_color(rgb(BORDER))
            .child(button(
                "analysis-tab",
                "Analysis",
                true,
                !self.show_disks,
                cx.listener(|this, _, _, cx| {
                    this.show_disks = false;
                    cx.notify();
                }),
            ))
            .child(button(
                "disks-tab",
                "Disks",
                true,
                self.show_disks,
                cx.listener(|this, _, _, cx| {
                    this.show_disks = true;
                    this.update_benchmark_directory(cx);
                    cx.notify();
                }),
            ));
        let content = if self.show_disks {
            self.disks.clone().into_any_element()
        } else {
            self.render_analysis(window, cx).into_any_element()
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(BACKGROUND))
            .text_color(rgb(TEXT))
            .child(tabs)
            .child(content)
    }
}

fn sort_by_size(node: &mut Node, cancelled: &AtomicBool) -> io::Result<()> {
    if cancelled.load(Ordering::Relaxed) {
        return Err(io::Error::from(io::ErrorKind::Interrupted));
    }
    node.children
        .sort_by(|a, b| b.size.cmp(&a.size).then(a.path.cmp(&b.path)));
    for child in &mut node.children {
        sort_by_size(child, cancelled)?;
    }
    Ok(())
}

fn main() {
    let path = std::env::args_os().nth(1).map(PathBuf::from);
    Application::new().run(move |cx: &mut App| {
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let bounds = Bounds::centered(None, size(px(1160.), px(780.)), cx);
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(700.), px(480.))),
                app_id: Some("org.fileanarust.FileAnaRust".into()),
                ..Default::default()
            },
            |window, cx| {
                window.set_window_title("FileAnaRust");
                cx.new(|cx| TreemapApp::new(path, cx))
            },
        );
        match opened {
            Ok(_) => cx.activate(true),
            Err(error) => {
                eprintln!("FileAnaRust could not open its window: {error}");
                std::process::exit(1);
            }
        }
    });
}
