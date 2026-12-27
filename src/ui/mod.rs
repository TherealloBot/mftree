//! The window: WizTree's layout with Zed's look.
mod browser;
mod lists;
mod map;
mod theme;
mod view;

use browser::{Browser, Col, List, Sort, Tab};
use gpui::{
    App, AppContext, Bounds, ClipboardItem, Context, FocusHandle, KeyDownEvent, MouseMoveEvent, Pixels, TaskExt, TitlebarOptions,
    Window, WindowBounds, WindowOptions, px, size,
};
use mftree::{
    Method, Progress, Scan, export,
    filter::Filter,
    fmt, shellmenu,
    tree::{Node, Tree},
    win::{self, Drive},
};
use std::{
    io::Write,
    os::windows::process::CommandExt,
    sync::{Arc, atomic::Ordering::Relaxed},
    time::{Duration, Instant},
};

const ROW: f32 = 24.0;
const STATUS_BAR: f32 = 26.0;
const MAX_FILES: usize = 1000;

#[derive(Clone, Copy, PartialEq)]
enum Field {
    Search,
    Include,
    Exclude,
}

struct Input {
    text: String,
    focus: FocusHandle,
    /// What is wrong with the filter in it.
    error: Option<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Drag {
    /// The bar above the treemap.
    Split,
    /// A scrollbar, and where on it the mouse took hold.
    Thumb(List, Pixels),
}

struct Running {
    progress: Arc<Progress>,
    path: String,
    since: Instant,
}

struct Loaded {
    method: Method,
    skipped: u32,
    took: Duration,
    /// Everything found. The browser shows this, or what the filters leave of it.
    full: Arc<Tree>,
    browser: Browser,
}

impl Loaded {
    fn is_filtered(&self) -> bool {
        !Arc::ptr_eq(&self.full, &self.browser.tree)
    }

    fn show(&mut self, tree: Arc<Tree>) {
        self.browser = Browser::new(tree, self.browser.tab, self.browser.sort);
    }
}

/// A message in the status bar.
struct Note {
    text: String,
    is_error: bool,
}

pub struct Mftree {
    admin: bool,
    drives: Vec<Drive>,
    drive: usize,
    running: Option<Running>,
    loaded: Option<Loaded>,
    note: Option<Note>,
    inputs: [Input; 3],
    filter_bar: bool,
    drive_menu: bool,
    drag: Option<Drag>,
    map: Option<map::Drawn>,
    map_height: Pixels,
    focus: FocusHandle,
}

impl Mftree {
    fn new(start: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            admin: win::is_admin(),
            drives: vec![],
            drive: 0,
            running: None,
            loaded: None,
            note: None,
            inputs: std::array::from_fn(|_| Input { text: String::new(), focus: cx.focus_handle(), error: None }),
            filter_bar: false,
            drive_menu: false,
            drag: None,
            map: None,
            map_height: px(260.0),
            focus: cx.focus_handle(),
        };
        this.refresh_drives();
        let wanted = start.as_deref().and_then(|s| s.chars().next()).unwrap_or('C').to_ascii_uppercase();
        this.drive = this.drives.iter().position(|d| d.letter == wanted).unwrap_or(0);
        window.focus(&this.focus, cx);
        if let Some(path) = start {
            this.start(path, cx)
        }
        this
    }

    /// Runs `work` on another thread, then `done` with its result.
    fn background<T: Send + 'static>(
        cx: &mut Context<Self>,
        work: impl FnOnce() -> T + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        let job = cx.background_executor().spawn(async move { work() });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            this.update(cx, |this, cx| {
                done(this, result, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn tell(&mut self, text: impl Into<String>) {
        self.note = Some(Note { text: text.into(), is_error: false });
    }

    fn complain(&mut self, text: impl Into<String>) {
        self.note = Some(Note { text: text.into(), is_error: true });
    }

    /// Does something to the browser, if there is one, and repaints.
    fn browse(&mut self, cx: &mut Context<Self>, act: impl FnOnce(&mut Browser)) {
        if let Some(l) = &mut self.loaded {
            act(&mut l.browser);
            cx.notify();
        }
    }

    fn refresh_drives(&mut self) {
        self.drives = Drive::all();
        self.drive = self.drive.min(self.drives.len().saturating_sub(1));
    }

    fn scan_drive(&mut self, cx: &mut Context<Self>) {
        self.refresh_drives();
        if let Some(d) = self.drives.get(self.drive) {
            self.start(d.path(), cx)
        }
    }

    fn start(&mut self, path: String, cx: &mut Context<Self>) {
        self.stop();
        self.note = None;
        let progress = Arc::new(Progress::default());
        self.running = Some(Running { progress: progress.clone(), path: path.clone(), since: Instant::now() });
        let watched = progress.clone();
        Self::background(
            cx,
            move || mftree::scan(&path, &watched),
            move |this, result, cx| {
                let is_current = this.running.as_ref().is_some_and(|r| Arc::ptr_eq(&r.progress, &progress));
                if !is_current {
                    return;
                }
                this.running = None;
                match result {
                    Ok(scan) => this.load(scan, cx),
                    Err(e) => this.complain(format!("Scan failed: {e}")),
                }
            },
        );
        cx.spawn(async move |this, cx| {
            let repaint = |this: &mut Self, cx: &mut Context<Self>| {
                cx.notify();
                this.running.is_some()
            };
            while this.update(cx, repaint).unwrap_or(false) {
                cx.background_executor().timer(Duration::from_millis(80)).await;
            }
        })
        .detach();
        cx.notify();
    }

    fn stop(&mut self) {
        if let Some(r) = self.running.take() {
            r.progress.cancel.store(true, Relaxed)
        }
    }

    fn load(&mut self, scan: Scan, cx: &mut Context<Self>) {
        let default = (Tab::Tree, Sort { by: Col::Size, descending: true });
        let (tab, sort) = self.loaded.as_ref().map_or(default, |l| (l.browser.tab, l.browser.sort));
        let full = Arc::new(scan.tree);
        let browser = Browser::new(full.clone(), tab, sort);
        self.loaded = Some(Loaded { method: scan.method, skipped: scan.skipped, took: scan.took, full, browser });
        self.search(cx);
        self.apply_filters(cx);
    }

    fn input(&mut self, field: Field) -> &mut Input {
        &mut self.inputs[field as usize]
    }

    fn filter(&mut self, field: Field) -> Option<Filter> {
        let input = self.input(field);
        let (filter, error) = Filter::new(&input.text).map_or_else(|e| (None, Some(e)), |f| (Some(f), None));
        input.error = error;
        filter
    }

    fn filter_texts(&self) -> [String; 2] {
        [Field::Include, Field::Exclude].map(|f| self.inputs[f as usize].text.clone())
    }

    /// Shows only what the include and exclude filters leave.
    fn apply_filters(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let (include, exclude) = (self.filter(Field::Include), self.filter(Field::Exclude));
        let (Some(include), Some(exclude)) = (include, exclude) else { return };
        let Some(l) = &mut self.loaded else { return };
        if include.is_empty() && exclude.is_empty() {
            if l.is_filtered() {
                l.show(l.full.clone());
                self.search(cx);
            }
            return;
        }
        let (full, from) = (l.full.clone(), l.full.clone());
        let texts = self.filter_texts();
        Self::background(
            cx,
            move || Arc::new(full.filtered(&include, &exclude)),
            move |this, tree, cx| {
                let is_current = this.filter_texts() == texts;
                if let Some(l) = this.loaded.as_mut().filter(|l| is_current && Arc::ptr_eq(&l.full, &from)) {
                    l.show(tree);
                    this.search(cx);
                }
            },
        );
    }

    fn search(&mut self, cx: &mut Context<Self>) {
        let Some(filter) = self.filter(Field::Search) else { return };
        let Some(l) = &self.loaded else { return };
        let (tree, from) = (l.browser.tree.clone(), l.browser.tree.clone());
        let text = self.input(Field::Search).text.clone();
        Self::background(
            cx,
            move || tree.search(&filter, MAX_FILES),
            move |this, files, _| {
                let is_current = this.input(Field::Search).text == text;
                if let Some(l) = this.loaded.as_mut().filter(|l| is_current && Arc::ptr_eq(&l.browser.tree, &from)) {
                    l.browser.set_files(files);
                }
            },
        );
    }

    /// Reacts to new text in a box. The filters wait for Enter, but emptying one takes effect at once.
    fn edited(&mut self, field: Field, cx: &mut Context<Self>) {
        let is_empty = self.input(field).text.is_empty();
        match field {
            Field::Search => {
                self.browse(cx, |b| b.show(if is_empty { Tab::Tree } else { Tab::Files }));
                self.search(cx);
            }
            _ if is_empty => self.apply_filters(cx),
            _ => {}
        }
        cx.notify();
    }

    fn input_key(&mut self, field: Field, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let text = &mut self.input(field).text;
        match k.key.as_str() {
            "enter" => {
                match field {
                    Field::Search => self.browse(cx, |b| {
                        if let (Tab::Files, Some(first)) = (b.tab, b.files.first()) {
                            b.select(*first)
                        }
                    }),
                    _ => self.apply_filters(cx),
                }
                window.focus(&self.focus, cx);
            }
            "escape" if text.is_empty() => window.focus(&self.focus, cx),
            "escape" => {
                text.clear();
                self.edited(field, cx);
            }
            "backspace" => {
                if k.modifiers.control {
                    text.clear()
                } else {
                    text.pop();
                }
                self.edited(field, cx);
            }
            "v" if k.modifiers.control => {
                let pasted = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
                text.extend(pasted.chars().filter(|c| !c.is_control()));
                self.edited(field, cx);
            }
            _ => match &k.key_char {
                Some(c) if !c.chars().any(char::is_control) => {
                    text.push_str(c);
                    self.edited(field, cx);
                }
                _ => return,
            },
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let control = e.keystroke.modifiers.control;
        match e.keystroke.key.as_str() {
            "f5" => self.scan_drive(cx),
            "f" if control => window.focus(&self.input(Field::Search).focus.clone(), cx),
            "escape" => {
                self.drive_menu = false;
                self.browse(cx, |b| b.menu = None);
            }
            "a" if control => self.browse(cx, |b| {
                if b.tab == Tab::Files {
                    b.select_all_files()
                }
            }),
            _ => self.browse(cx, |b| _ = b.press(e)),
        }
        cx.notify();
    }

    fn mouse_move(&mut self, e: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self.drag else { return };
        match drag {
            _ if !e.dragging() => self.drag = None,
            Drag::Split => {
                let h = window.viewport_size().height;
                self.map_height = (h - px(STATUS_BAR) - e.position.y).clamp(px(60.0), (h - px(260.0)).max(px(60.0)));
            }
            Drag::Thumb(list, grab) => {
                self.browse(cx, |b| b.drag_scrollbar(list, e.position.y - b.list_bounds(list).origin.y - grab))
            }
        }
        cx.notify();
    }

    fn path(&self, node: Node) -> String {
        self.loaded.as_ref().map(|l| l.browser.tree.path(node)).unwrap_or_default()
    }

    /// Opens the menu Explorer would show for this item.
    fn system_menu(&mut self, node: Node, cx: &mut Context<Self>) {
        let path = self.path(node);
        Self::background(
            cx,
            // Shell extensions expect a thread of their own.
            move || std::thread::spawn(move || shellmenu::show(&path)).join(),
            |this, result, _| match result {
                Ok(Ok(())) => {}
                Ok(Err(e)) => this.complain(format!("Windows menu: {e}")),
                Err(_) => this.complain("Windows menu: it stopped working"),
            },
        );
    }

    fn show_in_explorer(&mut self, node: Node, _: &mut Context<Self>) {
        // Explorer needs its own quoting. Windows names cannot contain quotes.
        let select = format!("/select,\"{}\"", self.path(node));
        if let Err(e) = std::process::Command::new("explorer.exe").raw_arg(select).spawn() {
            self.complain(format!("Could not open Explorer: {e}"));
        }
    }

    fn copy_paths(&mut self, node: Node, cx: &mut Context<Self>) {
        if let Some(l) = &self.loaded {
            cx.write_to_clipboard(ClipboardItem::new_string(l.browser.paths(node).join("\r\n")))
        }
    }

    fn restart_as_admin(&mut self, cx: &mut Context<Self>) {
        let drive = self.drives.get(self.drive).map(Drive::path);
        // In the background, because the prompt can stay open for minutes.
        Self::background(
            cx,
            move || restart_as_admin(drive.as_deref()),
            |_, restarted, cx| {
                if restarted {
                    cx.quit()
                }
            },
        );
    }

    /// Asks where to save, then writes `node` and everything below it as CSV.
    fn export(&mut self, node: Node, cx: &mut Context<Self>) {
        let Some(l) = &self.loaded else { return };
        let tree = l.browser.tree.clone();
        let name = tree.name(node).trim_end_matches(':').rsplit('\\').next().unwrap_or("disk").to_string();
        let folder = std::env::home_dir().map(|h| h.join("Documents")).filter(|d| d.is_dir()).unwrap_or_default();
        let choice = cx.prompt_for_new_path(&folder, Some(&format!("mftree-{name}.csv")));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = choice.await else { return };
            this.update(cx, |this, cx| {
                this.tell("Exporting…");
                cx.notify();
                let shown = path.display().to_string();
                let write = move || {
                    let mut file = std::fs::File::create(&path)?;
                    // Excel only reads UTF-8 with a byte order mark.
                    file.write_all("\u{FEFF}".as_bytes())?;
                    export::write_csv(&tree, node, u32::MAX, |_| true, &mut file)
                };
                Self::background(cx, write, move |this, result: std::io::Result<u64>, _| match result {
                    Ok(rows) => this.tell(format!("Exported {} rows to {shown}", fmt::count(rows))),
                    Err(e) => this.complain(format!("Export failed: {e}")),
                });
            })
            .ok();
        })
        .detach();
    }
}

/// True if an elevated copy is taking over.
pub fn restart_as_admin(path: Option<&str>) -> bool {
    // --no-uac stops the copy from asking again.
    let args: Vec<String> = ["--no-uac"].into_iter().chain(path).map(String::from).collect();
    matches!(win::start_as_admin(&args, true), Ok(Some(_)))
}

pub fn run(start: Option<String>) {
    gpui_platform::application().run(move |cx: &mut App| {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(1180.0), px(800.0)), cx))),
            titlebar: Some(TitlebarOptions { title: Some("mftree".into()), appears_transparent: true, ..Default::default() }),
            window_min_size: Some(size(px(760.0), px(480.0))),
            ..Default::default()
        };
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        cx.open_window(options, |window, cx| {
            // After a UAC prompt, Windows would leave the window behind others.
            window.activate_window();
            cx.new(|cx| Mftree::new(start, window, cx))
        })
        .detach_and_log_err(cx);
    });
}
