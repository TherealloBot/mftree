//! Everything that refers to one tree: lists, selection, scrolling. A new tree gets a new `Browser`, so
//! nothing can point into an old one.
use super::ROW;
use gpui::{Bounds, KeyDownEvent, Modifiers, Pixels, Point, ScrollHandle, ScrollStrategy, UniformListScrollHandle, point, px};
use mftree::tree::{Node, ROOT, Tree};
use std::{
    collections::HashSet,
    sync::Arc,
    time::{Duration, Instant},
};

/// Typing within this time continues the same word in type-to-jump.
const TYPING: Duration = Duration::from_millis(1000);

#[derive(Clone, Copy, PartialEq)]
pub enum Tab {
    Tree,
    Files,
}

#[derive(Clone, Copy, PartialEq)]
pub enum List {
    Tree,
    Files,
    Types,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Col {
    Name,
    Percent,
    Size,
    Alloc,
    Files,
    Folders,
    Modified,
}

#[derive(Clone, Copy)]
pub struct Sort {
    pub by: Col,
    pub descending: bool,
}

#[derive(Clone, Copy)]
pub struct Row {
    pub node: Node,
    pub depth: u16,
}

/// Totals of the selected items.
#[derive(Default)]
pub struct Totals {
    pub files: u64,
    pub size: u64,
    pub alloc: u64,
}

pub struct Scrollbar {
    pub top: Pixels,
    pub height: Pixels,
    /// How far the thumb can move, and the content that scrolls by when it does.
    room: Pixels,
    hidden: Pixels,
}

pub struct Browser {
    pub tree: Arc<Tree>,
    pub tab: Tab,
    pub sort: Sort,
    pub rows: Vec<Row>,
    open: HashSet<Node>,
    /// Search results, or the largest files.
    pub files: Vec<Node>,
    /// Highlighted in the treemap, by rank.
    pub file_type: Option<u32>,

    /// The row the keyboard acts on.
    pub selected: Node,
    /// Every selected row.
    pub marked: HashSet<Node>,
    /// Where a Shift selection starts.
    anchor: Node,
    pub totals: Totals,
    typed: (String, Instant),

    pub map_root: Node,
    pub hovered: Option<Node>,
    pub menu: Option<(Point<Pixels>, Node)>,
    scroll: [UniformListScrollHandle; 3],
}

impl Browser {
    pub fn new(tree: Arc<Tree>, tab: Tab, sort: Sort) -> Self {
        let mut b = Self {
            tree,
            tab,
            sort,
            rows: vec![],
            open: HashSet::from([ROOT]),
            files: vec![],
            file_type: None,
            selected: ROOT,
            marked: HashSet::new(),
            anchor: ROOT,
            totals: Totals::default(),
            typed: (String::new(), Instant::now()),
            map_root: ROOT,
            hovered: None,
            menu: None,
            scroll: Default::default(),
        };
        b.list_rows();
        b.select(ROOT);
        b
    }

    fn sorted_children(&self, node: Node) -> Vec<Node> {
        let t = &self.tree;
        let mut v = t.children(node).to_vec();
        match self.sort.by {
            Col::Name => v.sort_by_cached_key(|n| (!t.is_dir(*n), t.name(*n).to_lowercase())),
            Col::Percent | Col::Size => v.sort_by_key(|n| t.size(*n)),
            Col::Alloc => v.sort_by_key(|n| t.alloc(*n)),
            Col::Files => v.sort_by_key(|n| t.files(*n)),
            Col::Folders => v.sort_by_key(|n| t.folders(*n)),
            Col::Modified => v.sort_by_key(|n| t.mtime(*n)),
        }
        if self.sort.descending {
            v.reverse()
        }
        v
    }

    fn list_rows(&mut self) {
        self.rows.clear();
        let mut todo = vec![Row { node: ROOT, depth: 0 }];
        while let Some(row) = todo.pop() {
            self.rows.push(row);
            if self.is_open(row.node) {
                let children = self.sorted_children(row.node);
                todo.extend(children.into_iter().rev().map(|node| Row { node, depth: row.depth + 1 }));
            }
        }
    }

    pub fn sort_by(&mut self, by: Col) {
        let descending = if self.sort.by == by { !self.sort.descending } else { by != Col::Name };
        self.sort = Sort { by, descending };
        self.list_rows();
    }

    pub fn is_open(&self, node: Node) -> bool {
        self.open.contains(&node)
    }

    pub fn toggle(&mut self, node: Node) {
        if self.tree.children(node).is_empty() {
            return;
        }
        if !self.open.remove(&node) {
            self.open.insert(node);
        }
        self.list_rows();
    }

    /// Selects a node and opens the tree down to it.
    pub fn reveal(&mut self, node: Node) {
        self.show(Tab::Tree);
        self.select(node);
        let above = self.tree.ancestry(node);
        self.open.extend(above.into_iter().filter(|n| *n != node));
        self.list_rows();
        if let Some(i) = self.find(node) {
            self.scroll(List::Tree).scroll_to_item(i, ScrollStrategy::Center)
        }
    }

    pub fn show(&mut self, tab: Tab) {
        self.tab = tab;
        self.typed.0.clear();
    }

    pub fn set_files(&mut self, files: Vec<Node>) {
        self.files = files;
        self.scroll(List::Files).scroll_to_item(0, ScrollStrategy::Top);
    }

    pub fn select(&mut self, node: Node) {
        self.selected = node;
        self.anchor = node;
        self.mark(HashSet::from([node]));
    }

    pub fn click(&mut self, node: Node, keys: Modifiers) {
        if keys.shift {
            self.select_to(node);
        } else if keys.control {
            let mut marked = std::mem::take(&mut self.marked);
            if !marked.remove(&node) {
                marked.insert(node);
            }
            self.selected = node;
            self.anchor = node;
            self.mark(marked);
        } else {
            self.select(node);
        }
    }

    pub fn select_all_files(&mut self) {
        self.mark(self.files.iter().copied().collect());
    }

    /// Selects everything from the anchor to `node`.
    fn select_to(&mut self, node: Node) {
        let Some((a, b)) = self.find(self.anchor).zip(self.find(node)) else { return self.select(node) };
        self.selected = node;
        self.mark((a.min(b)..=a.max(b)).filter_map(|i| self.node_at(i)).collect());
    }

    fn mark(&mut self, marked: HashSet<Node>) {
        let t = &self.tree;
        self.totals = Totals::default();
        for n in &marked {
            // Items inside a selected folder are already part of it.
            let mut above = t.parent(*n);
            while let Some(p) = above.filter(|p| !marked.contains(p)) {
                above = t.parent(p);
            }
            if above.is_none() {
                self.totals.files += if t.is_dir(*n) { t.files(*n) as u64 } else { 1 };
                self.totals.size += t.size(*n);
                self.totals.alloc += t.alloc(*n);
            }
        }
        self.marked = marked;
    }

    fn count(&self) -> usize {
        match self.tab {
            Tab::Tree => self.rows.len(),
            Tab::Files => self.files.len(),
        }
    }

    fn node_at(&self, i: usize) -> Option<Node> {
        match self.tab {
            Tab::Tree => self.rows.get(i).map(|r| r.node),
            Tab::Files => self.files.get(i).copied(),
        }
    }

    fn find(&self, node: Node) -> Option<usize> {
        (0..self.count()).position(|i| self.node_at(i) == Some(node))
    }

    /// Moves around the current list. False if the key means nothing here.
    pub fn press(&mut self, e: &KeyDownEvent) -> bool {
        let (key, held) = (e.keystroke.key.as_str(), e.keystroke.modifiers);
        let (sel, at) = (self.selected, self.find(self.selected));
        let from = at.unwrap_or(0);
        let mut extend = held.shift;
        let to = match (key, self.tab) {
            ("up", _) => from.saturating_sub(1),
            ("down", _) => at.map_or(0, |i| i + 1),
            ("pageup", _) => from.saturating_sub(20),
            ("pagedown", _) => from + 20,
            ("home", _) => 0,
            ("end", _) => usize::MAX,
            ("enter", Tab::Files) => {
                self.reveal(sel);
                return true;
            }
            ("enter", Tab::Tree) => {
                self.toggle(sel);
                return true;
            }
            ("right", Tab::Tree) if !self.is_open(sel) && !self.tree.children(sel).is_empty() => {
                self.toggle(sel);
                return true;
            }
            ("left", Tab::Tree) if self.is_open(sel) => {
                self.toggle(sel);
                return true;
            }
            ("right", Tab::Tree) => from + 1,
            ("left", Tab::Tree) => self.tree.parent(sel).and_then(|p| self.find(p)).unwrap_or(from),
            _ => {
                let text = e.keystroke.key_char.as_ref().filter(|_| !held.control && !held.alt);
                let Some(i) = text.and_then(|t| self.jump(t, from)) else { return false };
                extend = false;
                i
            }
        };
        let to = to.min(self.count().saturating_sub(1));
        let Some(node) = self.node_at(to) else { return false };
        if extend {
            self.select_to(node)
        } else {
            self.select(node)
        }
        let list = if self.tab == Tab::Tree { List::Tree } else { List::Files };
        self.scroll(list).scroll_to_item(to, ScrollStrategy::Nearest);
        true
    }

    /// Type to jump, as in Explorer: letters typed quickly spell the start of a name, and repeating one
    /// letter steps through the names that start with it.
    fn jump(&mut self, text: &str, from: usize) -> Option<usize> {
        let (word, last) = &mut self.typed;
        if last.elapsed() > TYPING {
            word.clear();
        }
        if text.chars().any(char::is_control) || (word.is_empty() && text == " ") {
            return None;
        }
        word.push_str(&text.to_lowercase());
        *last = Instant::now();
        let first = word.chars().next()?;
        let repeated = word.chars().all(|c| c == first);
        let (want, start) = if repeated { (first.to_string(), from + 1) } else { (word.clone(), from) };
        let count = self.count();
        (0..count).map(|i| (start + i) % count).find(|i| {
            self.node_at(*i).is_some_and(|n| {
                let mut name = self.tree.name(n).chars().flat_map(char::to_lowercase);
                want.chars().all(|c| name.next() == Some(c))
            })
        })
    }

    pub fn scroll(&self, list: List) -> &UniformListScrollHandle {
        &self.scroll[list as usize]
    }

    fn base(&self, list: List) -> ScrollHandle {
        self.scroll(list).0.borrow().base_handle.clone()
    }

    pub fn list_bounds(&self, list: List) -> Bounds<Pixels> {
        self.base(list).bounds()
    }

    /// `None` if everything fits.
    pub fn scrollbar(&self, list: List) -> Option<Scrollbar> {
        let items = match list {
            List::Tree => self.rows.len(),
            List::Files => self.files.len(),
            List::Types => self.tree.ext_stats().len(),
        };
        let (view, content) = (self.list_bounds(list).size.height, px(ROW) * items as f32);
        if view <= px(0.0) || content <= view {
            return None;
        }
        let height = (view * (view / content)).max(px(28.0)).min(view);
        let (room, hidden) = (view - height, content - view);
        let top = room * (-self.base(list).offset().y / hidden).clamp(0.0, 1.0);
        Some(Scrollbar { top, height, room, hidden })
    }

    /// Scrolls so that the thumb's top is at `top`.
    pub fn drag_scrollbar(&self, list: List, top: Pixels) {
        if let Some(s) = self.scrollbar(list) {
            self.base(list).set_offset(point(px(0.0), -s.hidden * (top / s.room).clamp(0.0, 1.0)));
        }
    }

    /// The paths of all selected items, or just `node` if it is not one of them.
    pub fn paths(&self, node: Node) -> Vec<String> {
        let one = HashSet::from([node]);
        let nodes = if self.marked.contains(&node) { &self.marked } else { &one };
        let mut paths: Vec<_> = nodes.iter().map(|n| self.tree.path(*n)).collect();
        paths.sort();
        paths
    }

    pub fn zoom_map(&mut self, node: Node) {
        self.map_root = if self.tree.is_dir(node) { node } else { self.tree.parent(node).unwrap_or(ROOT) };
        self.hovered = None;
    }
}
