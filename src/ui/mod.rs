//! The window: WizTree's layout with Zed's look.
mod theme;
mod view;

use gpui::{
    App, AppContext, Bounds, ClipboardItem, Context, FocusHandle, KeyDownEvent, MouseMoveEvent, Pixels, Point, ScrollStrategy,
    TaskExt, TitlebarOptions, UniformListScrollHandle, Window, WindowBounds, WindowOptions, point, px, size,
};
use mftree::{
    Method, Progress, export,
    tree::{Node, Tree},
    treemap::{self, Cell as Block},
    win::{self, Drive},
};
use std::{
    cell::Cell,
    collections::HashSet,
    io::Write,
    rc::Rc,
    sync::{Arc, atomic::Ordering::Relaxed},
    time::{Duration, Instant},
};

const ROW: f32 = 24.0;
const MAX_FILES: usize = 1000;

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Tree,
    Files,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Col {
    Name,
    Percent,
    Size,
    Alloc,
    Files,
    Folders,
    Modified,
}

#[derive(Clone, Copy, PartialEq)]
enum List {
    Tree,
    Files,
    Types,
}

#[derive(Clone, Copy, PartialEq)]
enum Drag {
    Split,
    /// Where on the thumb it was grabbed.
    Thumb(List, Pixels),
}

#[derive(Clone, Copy)]
struct Row {
    node: Node,
    depth: u16,
}

struct Scan {
    tree: Arc<Tree>,
    method: Method,
    took: Duration,
}

struct Running {
    progress: Arc<Progress>,
    path: String,
    since: Instant,
}

/// Cached treemap for one size and folder.
#[derive(Default, Clone)]
struct Map {
    key: (u32, u32, Node),
    cells: Rc<Vec<Block>>,
}

pub struct Mftree {
    drives: Vec<Drive>,
    drive: usize,
    admin: bool,
    running: Option<Running>,
    scan: Option<Scan>,
    error: Option<String>,
    /// Export status, and whether it is an error.
    note: Option<(String, bool)>,

    tab: Tab,
    rows: Rc<Vec<Row>>,
    open: HashSet<Node>,
    selected: Option<Node>,
    sort: (Col, bool),
    files: Rc<Vec<Node>>,
    filter: String,
    filter_run: usize,
    type_filter: Option<u32>,

    map: Map,
    map_root: Node,
    map_height: Pixels,
    hovered: Option<Node>,

    menu: Option<(Point<Pixels>, Node)>,
    drive_menu: bool,
    /// Where the drive button was last drawn.
    drive_button: Rc<Cell<Bounds<Pixels>>>,
    drag: Option<Drag>,
    focus: FocusHandle,
    filter_focus: FocusHandle,
    tree_scroll: UniformListScrollHandle,
    file_scroll: UniformListScrollHandle,
    type_scroll: UniformListScrollHandle,
}

impl Mftree {
    fn new(start: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let drives = win::drives();
        let wanted = start.as_deref().and_then(|s| s.chars().next()).unwrap_or('C').to_ascii_uppercase();
        let mut this = Self {
            drive: drives.iter().position(|d| d.letter == wanted).unwrap_or(0),
            drives,
            admin: win::is_admin(),
            running: None,
            scan: None,
            error: None,
            note: None,
            tab: Tab::Tree,
            rows: Rc::default(),
            open: HashSet::new(),
            selected: None,
            sort: (Col::Size, true),
            files: Rc::default(),
            filter: String::new(),
            filter_run: 0,
            type_filter: None,
            map: Map::default(),
            map_root: 0,
            map_height: px(260.0),
            hovered: None,
            menu: None,
            drive_menu: false,
            drive_button: Rc::default(),
            drag: None,
            focus: cx.focus_handle(),
            filter_focus: cx.focus_handle(),
            tree_scroll: UniformListScrollHandle::new(),
            file_scroll: UniformListScrollHandle::new(),
            type_scroll: UniformListScrollHandle::new(),
        };
        window.focus(&this.focus, cx);
        if let Some(path) = start {
            this.start(path, cx)
        }
        this
    }

    fn tree(&self) -> Option<&Arc<Tree>> {
        self.scan.as_ref().map(|s| &s.tree)
    }

    fn start(&mut self, path: String, cx: &mut Context<Self>) {
        self.stop();
        self.error = None;
        self.note = None;
        let progress = Arc::new(Progress::default());
        let since = Instant::now();
        self.running = Some(Running { progress: progress.clone(), path: path.clone(), since });
        let job = cx.background_executor().spawn({
            let progress = progress.clone();
            async move { mftree::scan(&path, &progress) }
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let took = since.elapsed();
            this.update(cx, |this, cx| {
                // A newer scan may have replaced this one.
                if !this.running.as_ref().is_some_and(|r| Arc::ptr_eq(&r.progress, &progress)) {
                    return;
                }
                this.running = None;
                match result {
                    Ok((tree, method)) => this.show(Scan { tree: Arc::new(tree), method, took }, cx),
                    Err(e) => this.error = Some(e.to_string()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        // Repaint while the progress numbers move.
        cx.spawn(async move |this, cx| {
            while this
                .update(cx, |this, cx| {
                    cx.notify();
                    this.running.is_some()
                })
                .unwrap_or(false)
            {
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

    fn scan_drive(&mut self, cx: &mut Context<Self>) {
        self.drives = win::drives();
        self.drive = self.drive.min(self.drives.len().saturating_sub(1));
        if let Some(d) = self.drives.get(self.drive) {
            self.start(format!("{}:", d.letter), cx)
        }
    }

    fn show(&mut self, scan: Scan, cx: &mut Context<Self>) {
        self.scan = Some(scan);
        self.open = HashSet::from([0]);
        self.selected = Some(0);
        self.type_filter = None;
        self.map = Map::default();
        self.map_root = 0;
        self.hovered = None;
        self.menu = None;
        for l in [List::Tree, List::Files, List::Types] {
            self.handle(l).0.borrow().base_handle.set_offset(point(px(0.0), px(0.0)))
        }
        self.rebuild();
        self.find_files(cx);
    }

    fn sorted_children(&self, tree: &Tree, node: Node) -> Vec<Node> {
        let mut v = tree.children(node).to_vec();
        match self.sort.0 {
            Col::Name => v.sort_by_cached_key(|n| (!tree.is_dir(*n), tree.name(*n).to_lowercase())),
            Col::Percent | Col::Size => v.sort_by_key(|n| tree.size(*n)),
            Col::Alloc => v.sort_by_key(|n| tree.alloc(*n)),
            Col::Files => v.sort_by_key(|n| tree.files(*n)),
            Col::Folders => v.sort_by_key(|n| tree.folders(*n)),
            Col::Modified => v.sort_by_key(|n| tree.mtime(*n)),
        }
        if self.sort.1 {
            v.reverse()
        }
        v
    }

    /// Lists every visible row from the set of open folders.
    fn rebuild(&mut self) {
        let Some(tree) = self.tree().cloned() else { return };
        let (mut rows, mut todo) = (vec![], vec![Row { node: 0, depth: 0 }]);
        while let Some(row) = todo.pop() {
            rows.push(row);
            if self.open.contains(&row.node) {
                todo.extend(
                    self.sorted_children(&tree, row.node).into_iter().rev().map(|node| Row { node, depth: row.depth + 1 }),
                );
            }
        }
        self.rows = Rc::new(rows);
    }

    fn toggle(&mut self, node: Node) {
        if !self.tree().is_some_and(|t| !t.children(node).is_empty()) {
            return;
        }
        if !self.open.remove(&node) {
            self.open.insert(node);
        }
        self.rebuild();
    }

    fn sort_by(&mut self, col: Col) {
        self.sort = if self.sort.0 == col { (col, !self.sort.1) } else { (col, col != Col::Name) };
        self.rebuild();
    }

    /// Selects a node and opens the tree down to it.
    fn reveal(&mut self, node: Node) {
        let Some(tree) = self.tree().cloned() else { return };
        self.selected = Some(node);
        let mut path = tree.ancestry(node);
        path.pop();
        let before = self.open.len();
        self.open.extend(path);
        if self.open.len() != before {
            self.rebuild()
        }
        if let Some(i) = self.rows.iter().position(|r| r.node == node) {
            self.tree_scroll.scroll_to_item(i, ScrollStrategy::Center)
        }
    }

    fn find_files(&mut self, cx: &mut Context<Self>) {
        let Some(tree) = self.tree().cloned() else { return };
        self.filter_run += 1;
        let (run, filter) = (self.filter_run, self.filter.clone());
        let job = cx.background_executor().spawn(async move { tree.largest_files(&filter, MAX_FILES) });
        cx.spawn(async move |this, cx| {
            let files = job.await;
            this.update(cx, |this, cx| {
                if this.filter_run != run {
                    return;
                }
                this.files = Rc::new(files);
                this.file_scroll.scroll_to_item(0, ScrollStrategy::Top);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn filter_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        match k.key.as_str() {
            "backspace" if k.modifiers.control => self.filter.clear(),
            "backspace" => _ = self.filter.pop(),
            "escape" if self.filter.is_empty() => window.focus(&self.focus, cx),
            "escape" => self.filter.clear(),
            "v" if k.modifiers.control => {
                let text = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
                self.filter.extend(text.chars().filter(|c| !c.is_control()));
            }
            _ => match &k.key_char {
                Some(c) if !c.chars().any(char::is_control) => self.filter.push_str(c),
                _ => return,
            },
        }
        cx.stop_propagation();
        self.find_files(cx);
        cx.notify();
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = e.keystroke.key.as_str();
        match key {
            "f5" => return self.scan_drive(cx),
            "f" if e.keystroke.modifiers.control => {
                self.tab = Tab::Files;
                window.focus(&self.filter_focus, cx);
                return cx.notify();
            }
            "escape" => {
                self.menu = None;
                self.drive_menu = false;
                return cx.notify();
            }
            _ => {}
        }
        if self.tab != Tab::Tree {
            return;
        }
        let (Some(tree), Some(sel)) = (self.tree().cloned(), self.selected) else { return };
        let at = self.rows.iter().position(|r| r.node == sel).unwrap_or(0);
        let to = match key {
            "up" => at.saturating_sub(1),
            "down" => at + 1,
            "pageup" => at.saturating_sub(20),
            "pagedown" => at + 20,
            "home" => 0,
            "end" => usize::MAX,
            "right" if tree.is_dir(sel) && !self.open.contains(&sel) => {
                self.toggle(sel);
                at
            }
            "right" => at + 1,
            "left" if self.open.contains(&sel) => {
                self.toggle(sel);
                at
            }
            "left" => tree.parent(sel).and_then(|p| self.rows.iter().position(|r| r.node == p)).unwrap_or(at),
            "enter" => {
                self.toggle(sel);
                at
            }
            _ => return,
        }
        .min(self.rows.len().saturating_sub(1));
        self.selected = self.rows.get(to).map(|r| r.node);
        self.tree_scroll.scroll_to_item(to, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn handle(&self, list: List) -> &UniformListScrollHandle {
        match list {
            List::Tree => &self.tree_scroll,
            List::Files => &self.file_scroll,
            List::Types => &self.type_scroll,
        }
    }

    fn list_len(&self, list: List) -> usize {
        match list {
            List::Tree => self.rows.len(),
            List::Files => self.files.len(),
            List::Types => self.tree().map_or(0, |t| t.ext_stats().len()),
        }
    }

    /// `(thumb top, thumb height, room for the thumb to move, hidden content)`, or `None` if it all fits.
    fn thumb(&self, list: List) -> Option<(Pixels, Pixels, Pixels, Pixels)> {
        let base = self.handle(list).0.borrow().base_handle.clone();
        let view = base.bounds().size.height;
        let content = px(ROW) * self.list_len(list) as f32;
        if view <= px(0.0) || content <= view {
            return None;
        }
        let height = (view * (view / content)).max(px(28.0)).min(view);
        let (room, hidden) = (view - height, content - view);
        Some((room * (-base.offset().y / hidden).clamp(0.0, 1.0), height, room, hidden))
    }

    fn mouse_move(&mut self, e: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self.drag else { return };
        if !e.dragging() {
            self.drag = None;
            return cx.notify();
        }
        match drag {
            Drag::Split => {
                let h = window.viewport_size().height;
                self.map_height = (h - px(view::STATUS) - e.position.y).clamp(px(60.0), (h - px(260.0)).max(px(60.0)));
            }
            Drag::Thumb(list, grab) => {
                let Some((_, _, room, hidden)) = self.thumb(list) else { return };
                let base = self.handle(list).0.borrow().base_handle.clone();
                let at = ((e.position.y - base.bounds().origin.y - grab) / room).clamp(0.0, 1.0);
                base.set_offset(point(px(0.0), -hidden * at));
            }
        }
        cx.notify();
    }

    /// Cells for the current folder at this size, recomputed only when one of them changes.
    fn map_cells(&mut self, w: f32, h: f32) -> Rc<Vec<Block>> {
        let key = (w as u32, h as u32, self.map_root);
        if let Some(tree) = self.tree().filter(|_| self.map.key != key || self.map.cells.is_empty()) {
            self.map = Map { key, cells: Rc::new(treemap::layout(tree, self.map_root, w, h)) };
        }
        self.map.cells.clone()
    }

    fn show_in_explorer(&self, node: Node) {
        use std::os::windows::process::CommandExt;
        let Some(tree) = self.tree() else { return };
        // Explorer needs its own quoting. Windows names cannot contain quotes.
        _ = std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", tree.path(node))).spawn();
    }

    fn copy_path(&self, node: Node, cx: &mut Context<Self>) {
        if let Some(tree) = self.tree() {
            cx.write_to_clipboard(ClipboardItem::new_string(tree.path(node)))
        }
    }

    fn zoom_map(&mut self, node: Node) {
        let Some(tree) = self.tree() else { return };
        self.map_root = if tree.is_dir(node) { node } else { tree.parent(node).unwrap_or(0) };
        self.hovered = None;
    }

    fn restart_as_admin(&mut self, cx: &mut Context<Self>) {
        let drive = self.drives.get(self.drive).map(|d| format!("{}:", d.letter));
        // Off the UI thread: the prompt can stay open for minutes.
        let answer = cx.background_executor().spawn(async move { restart_as_admin(drive.as_deref()) });
        cx.spawn(async move |_, cx| {
            if answer.await {
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    }

    /// Asks where to save, then writes `node` and everything below it as CSV.
    fn export(&mut self, node: Node, cx: &mut Context<Self>) {
        let Some(tree) = self.tree().cloned() else { return };
        let name = tree.name(node).trim_end_matches(':').rsplit('\\').next().unwrap_or("disk").to_string();
        let folder = std::env::home_dir().map(|h| h.join("Documents")).filter(|d| d.is_dir()).unwrap_or_default();
        let choice = cx.prompt_for_new_path(&folder, Some(&format!("mftree-{name}.csv")));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = choice.await else { return };
            this.update(cx, |this, cx| {
                this.note = Some(("Exporting…".into(), false));
                cx.notify();
            })
            .ok();
            let shown = path.display().to_string();
            let job = cx.background_executor().spawn(async move {
                let mut file = std::fs::File::create(&path)?;
                file.write_all("\u{FEFF}".as_bytes())?; // makes Excel read UTF-8
                export::write_csv(&tree, node, u32::MAX, |_, _| true, &mut file)
            });
            let result = job.await;
            this.update(cx, |this, cx| {
                this.note = Some(match result {
                    Ok(rows) => (format!("Exported {} rows to {shown}", theme::count(rows)), false),
                    Err(e) => (format!("Export failed: {e}"), true),
                });
                cx.notify();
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
    matches!(win::start_as_admin(&win::join_args(&args), true), Ok(Some(_)))
}

pub fn run(start: Option<String>) {
    gpui_platform::application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1180.0), px(800.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions { title: Some("mftree".into()), appears_transparent: true, ..Default::default() }),
            window_min_size: Some(size(px(760.0), px(480.0))),
            ..Default::default()
        };
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit()
            }
        })
        .detach();
        cx.open_window(options, |window, cx| cx.new(|cx| Mftree::new(start, window, cx))).detach_and_log_err(cx);
        cx.activate(true);
    });
}
