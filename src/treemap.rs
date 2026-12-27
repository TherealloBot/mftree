//! Cushion treemap, laid out and lit the way WizTree does it: squarified blocks inside labelled folder
//! boxes, each folder level adding a ridge that a light from the top left then shades.
//! (van Wijk & van de Wetering, "Cushion Treemaps"; Bruls et al., "Squarified Treemaps")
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

    /// Both edges on whole pixels, so neighbours meet exactly.
    fn snapped(self) -> Self {
        let (x, y) = (self.x.round_ties_even(), self.y.round_ties_even());
        Self { x, y, w: (self.x + self.w).round_ties_even() - x, h: (self.y + self.h).round_ties_even() - y }
    }
}

/// Height of the first ridge, and how much lower each deeper level is.
const RIDGE: f32 = 0.18;
const RIDGE_FALLOFF: f32 = 0.91;
const AMBIENT: f32 = 0.13;
const LIGHT: [f32; 3] = [-1.0, -1.0, 10.0];
const GAIN: f32 = 0.88 / 0.6;
/// Darkening of the last row and column, which separates neighbouring blocks.
const EDGE: f32 = 0.8;

/// Smallest folder that gets a label, at 100% display scaling.
const LABEL_W: f32 = 80.0;
pub const LABEL_H: f32 = 12.0;

/// Curved surface: slope is `2 * a * t + b` along each axis.
#[derive(Clone, Copy, Debug, Default)]
pub struct Surface {
    bx: f32,
    ax: f32,
    by: f32,
    ay: f32,
}

impl Surface {
    fn with_ridge(mut self, r: Rect, height: f32) -> Self {
        let add = |b: &mut f32, a: &mut f32, from: f32, len: f32| {
            let k = 4.0 * height / len;
            *b += k * (2.0 * from + len);
            *a -= k;
        };
        add(&mut self.bx, &mut self.ax, r.x, r.w);
        add(&mut self.by, &mut self.ay, r.y, r.h);
        self
    }
}

/// A lit block: a file, or an empty folder.
#[derive(Clone, Copy, Debug)]
pub struct Cell {
    pub rect: Rect,
    pub node: Node,
    surface: Surface,
}

/// Rectangles are in whole pixels.
#[derive(Default)]
pub struct Map {
    pub cells: Vec<Cell>,
    /// Labelled folders, outermost first.
    pub boxes: Vec<(Rect, Node)>,
}

impl Map {
    /// Where an item is drawn, if it is big enough to have its own block or box.
    pub fn find(&self, node: Node) -> Option<Rect> {
        let cell = self.cells.iter().find(|c| c.node == node).map(|c| c.rect);
        cell.or_else(|| self.boxes.iter().find(|b| b.1 == node).map(|b| b.0))
    }

    /// The block at a pixel, or else the innermost folder whose label or frame is there.
    pub fn at(&self, x: f32, y: f32) -> Option<Node> {
        let cell = self.cells.iter().find(|c| c.rect.contains(x, y)).map(|c| c.node);
        cell.or_else(|| self.boxes.iter().rev().find(|b| b.0.contains(x, y)).map(|b| b.1))
    }
}

/// Lays out `root` in `w` by `h` pixels. `scale` is the display scaling.
pub fn layout(tree: &Tree, root: Node, w: f32, h: f32, scale: f32) -> Map {
    let mut map = Map::default();
    let (label_w, label_h) = ((LABEL_W * scale).round(), (LABEL_H * scale).round());
    let mut todo = vec![(root, Rect { x: 0.0, y: 0.0, w, h }, RIDGE, Surface::default())];
    while let Some((node, rect, height, surface)) = todo.pop() {
        if rect.w < 1.0 || rect.h < 1.0 {
            continue;
        }
        let surface = if node == root { surface } else { surface.with_ridge(rect, height) };
        let mut kids = tree.children_by_space(node);
        kids.truncate(kids.partition_point(|n| tree.alloc(*n) > 0));
        if kids.is_empty() {
            map.cells.push(Cell { rect, node, surface });
            continue;
        }
        let mut inner = rect;
        if rect.h > label_h && rect.w >= label_w {
            map.boxes.push((rect, node));
            inner = Rect { x: rect.x + 2.0, y: rect.y + label_h + 1.0, w: rect.w - 4.0, h: rect.h - label_h - 2.0 };
        }
        squarify(tree, &kids, inner, &mut |n, r| todo.push((n, r.snapped(), height * RIDGE_FALLOFF, surface)));
    }
    map
}

/// Draws the map as opaque BGRA pixels. `color` gives a node's RGB from 0 to 1.
pub fn render(map: &Map, w: usize, h: usize, background: [f32; 3], color: impl Fn(Node) -> [f32; 3]) -> Vec<u8> {
    let pack = |c: [f32; 3], light: f32| {
        let v = |c: f32| (c * light * 255.0).min(255.0) as u8;
        [v(c[2]), v(c[1]), v(c[0]), 255]
    };
    let mut out = pack(background, 1.0).repeat(w * h);
    let mut set = |x: usize, y: usize, p: [u8; 4]| {
        if x < w && y < h {
            out[(y * w + x) * 4..][..4].copy_from_slice(&p);
        }
    };
    for (r, _) in &map.boxes {
        let (x0, y0, x1, y1) = (r.x as usize, r.y as usize, (r.x + r.w) as usize - 1, (r.y + r.h) as usize - 1);
        let (lit, dark) = (pack(background.map(|c| c + 0.07), 1.0), pack(background, 0.6));
        for x in x0..=x1 {
            set(x, y0, lit);
            set(x, y1, dark);
        }
        for y in y0..=y1 {
            set(x0, y, lit);
            set(x1, y, dark);
        }
    }
    let len = LIGHT.iter().map(|v| v * v).sum::<f32>().sqrt();
    let [lx, ly, lz] = LIGHT.map(|v| v / len);
    for c in &map.cells {
        let (r, s, rgb) = (c.rect, c.surface, color(c.node));
        let (x0, y0, x1, y1) = (r.x as usize, r.y as usize, (r.x + r.w) as usize, (r.y + r.h) as usize);
        let edge = if r.w > 5.0 && r.h > 5.0 { EDGE } else { 1.0 };
        for y in y0..y1 {
            let ny = -(2.0 * s.ay * (y as f32 + 0.5) + s.by);
            for x in x0..x1 {
                let nx = -(2.0 * s.ax * (x as f32 + 0.5) + s.bx);
                let mut cos = ((nx * lx + ny * ly + lz) / (nx * nx + ny * ny + 1.0).sqrt()).clamp(0.0, 1.0);
                if x + 1 == x1 || y + 1 == y1 {
                    cos *= edge;
                }
                set(x, y, pack(rgb, ((1.0 - AMBIENT) * cos + AMBIENT) * GAIN));
            }
        }
    }
    out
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
        })
    }

    #[test]
    fn areas_match_sizes_and_fill_the_space() {
        let t = tree(&[600, 600, 400, 300, 200, 200, 100, 0]);
        let map = layout(&t, 0, 604.0, 414.0, 1.0);
        assert_eq!(map.boxes.len(), 1);
        let cells = &map.cells;
        assert_eq!(cells.len(), 7, "empty files take no space");
        for c in cells {
            let want = t.alloc(c.node) as f32 / 2400.0 * 240_000.0;
            // Snapping to pixels moves each edge by at most half a pixel.
            assert!((c.rect.w * c.rect.h - want).abs() <= c.rect.w + c.rect.h + 1.0, "{c:?}");
            assert!(c.rect.w / c.rect.h < 4.0 && c.rect.h / c.rect.w < 4.0, "{c:?}");
            assert!(c.rect.x >= 2.0 && c.rect.x + c.rect.w <= 602.0 && c.rect.y >= 13.0 && c.rect.y + c.rect.h <= 413.0);
        }
        for (i, a) in cells.iter().enumerate() {
            let (x, y) = (a.rect.x + a.rect.w / 2.0, a.rect.y + a.rect.h / 2.0);
            assert!(cells.iter().enumerate().all(|(j, b)| i == j || !b.rect.contains(x, y)), "overlap");
        }
    }

    #[test]
    fn empty_inputs() {
        assert!(layout(&tree(&[5]), 0, 0.0, 100.0, 1.0).cells.is_empty());
        let nothing = layout(&tree(&[]), 0, 100.0, 100.0, 1.0);
        assert_eq!(nothing.cells.len(), 1, "an empty folder is one block");
    }

    #[test]
    fn hits_and_labels() {
        let map = layout(&tree(&[600, 300]), 0, 300.0, 200.0, 1.0);
        assert_eq!(map.at(150.0, 5.0), Some(0), "the label belongs to the folder");
        assert_eq!(map.at(10.0, 100.0), Some(1));
        assert_eq!(map.at(290.0, 100.0), Some(2));
        assert!(layout(&tree(&[600, 300]), 0, 79.0, 200.0, 1.0).boxes.is_empty(), "too narrow for a label");
    }

    #[test]
    fn light_comes_from_the_top_left() {
        let map = layout(&tree(&[1]), 0, 60.0, 60.0, 1.0);
        let px = render(&map, 60, 60, [0.0; 3], |_| [0.5; 3]);
        let at = |x: usize, y: usize| px[(y * 60 + x) * 4] as u32;
        let block = map.cells[0].rect;
        let (l, t) = (block.x as usize, block.y as usize);
        let (r, b) = (l + block.w as usize - 1, t + block.h as usize - 1);
        assert!(at(l + 3, t + 3) > at(r - 3, b - 3), "{} {}", at(l + 3, t + 3), at(r - 3, b - 3));
        assert!(at(r, t + 20) < at(r - 1, t + 20) * 9 / 10, "darker right edge");
        assert!(px.chunks(4).all(|p| p[3] == 255));
    }
}
