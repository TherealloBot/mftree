//! Treemap layout: folders become cards holding tiles, sized by the disk space they use.
//! (Bruls et al., "Squarified Treemaps")
use crate::tree::{Node, Tree};

#[derive(Clone, Copy)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }

    /// On whole points, with half a gap taken off each side.
    fn tile(self) -> Self {
        let (x, y) = (self.x.round(), self.y.round());
        let (right, bottom) = ((self.x + self.w).round(), (self.y + self.h).round());
        Self { x: x + 1.0, y: y + 1.0, w: right - x - 2.0, h: bottom - y - 2.0 }
    }
}

pub const HEADER: f32 = 20.0;
const PADDING: f32 = 3.0;
/// Folders with a shorter side than this become a single tile.
const MIN_FOLDER: f32 = 30.0;
/// Smallest card with room for a header.
const MIN_HEADER: (f32, f32) = (70.0, 48.0);
/// Items with less area than this are grouped, because a crowd of specks says nothing.
const MIN_AREA: f64 = 90.0;
/// A folder with this much of its space in one subfolder shares a card with it.
const WRAPPER: f64 = 0.97;

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    File,
    /// A folder too small to look into.
    Folder,
    /// The smallest items of a folder, together.
    Rest,
}

pub struct Tile {
    pub rect: Rect,
    /// For `Rest`, the folder they are in.
    pub node: Node,
    pub kind: Kind,
}

pub struct Card {
    pub rect: Rect,
    /// The folder whose contents are in the card.
    pub node: Node,
    /// Where the chain of folders sharing it starts.
    pub outer: Node,
    pub depth: u16,
}

#[derive(Default)]
pub struct Map {
    /// Outer cards come before the ones inside them.
    pub cards: Vec<Card>,
    pub tiles: Vec<Tile>,
}

impl Map {
    pub fn at(&self, x: f32, y: f32) -> Option<Node> {
        let tile = self.tiles.iter().find(|t| t.rect.contains(x, y)).map(|t| t.node);
        tile.or_else(|| self.cards.iter().rev().find(|c| c.rect.contains(x, y)).map(|c| c.node))
    }
}

pub fn layout(tree: &Tree, root: Node, w: f32, h: f32) -> Map {
    let mut map = Map::default();
    let mut todo = vec![(root, Rect { x: 0.0, y: 0.0, w, h }, 0)];
    while let Some((outer, rect, depth)) = todo.pop() {
        let mut node = outer;
        let kids = loop {
            let mut kids = tree.children_by_space(node);
            kids.truncate(kids.partition_point(|n| tree.alloc(*n) > 0));
            match kids.first() {
                Some(only) if tree.is_dir(*only) && tree.alloc(*only) as f64 >= tree.alloc(node) as f64 * WRAPPER => node = *only,
                _ => break kids,
            }
        };
        if outer != root && (kids.is_empty() || rect.w.min(rect.h) < MIN_FOLDER) {
            let kind = if tree.is_dir(outer) { Kind::Folder } else { Kind::File };
            map.tiles.push(Tile { rect, node: outer, kind });
            continue;
        }
        let mut inner = rect;
        if outer != root && rect.w >= MIN_HEADER.0 && rect.h >= MIN_HEADER.1 {
            inner = Rect { x: rect.x + PADDING, y: rect.y + HEADER, w: rect.w - 2.0 * PADDING, h: rect.h - HEADER - PADDING };
            map.cards.push(Card { rect, node, outer, depth });
        }
        let rest = squarify(tree, &kids, inner, |n, r| {
            let r = r.tile();
            if r.w >= 1.0 && r.h >= 1.0 {
                todo.push((n, r, depth + 1));
            }
        });
        let rest = rest.map(Rect::tile).filter(|r| r.w >= 1.0 && r.h >= 1.0);
        map.tiles.extend(rest.map(|rect| Tile { rect, node, kind: Kind::Rest }));
    }
    map
}

/// Fills `rect` with `nodes` (largest first), keeping them close to square. Returns the space left for
/// the ones too small to show.
fn squarify(tree: &Tree, nodes: &[Node], mut rect: Rect, mut place: impl FnMut(Node, Rect)) -> Option<Rect> {
    let total: f64 = nodes.iter().map(|n| tree.alloc(*n) as f64).sum();
    let scale = rect.w as f64 * rect.h as f64 / total;
    let area = |n: &Node| tree.alloc(*n) as f64 * scale;
    let mut left = nodes;
    while let Some(first) = left.first() {
        let side = rect.w.min(rect.h) as f64;
        if side <= 0.0 {
            return None;
        }
        if area(first) < MIN_AREA {
            return Some(rect);
        }
        let worst = |sum: f64, big: f64, small: f64| (side * side * big / (sum * sum)).max(sum * sum / (side * side * small));
        let (big, mut sum, mut n) = (area(first), area(first), 1);
        while let Some(next) = left.get(n).map(area).filter(|a| *a >= MIN_AREA) {
            if worst(sum + next, big, next) > worst(sum, big, area(&left[n - 1])) {
                break;
            }
            sum += next;
            n += 1;
        }
        let (strip, tail) = left.split_at(n);
        let wide = rect.w >= rect.h;
        let thick = if tail.is_empty() { rect.w.max(rect.h) } else { (sum / side) as f32 };
        let mut along = 0.0;
        for node in strip {
            let len = (area(node) / sum * side) as f32;
            place(
                *node,
                if wide {
                    Rect { x: rect.x, y: rect.y + along, w: thick, h: len }
                } else {
                    Rect { x: rect.x + along, y: rect.y, w: len, h: thick }
                },
            );
            along += len;
        }
        if wide {
            rect.x += thick;
            rect.w -= thick;
        } else {
            rect.y += thick;
            rect.h -= thick;
        }
        left = tail;
    }
    None
}
