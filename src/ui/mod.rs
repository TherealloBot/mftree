//! The window: WizTree's layout with Zed's look.
mod theme;
mod view;

use gpui::{
    App, AppContext, Bounds, ClipboardItem, Context, FocusHandle, KeyDownEvent, Modifiers, MouseMoveEvent, Pixels, Point,
    RenderImage, ScrollStrategy, TaskExt, TitlebarOptions, UniformListScrollHandle, Window, WindowBounds, WindowOptions, point,
    px, rgb, size,
};
use mftree::{
    Method, Progress, export,
    filter::Filter,
    shellmenu,
    tree::{Node, Tree},
    treemap,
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
/// Typing within this time continues the same word in type-to-jump.
const TYPING: Duration = Duration::from_millis(1000);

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
enum Field {
    Search,
    Include,
    Exclude,
}

struct Input {
    text: String,
    focus: FocusHandle,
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
    /// Everything found.
    full: Arc<Tree>,
    /// What is shown: `full`, or what the filter leaves of it.
    tree: Arc<Tree>,
    method: Method,
    took: Duration,
}

struct Running {
    progress: Arc<Progress>,
    path: String,
    since: Instant,
}

/// The treemap as last drawn, in device pixels.
#[derive(Default, Clone)]
struct Map {
    /// Width, height, scale in percent, and folder.
    key: (u32, u32, u32, Node),
    /// The highlighted file type.
    only: Option<u32>,
    layout: Rc<treemap::Map>,
    image: Option<Arc<RenderImage>>,
}

/// Totals of the selected items.
#[derive(Clone, Copy)]
struct Selection {
    files: u64,
    size: u64,
    alloc: u64,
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
    /// The row the keyboard acts on.
    selected: Option<Node>,
    /// Every selected row, including that one.
    marked: HashSet<Node>,
    /// Where a Shift selection starts.
    anchor: Option<Node>,
    selection: Option<Selection>,
    typed: (String, Instant),
    sort: (Col, bool),
    files: Rc<Vec<Node>>,
    search: Input,
    search_run: usize,
    include: Input,
    exclude: Input,
    filter_bar: bool,
    /// A mistake in one of the filters.
    filter_error: Option<(Field, String)>,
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
    tree_scroll: UniformListScrollHandle,
    file_scroll: UniformListScrollHandle,
    type_scroll: UniformListScrollHandle,
}

impl Mftree {
    fn new(start: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let drives = win::drives();
        let wanted = start.as_deref().and_then(|s| s.chars().next()).unwrap_or('C').to_ascii_uppercase();
        let input = |cx: &mut Context<Self>| Input { text: String::new(), focus: cx.focus_handle() };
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
            marked: HashSet::new(),
            anchor: None,
            selection: None,
            typed: (String::new(), Instant::now()),
            sort: (Col::Size, true),
            files: Rc::default(),
            search: input(cx),
            search_run: 0,
            include: input(cx),
            exclude: input(cx),
            filter_bar: false,
            filter_error: None,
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
                    Ok((tree, method)) => {
                        let full = Arc::new(tree);
                        this.scan = Some(Scan { tree: full.clone(), full, method, took });
                        this.reset_view(cx);
                        if !(this.include.text.is_empty() && this.exclude.text.is_empty()) {
                            this.apply_filter(cx);
                        }
                    }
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

    /// Starts over with the tree now in `self.scan`.
    fn reset_view(&mut self, cx: &mut Context<Self>) {
        self.open = HashSet::from([0]);
        self.type_filter = None;
        // Node numbers mean something else now, so nothing may be reused.
        self.files = Rc::default();
        self.map.key = Default::default();
        self.map.layout = Rc::default();
        self.map_root = 0;
        self.hovered = None;
        self.menu = None;
        for l in [List::Tree, List::Files, List::Types] {
            self.handle(l).0.borrow().base_handle.set_offset(point(px(0.0), px(0.0)))
        }
        self.rebuild();
        self.select(0);
        self.find_files(cx);
    }

    fn input(&mut self, field: Field) -> &mut Input {
        match field {
            Field::Search => &mut self.search,
            Field::Include => &mut self.include,
            Field::Exclude => &mut self.exclude,
        }
    }

    /// Reads a filter, remembering any mistake in it to show.
    fn parse(&mut self, field: Field) -> Option<Filter> {
        if self.filter_error.as_ref().is_some_and(|e| e.0 == field) {
            self.filter_error = None;
        }
        match Filter::new(&self.input(field).text) {
            Ok(f) => Some(f),
            Err(e) => {
                self.filter_error = Some((field, e));
                None
            }
        }
    }

    fn is_filtered(&self) -> bool {
        self.scan.as_ref().is_some_and(|s| !Arc::ptr_eq(&s.full, &s.tree))
    }

    /// Shows only what the include and exclude filters leave.
    fn apply_filter(&mut self, cx: &mut Context<Self>) {
        let (include, exclude) = (self.parse(Field::Include), self.parse(Field::Exclude));
        let Some(full) = self.scan.as_ref().map(|s| s.full.clone()) else { return cx.notify() };
        let (Some(include), Some(exclude)) = (include, exclude) else {
            return cx.notify();
        };
        let job =
            cx.background_executor().spawn({
                let full = full.clone();
                async move {
                    if include.is_empty() && exclude.is_empty() { full } else { Arc::new(full.filtered(&include, &exclude)) }
                }
            });
        cx.spawn(async move |this, cx| {
            let tree = job.await;
            this.update(cx, |this, cx| {
                let Some(scan) = this.scan.as_mut().filter(|s| Arc::ptr_eq(&s.full, &full)) else { return };
                scan.tree = tree;
                this.reset_view(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn select(&mut self, node: Node) {
        self.selected = Some(node);
        self.anchor = Some(node);
        self.marked = HashSet::from([node]);
        self.add_up();
    }

    /// A click on a row: Ctrl adds or removes it, Shift selects up to it.
    fn click_row(&mut self, node: Node, keys: Modifiers) {
        if keys.shift {
            self.select_to(node);
        } else if keys.control {
            if !self.marked.remove(&node) {
                self.marked.insert(node);
            }
            self.selected = Some(node);
            self.anchor = Some(node);
            self.add_up();
        } else {
            self.select(node);
        }
    }

    /// Selects everything from the anchor to `node`.
    fn select_to(&mut self, node: Node) {
        let find = |n| (0..self.shown()).position(|i| self.shown_node(i) == Some(n));
        let Some((a, b)) = self.anchor.and_then(find).zip(find(node)) else { return self.select(node) };
        self.marked = (a.min(b)..=a.max(b)).filter_map(|i| self.shown_node(i)).collect();
        self.selected = Some(node);
        self.add_up();
    }

    /// Totals for the status bar. Items inside a selected folder are already part of it.
    fn add_up(&mut self) {
        let Some(tree) = self.tree().cloned() else { return self.selection = None };
        let mut s = Selection { files: 0, size: 0, alloc: 0 };
        for n in &self.marked {
            let mut up = tree.parent(*n);
            while let Some(p) = up.filter(|p| !self.marked.contains(p)) {
                up = tree.parent(p);
            }
            if up.is_none() {
                s.files += if tree.is_dir(*n) { tree.files(*n) as u64 } else { 1 };
                s.size += tree.size(*n);
                s.alloc += tree.alloc(*n);
            }
        }
        self.selection = (!self.marked.is_empty()).then_some(s);
    }

    /// Rows in the current tab.
    fn shown(&self) -> usize {
        self.list_len(if self.tab == Tab::Tree { List::Tree } else { List::Files })
    }

    fn shown_node(&self, i: usize) -> Option<Node> {
        match self.tab {
            Tab::Tree => self.rows.get(i).map(|r| r.node),
            Tab::Files => self.files.get(i).copied(),
        }
    }

    fn show_tab(&mut self, tab: Tab) {
        self.tab = tab;
        self.typed.0.clear();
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
        self.show_tab(Tab::Tree);
        self.select(node);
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
        let Some(filter) = self.parse(Field::Search) else { return };
        let Some(tree) = self.tree().cloned() else { return };
        self.search_run += 1;
        let run = self.search_run;
        let job = cx.background_executor().spawn(async move { tree.search(&filter, MAX_FILES) });
        cx.spawn(async move |this, cx| {
            let files = job.await;
            this.update(cx, |this, cx| {
                if this.search_run != run {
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

    fn input_key(&mut self, field: Field, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let mut leave = false;
        let input = self.input(field);
        match k.key.as_str() {
            "backspace" if k.modifiers.control => input.text.clear(),
            "backspace" => _ = input.text.pop(),
            "escape" => {
                leave = input.text.is_empty();
                input.text.clear();
            }
            "enter" => leave = true,
            "v" if k.modifiers.control => {
                let text = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
                self.input(field).text.extend(text.chars().filter(|c| !c.is_control()));
            }
            _ => match &k.key_char {
                Some(c) if !c.chars().any(char::is_control) => input.text.push_str(c),
                _ => return,
            },
        }
        cx.stop_propagation();
        match field {
            Field::Search if leave => {
                if self.tab == Tab::Files
                    && let Some(first) = self.files.first()
                {
                    self.select(*first);
                }
            }
            Field::Search => {
                self.show_tab(if self.search.text.is_empty() { Tab::Tree } else { Tab::Files });
                self.find_files(cx);
            }
            _ if k.key == "enter" || k.key == "escape" => self.apply_filter(cx),
            _ => {}
        }
        if leave {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (key, held) = (e.keystroke.key.as_str(), e.keystroke.modifiers);
        match key {
            "f5" => return self.scan_drive(cx),
            "f" if held.control => {
                window.focus(&self.search.focus, cx);
                return cx.notify();
            }
            "a" if held.control && self.tab == Tab::Files => {
                self.marked = self.files.iter().copied().collect();
                self.add_up();
                return cx.notify();
            }
            "escape" => {
                self.menu = None;
                self.drive_menu = false;
                return cx.notify();
            }
            _ => {}
        }
        let Some(tree) = self.tree().cloned() else { return };
        let (count, sel) = (self.shown(), self.selected.unwrap_or(0));
        if count == 0 {
            return;
        }
        let find = |this: &Self, n: Node| (0..count).position(|i| this.shown_node(i) == Some(n));
        let at = find(self, sel);
        let from = at.unwrap_or(0);
        let in_tree = self.tab == Tab::Tree;
        let to = match key {
            "up" => from.saturating_sub(1),
            "down" => at.map_or(0, |i| i + 1),
            "pageup" => from.saturating_sub(20),
            "pagedown" => from + 20,
            "home" => 0,
            "end" => usize::MAX,
            "right" if in_tree && tree.is_dir(sel) && !self.open.contains(&sel) => {
                self.toggle(sel);
                from
            }
            "right" if in_tree => from + 1,
            "left" if in_tree && self.open.contains(&sel) => {
                self.toggle(sel);
                from
            }
            "left" if in_tree => tree.parent(sel).and_then(|p| find(self, p)).unwrap_or(from),
            "enter" if in_tree => {
                self.toggle(sel);
                from
            }
            "enter" => {
                self.reveal(sel);
                return cx.notify();
            }
            _ => {
                let Some(text) = e.keystroke.key_char.as_ref().filter(|_| !held.control && !held.alt) else { return };
                match self.jump(&tree, text, from) {
                    Some(i) => i,
                    None => return,
                }
            }
        }
        .min(self.shown().saturating_sub(1));
        let Some(node) = self.shown_node(to) else { return };
        if held.shift && matches!(key, "up" | "down" | "pageup" | "pagedown" | "home" | "end") {
            self.select_to(node);
        } else {
            self.select(node);
        }
        self.handle(if in_tree { List::Tree } else { List::Files }).scroll_to_item(to, ScrollStrategy::Nearest);
        cx.notify();
    }

    /// Type to jump, as in Explorer: letters typed quickly spell the start of a name, and repeating one
    /// letter steps through the names that start with it.
    fn jump(&mut self, tree: &Tree, text: &str, from: usize) -> Option<usize> {
        if text.chars().any(char::is_control) || (self.typed.0.is_empty() && text == " ") {
            return None;
        }
        if self.typed.1.elapsed() > TYPING {
            self.typed.0.clear();
        }
        self.typed.0.push_str(&text.to_lowercase());
        self.typed.1 = Instant::now();
        let word = &self.typed.0;
        let first = word.chars().next()?;
        let repeated = word.chars().all(|c| c == first);
        let (want, start) = if repeated { (first.to_string(), from + 1) } else { (word.clone(), from) };
        let count = self.shown();
        (0..count).map(|i| (start + i) % count).find(|i| {
            self.shown_node(*i).is_some_and(|n| {
                let mut name = tree.name(n).chars().flat_map(char::to_lowercase);
                want.chars().all(|c| name.next() == Some(c))
            })
        })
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

    /// The treemap at this size in device pixels, redrawn only when something about it changed.
    fn draw_map(&mut self, w: u32, h: u32, scale: f32, window: &mut Window) -> Map {
        let Some(tree) = self.tree().cloned() else { return Map::default() };
        let key = (w, h, (scale * 100.0) as u32, self.map_root);
        let moved = self.map.key != key;
        if moved {
            self.map.layout = Rc::new(treemap::layout(&tree, self.map_root, w as f32, h as f32, scale));
            self.map.key = key;
        }
        if moved || self.map.only != self.type_filter || self.map.image.is_none() {
            let only = self.type_filter;
            let color = |n: Node| {
                let ext = tree.ext(n);
                let c = if tree.is_dir(n) { rgb(theme::BORDER) } else { theme::type_color(ext) };
                // The light adds about half again, so start darker.
                let c = theme::mix(c, 0x000000, 0.36);
                let c = if only.is_some() && only != ext { theme::mix(c, theme::EDITOR, 0.82) } else { c };
                [c.r, c.g, c.b]
            };
            let back = rgb(theme::PANEL);
            let pixels = treemap::render(&self.map.layout, w as usize, h as usize, [back.r, back.g, back.b], color);
            let image = image::RgbaImage::from_raw(w, h, pixels).map(|i| Arc::new(RenderImage::new(vec![image::Frame::new(i)])));
            if let Some(old) = std::mem::replace(&mut self.map.image, image) {
                _ = window.drop_image(old);
            }
            self.map.only = only;
        }
        self.map.clone()
    }

    /// Opens the menu Explorer would show for this item.
    fn system_menu(&mut self, node: Node, cx: &mut Context<Self>) {
        let Some(path) = self.tree().map(|t| t.path(node)) else { return };
        // Shell extensions expect a thread of their own.
        let menu = std::thread::spawn(move || shellmenu::show(&path));
        let done = cx.background_executor().spawn(async move { menu.join() });
        cx.spawn(async move |this, cx| {
            let problem = match done.await {
                Ok(Ok(())) => return,
                Ok(Err(e)) => e,
                Err(_) => "the menu stopped working".into(),
            };
            this.update(cx, |this, cx| {
                this.note = Some((format!("Windows menu: {problem}"), true));
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn show_in_explorer(&self, node: Node) {
        use std::os::windows::process::CommandExt;
        let Some(tree) = self.tree() else { return };
        // Explorer needs its own quoting. Windows names cannot contain quotes.
        _ = std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", tree.path(node))).spawn();
    }

    /// Copies the path, or all selected paths if this is one of them.
    fn copy_path(&self, node: Node, cx: &mut Context<Self>) {
        let Some(tree) = self.tree() else { return };
        let mut paths =
            if self.marked.contains(&node) { self.marked.iter().map(|n| tree.path(*n)).collect() } else { vec![tree.path(node)] };
        paths.sort();
        cx.write_to_clipboard(ClipboardItem::new_string(paths.join("\r\n")))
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
