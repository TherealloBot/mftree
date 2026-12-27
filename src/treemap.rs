//! Squarified treemap layout, weighted by allocated space.
use crate::tree::{Node, Tree};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
}

/// A block to draw: a file, or a folder too small to show its contents.
#[derive(Clone, Copy, Debug)]
pub struct Cell {
    pub rect: Rect,
    pub node: Node,
}

/// Shorter sides than this are drawn as a single block.
const MIN_SIDE: f32 = 3.0;

pub fn layout(tree: &Tree, root: Node, w: f32, h: f32) -> Vec<Cell> {
    let mut cells = vec![];
    let mut todo = vec![(root, Rect { x: 0.0, y: 0.0, w, h })];
    let mut kids: Vec<Node> = vec![];
    while let Some((node, rect)) = todo.pop() {
        if rect.w <= 0.0 || rect.h <= 0.0 {
            continue;
        }
        if !tree.is_dir(node) || rect.w < MIN_SIDE || rect.h < MIN_SIDE {
            cells.push(Cell { rect, node });
            continue;
        }
        // A gap between larger folders keeps their outlines readable.
        let pad = if node != root && rect.w.min(rect.h) > 24.0 { 1.0 } else { 0.0 };
        let inner = Rect { x: rect.x + pad, y: rect.y + pad, w: rect.w - 2.0 * pad, h: rect.h - 2.0 * pad };
        kids.clear();
        kids.extend(tree.children(node).iter().filter(|n| tree.alloc(**n) > 0));
        kids.sort_unstable_by_key(|n| std::cmp::Reverse(tree.alloc(*n)));
        squarify(tree, &kids, inner, &mut |n, r| todo.push((n, r)));
    }
    cells
}

/// Fills `rect` with `nodes` (largest first), keeping blocks close to square.
fn squarify(tree: &Tree, nodes: &[Node], mut rect: Rect, place: &mut impl FnMut(Node, Rect)) {
    let total: f64 = nodes.iter().map(|n| tree.alloc(*n) as f64).sum();
    if total <= 0.0 {
        return;
    }
    let scale = rect.w as f64 * rect.h as f64 / total;
    let area = |n: &Node| tree.alloc(*n) as f64 * scale;
    let mut rest = nodes;
    while let Some(first) = rest.first() {
        let side = rect.w.min(rect.h) as f64;
        if side <= 0.0 {
            return;
        }
        // Grow the strip while its worst aspect ratio improves.
        let worst = |sum: f64, big: f64, small: f64| (side * side * big / (sum * sum)).max(sum * sum / (side * side * small));
        let (big, mut sum, mut n) = (area(first), area(first), 1);
        while let Some(next) = rest.get(n) {
            let a = area(next);
            if worst(sum + a, big, a) > worst(sum, big, area(&rest[n - 1])) {
                break;
            }
            sum += a;
            n += 1;
        }
        let (strip, tail) = rest.split_at(n);
        let last = tail.is_empty();
        let wide = rect.w >= rect.h;
        let thick = if last { rect.w.max(rect.h) } else { (sum / side) as f32 };
        let mut along = 0.0f32;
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
        rest = tail;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::{Link, Raw};

    fn tree(sizes: &[u64]) -> Tree {
        let n = sizes.len() + 1;
        let links = (1..n as u32).map(|id| Link { id, parent: 0, name: 0, len: 1 }).collect();
        let size: Vec<u64> = [0].iter().chain(sizes).copied().collect();
        Tree::build(Raw {
            parts: vec![(links, "f".into())],
            alloc: size.clone(),
            size,
            mtime: vec![0; n],
            flags: (0..n).map(|i| if i == 0 { 3 } else { 1 }).collect(),
            root_id: 0,
            root_name: "r".into(),
            skipped: 0,
        })
    }

    #[test]
    fn areas_match_sizes_and_fill_the_space() {
        let t = tree(&[600, 600, 400, 300, 200, 200, 100, 0]);
        let cells = layout(&t, 0, 600.0, 400.0);
        assert_eq!(cells.len(), 7, "empty files take no space");
        for c in &cells {
            let want = t.alloc(c.node) as f32 / 2400.0 * 240_000.0;
            assert!((c.rect.w * c.rect.h - want).abs() < want * 0.01, "{c:?}");
            assert!(c.rect.w / c.rect.h < 4.0 && c.rect.h / c.rect.w < 4.0, "{c:?}");
            assert!(c.rect.x >= 0.0 && c.rect.x + c.rect.w < 600.1 && c.rect.y + c.rect.h < 400.1);
        }
        for (i, a) in cells.iter().enumerate() {
            let (x, y) = (a.rect.x + a.rect.w / 2.0, a.rect.y + a.rect.h / 2.0);
            assert!(cells.iter().enumerate().all(|(j, b)| i == j || !b.rect.contains(x, y)), "overlap");
        }
    }

    #[test]
    fn empty_inputs() {
        assert!(layout(&tree(&[]), 0, 100.0, 100.0).is_empty());
        assert!(layout(&tree(&[5]), 0, 0.0, 100.0).is_empty());
    }
}
