use std::path::PathBuf;

use fm_core::disk::{
    self, Benchmark, BenchmarkSample, Drive, DriveHealth, HealthStatus, Smartctl,
    BENCHMARK_DESCRIPTION, BENCHMARK_FILE_MIB, BENCHMARK_RANDOM_OPERATIONS,
};
use gpui::prelude::FluentBuilder;
use gpui::*;

const TEXT: u32 = 0xe5edf7;
const MUTED: u32 = 0x9fb0c7;
const SURFACE: u32 = 0x1c2638;
const BACKGROUND: u32 = 0x111927;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Health,
    Benchmark,
}

pub struct DiskView {
    section: Section,
    drives: Vec<Drive>,
    selected_drive: Option<usize>,
    health: Option<Result<DriveHealth, String>>,
    health_notice: Option<String>,
    inspecting: bool,
    directory: PathBuf,
    choosing: bool,
    running: bool,
    benchmark: Option<Result<Benchmark, String>>,
}

impl DiskView {
    pub fn new(directory: PathBuf) -> Self {
        Self {
            section: Section::Health,
            drives: Vec::new(),
            selected_drive: None,
            health: None,
            health_notice: None,
            inspecting: false,
            directory,
            choosing: false,
            running: false,
            benchmark: None,
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.inspecting {
            return;
        }
        self.inspecting = true;
        let previous = self
            .selected_drive
            .and_then(|index| self.drives.get(index).cloned());
        self.drives.clear();
        self.selected_drive = None;
        self.health = None;
        self.health_notice = None;
        cx.notify();

        let work = cx.background_executor().spawn(async move {
            let smartctl = Smartctl::find()?;
            let discovery = smartctl.discover()?;
            let selected = previous
                .and_then(|previous| discovery.drives.iter().position(|drive| *drive == previous))
                .unwrap_or(0);
            let health = discovery
                .drives
                .get(selected)
                .map(|drive| smartctl.read(drive).map_err(|error| error.to_string()));
            Ok::<_, std::io::Error>((discovery, selected, health))
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |view, cx| {
                view.inspecting = false;
                match result {
                    Ok((discovery, selected, health)) => {
                        view.selected_drive = health.as_ref().map(|_| selected);
                        view.health = health;
                        view.drives = discovery.drives;
                        let mut notices = discovery.messages;
                        if view.drives.is_empty() {
                            notices.push("No SMART devices found. Check the connection, controller support, and device access permissions.".into());
                        }
                        if !notices.is_empty() {
                            view.health_notice = Some(notices.join("\n"));
                        }
                    }
                    Err(error) => view.health_notice = Some(error.to_string()),
                }
                cx.notify();
            });
        }).detach();
    }

    fn select_drive(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.inspecting || self.selected_drive == Some(index) {
            return;
        }
        let Some(drive) = self.drives.get(index).cloned() else {
            return;
        };
        self.inspecting = true;
        self.selected_drive = Some(index);
        self.health = None;
        cx.notify();

        let work = cx
            .background_executor()
            .spawn(async move { Smartctl::find().and_then(|smartctl| smartctl.read(&drive)) });
        cx.spawn(async move |this, cx| {
            let result = work.await.map_err(|error| error.to_string());
            let _ = this.update(cx, |view, cx| {
                view.inspecting = false;
                view.health = Some(result);
                cx.notify();
            });
        })
        .detach();
    }

    fn choose_directory(&mut self, cx: &mut Context<Self>) {
        if self.running || self.choosing {
            return;
        }
        self.choosing = true;
        cx.notify();
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose benchmark folder".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = picker.await;
            let _ = this.update(cx, |view, cx| {
                view.choosing = false;
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.into_iter().next() {
                            view.directory = path;
                            view.benchmark = None;
                        }
                    }
                    Ok(Ok(None)) => {}
                    Ok(Err(error)) => view.benchmark = Some(Err(error.to_string())),
                    Err(error) => view.benchmark = Some(Err(error.to_string())),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn run_benchmark(&mut self, cx: &mut Context<Self>) {
        if self.running || self.choosing {
            return;
        }
        self.running = true;
        self.benchmark = None;
        cx.notify();
        let directory = self.directory.clone();
        let work = cx
            .background_executor()
            .spawn(async move { disk::benchmark(&directory).map_err(|error| error.to_string()) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |view, cx| {
                view.running = false;
                view.benchmark = Some(result);
                cx.notify();
            });
        })
        .detach();
    }

    fn render_health(&self, cx: &mut Context<Self>) -> Div {
        let mut panel = div().flex().flex_col().gap_3().child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    button("refresh-smart", "Read SMART", false, !self.inspecting)
                        .on_click(cx.listener(|view, _: &ClickEvent, _, cx| view.refresh(cx))),
                )
                .when(self.inspecting, |row| {
                    row.child(muted("Reading SMART data…"))
                }),
        );
        if let Some(notice) = &self.health_notice {
            panel = panel.child(muted(notice.clone()));
        }
        if self.drives.is_empty() && self.health_notice.is_none() && !self.inspecting {
            panel = panel.child(muted(
                "Read SMART to discover drives and inspect their health.",
            ));
        }
        for (index, drive) in self.drives.iter().enumerate() {
            let label = format!(
                "{}  {}",
                drive.protocol.as_deref().unwrap_or("Drive"),
                drive.name,
            );
            panel = panel.child(
                button(
                    ("smart-drive", index),
                    label,
                    self.selected_drive == Some(index),
                    !self.inspecting,
                )
                .on_click(cx.listener(move |view, _, _, cx| view.select_drive(index, cx))),
            );
        }
        match &self.health {
            Some(Err(error)) => panel.child(muted(format!("SMART unavailable: {error}"))),
            Some(Ok(health)) => panel.child(health_details(health)),
            None => panel,
        }
    }

    fn render_benchmark(&self, cx: &mut Context<Self>) -> Div {
        let enabled = !self.running && !self.choosing;
        let mut panel = div().flex().flex_col().gap_3()
            .child(muted("Benchmark folder"))
            .child(div().child(self.directory.display().to_string()))
            .child(div().flex().flex_wrap().gap_3()
                .child(button("benchmark-folder", "Choose folder", false, enabled)
                    .on_click(cx.listener(|view, _, _, cx| view.choose_directory(cx))))
                .child(button("run-benchmark", "Run benchmark", true, enabled)
                    .on_click(cx.listener(|view, _, _, cx| view.run_benchmark(cx)))))
            .child(muted(format!(
                "{BENCHMARK_FILE_MIB} MiB temporary file · {BENCHMARK_RANDOM_OPERATIONS} random operations per direction"
            )))
            .child(muted(BENCHMARK_DESCRIPTION));
        if self.running {
            panel = panel.child(muted("Benchmark running…"));
        }
        match &self.benchmark {
            Some(Err(error)) => panel.child(muted(format!("Benchmark failed: {error}"))),
            Some(Ok(result)) => panel.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_4()
                    .rounded_md()
                    .bg(rgb(SURFACE))
                    .child(result.directory.display().to_string())
                    .child(table_row([
                        "Workload".into(),
                        "Read".into(),
                        "Write".into(),
                    ]))
                    .child(benchmark_row(
                        "Sequential · 1 MiB",
                        result.sequential_read,
                        result.sequential_write,
                        false,
                    ))
                    .child(benchmark_row(
                        "Random · 4 KiB",
                        result.random_read,
                        result.random_write,
                        true,
                    )),
            ),
            None => panel,
        }
    }
}

impl Render for DiskView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match self.section {
            Section::Health => self.render_health(cx),
            Section::Benchmark => self.render_benchmark(cx),
        };
        div()
            .id("disk-diagnostics")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_y_scroll()
            .gap_4()
            .p_5()
            .bg(rgb(BACKGROUND))
            .text_color(rgb(TEXT))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        button(
                            "health-tab",
                            "Drive health",
                            self.section == Section::Health,
                            true,
                        )
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.section = Section::Health;
                            cx.notify();
                        })),
                    )
                    .child(
                        button(
                            "benchmark-tab",
                            "Benchmark",
                            self.section == Section::Benchmark,
                            true,
                        )
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.section = Section::Benchmark;
                            cx.notify();
                        })),
                    ),
            )
            .child(content)
    }
}

fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    active: bool,
    enabled: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .px_3()
        .py_2()
        .rounded_md()
        .bg(rgb(if active { 0x2b5273 } else { SURFACE }))
        .text_color(rgb(if enabled { TEXT } else { MUTED }))
        .when(enabled, |button| {
            button
                .cursor_pointer()
                .hover(|style| style.bg(rgb(0x345b7c)))
        })
        .child(label.into())
}

fn muted(text: impl Into<SharedString>) -> Div {
    div().text_sm().text_color(rgb(MUTED)).child(text.into())
}

fn health_details(health: &DriveHealth) -> Div {
    let color = match health.status {
        HealthStatus::Passed => 0x8ee0b1,
        HealthStatus::Warning => 0xf6d081,
        HealthStatus::Failing => 0xff9d9d,
        HealthStatus::Unknown => MUTED,
    };
    let mut panel = div()
        .flex()
        .flex_col()
        .gap_2()
        .p_4()
        .rounded_md()
        .bg(rgb(SURFACE))
        .child(div().text_lg().text_color(rgb(color)).child(format!(
            "SMART  {}{}",
            health.status,
            if health.incomplete {
                " · partial data"
            } else {
                ""
            },
        )));
    for (label, value) in &health.readings {
        panel = panel.child(table_row([label.to_string(), value.clone()]));
    }
    for message in &health.messages {
        panel = panel.child(muted(message.clone()));
    }
    if !health.attributes.is_empty() {
        panel = panel
            .child(div().mt_2().child("ATA SMART attributes"))
            .child(table_row(
                [
                    "ID / Attribute",
                    "Value",
                    "Worst",
                    "Threshold",
                    "Raw",
                    "Threshold failure",
                ]
                .map(str::to_owned),
            ));
        for attr in &health.attributes {
            let number = |value: Option<u8>| value.map_or_else(|| "–".into(), |v| v.to_string());
            panel = panel.child(table_row([
                format!("{:03} {}", attr.id, attr.name),
                number(attr.value),
                number(attr.worst),
                number(attr.thresh),
                attr.raw().unwrap_or("–").into(),
                attr.when_failed.as_deref().unwrap_or("").into(),
            ]));
        }
    }
    panel
}

fn table_row<const N: usize>(columns: [String; N]) -> Div {
    div()
        .flex()
        .gap_3()
        .text_sm()
        .children(columns.into_iter().enumerate().map(|(index, text)| {
            div()
                .min_w_0()
                .when(index == 0, |cell| {
                    cell.flex_basis(px(190.0)).flex_shrink_0()
                })
                .when(index != 0, |cell| cell.flex_1())
                .child(text)
        }))
}

fn benchmark_row(
    label: &str,
    read: BenchmarkSample,
    write: BenchmarkSample,
    show_iops: bool,
) -> Div {
    let value = |sample: BenchmarkSample| {
        let rate = format!("{:.1} MiB/s", sample.mib_per_second());
        if show_iops {
            format!("{rate} · {:.0} IOPS", sample.iops())
        } else {
            rate
        }
    };
    table_row([label.into(), value(read), value(write)])
}

// The main application can also embed an Entity<DiskView> as a tab.
pub fn open(directory: PathBuf, cx: &mut App) {
    let bounds = Bounds::centered(None, size(px(960.0), px(720.0)), cx);
    if let Err(error) = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("FileAnaRust · Disk tools".into()),
                ..Default::default()
            }),
            ..Default::default()
        },
        |_, cx| cx.new(|_| DiskView::new(directory)),
    ) {
        eprintln!("fm-app: unable to open disk tools: {error}");
    }
}
