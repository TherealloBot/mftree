//! The treemap panel.
use super::{Mftree, theme::*, view::button};
use gpui::{
    App, Bounds, ClickEvent, Context, Div, FontWeight, InteractiveElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    ParentElement, Pixels, Point, Rgba, ShapedLine, SharedString, Size, StatefulInteractiveElement, Styled, TextAlign, TextRun,
    Window, canvas, div, fill, point, prelude::FluentBuilder, px, quad, rgb, size,
};
use mftree::{
    fmt::bytes,
    tree::{Node, ROOT, Tree},
    treemap::{self, Card, HEADER, Kind, Rect},
};
use std::{collections::HashMap, rc::Rc, sync::Arc};

/// Space around the whole map.
const MARGIN: f32 = 6.0;

/// The treemap on screen, and what it was laid out from.
pub struct Drawn {
    tree: Arc<Tree>,
    root: Node,
    size: Size<Pixels>,
    origin: Point<Pixels>,
    layout: Rc<treemap::Map>,
}

impl Mftree {
    fn lay_out_map(&mut self, bounds: Bounds<Pixels>) -> Option<Rc<treemap::Map>> {
        let b = &self.loaded.as_ref()?.browser;
        let size = bounds.size;
        let layout = match self.map.take() {
            Some(d) if Arc::ptr_eq(&d.tree, &b.tree) && (d.root, d.size) == (b.map_root, size) => d.layout,
            _ => Rc::new(treemap::layout(&b.tree, b.map_root, size.width.into(), size.height.into())),
        };
        self.map = Some(Drawn { tree: b.tree.clone(), root: b.map_root, size, origin: bounds.origin, layout: layout.clone() });
        Some(layout)
    }

    fn map_node_at(&self, position: Point<Pixels>) -> Option<Node> {
        let (map, l) = (self.map.as_ref()?, self.loaded.as_ref()?);
        let p = position - map.origin;
        map.layout.at(p.x.into(), p.y.into()).filter(|_| Arc::ptr_eq(&map.tree, &l.browser.tree))
    }

    pub fn map_view(&self, cx: &mut Context<Self>) -> Div {
        let base = div().relative().flex_none().h(self.map_height).p(px(MARGIN)).bg(rgb(EDITOR));
        let Some(b) = self.loaded.as_ref().map(|l| &l.browser) else { return base };
        let (tree, file_type, hovered) = (b.tree.clone(), b.file_type, b.hovered);
        let mut rings: HashMap<Node, u32> = b.hovered.map(|n| (n, MUTED)).into_iter().collect();
        rings.extend(b.marked.iter().filter(|n| **n != ROOT).map(|n| (*n, ACCENT)));
        let this = cx.entity();
        let picture = canvas(
            move |bounds, _, cx| this.update(cx, |this, _| this.lay_out_map(bounds)),
            move |bounds, layout, window, cx| {
                let Some(layout) = layout else { return };
                let place = |r: Rect| Bounds { origin: bounds.origin + point(px(r.x), px(r.y)), size: size(px(r.w), px(r.h)) };
                for c in &layout.cards {
                    let spot = place(c.rect);
                    let color = mix(rgb(PANEL), WHITE, 0.025 * c.depth.min(6) as f32);
                    window.paint_quad(quad(spot, px(6.0), color, px(1.0), mix(color, WHITE, 0.06), Default::default()));
                    header(&tree, c, spot, window, cx);
                }
                for t in &layout.tiles {
                    let shown = file_type.is_none() || (t.kind != Kind::Rest && file_type == leading_type(&tree, t.node));
                    let mut color = tile_color(&tree, t.node, t.kind);
                    if !shown {
                        color = mix(color, EDITOR, 0.75);
                    } else if hovered == Some(t.node) && t.kind != Kind::Rest {
                        color = mix(color, WHITE, 0.12);
                    }
                    let spot = place(t.rect);
                    let corner = (t.rect.w.min(t.rect.h) / 4.0).min(4.0);
                    window.paint_quad(fill(spot, color).corner_radii(px(corner)));
                    if shown && t.kind != Kind::Rest {
                        caption(&tree, t.node, spot, window, cx);
                    }
                }
                let cards = layout.cards.iter().flat_map(|c| chain(&tree, c).into_iter().map(|n| (c.rect, n, 6.0)));
                let tiles = layout.tiles.iter().filter(|t| t.kind != Kind::Rest).map(|t| (t.rect, t.node, 4.0));
                for (r, node, corner) in cards.chain(tiles) {
                    if let Some(color) = rings.get(&node) {
                        let clear = Rgba { a: 0.0, ..rgb(BLACK) };
                        window.paint_quad(quad(place(r), px(corner), clear, px(2.0), rgb(*color), Default::default()));
                    }
                }
            },
        );
        base.child(
            div()
                .id("map")
                .size_full()
                .overflow_hidden()
                .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                    let hit = this.map_node_at(e.position);
                    let changed = this.loaded.as_ref().is_some_and(|l| l.browser.hovered != hit);
                    if changed && this.drag.is_none() {
                        this.browse(cx, |b| b.hovered = hit);
                    }
                }))
                .on_hover(cx.listener(|this, over: &bool, _, cx| {
                    if !over {
                        this.browse(cx, |b| b.hovered = None);
                    }
                }))
                .on_click(cx.listener(|this, e: &ClickEvent, window, cx| {
                    if let Some(node) = this.map_node_at(e.position()) {
                        window.focus(&this.focus, cx);
                        this.browse(cx, |b| b.reveal(node));
                    }
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, e: &MouseDownEvent, _, cx| {
                        if let Some(node) = this.map_node_at(e.position) {
                            this.open_menu(node, e, cx);
                        }
                    }),
                )
                .child(picture.size_full()),
        )
        .when(b.map_root != ROOT, |d| {
            let out = button("map-out", "Show whole drive")
                .occlude()
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.browse(cx, |b| b.zoom_map(ROOT))));
            d.child(div().absolute().bottom_3().right_3().child(out))
        })
    }
}

/// The type of a file, or of the largest file down the largest folders.
fn leading_type(t: &Tree, mut n: Node) -> Option<u32> {
    while let Some(largest) = t.children(n).iter().max_by_key(|c| t.alloc(**c)) {
        n = *largest;
    }
    t.ext(n)
}

fn tile_color(t: &Tree, n: Node, kind: Kind) -> Rgba {
    match kind {
        Kind::File => mix(type_color(t.ext(n)), EDITOR, 0.32),
        Kind::Folder => mix(type_color(leading_type(t, n)), EDITOR, 0.48),
        Kind::Rest => mix(rgb(BORDER), EDITOR, 0.55),
    }
}

fn shape(text: &str, points: f32, weight: FontWeight, color: Rgba, window: &Window) -> ShapedLine {
    let text: SharedString = text.replace(['\n', '\r'], " ").into();
    let mut font = window.text_style().font();
    font.family = FONT.into();
    font.weight = weight;
    let run =
        TextRun { len: text.len(), font, color: color.into(), background_color: None, underline: None, strikethrough: None };
    window.text_system().shape_line(text, px(points), &[run], None)
}

/// Like `shape`, shortened to fit. `None` if hardly anything would be left.
fn shape_within(text: &str, room: Pixels, points: f32, weight: FontWeight, color: Rgba, window: &Window) -> Option<ShapedLine> {
    let line = shape(text, points, weight, color, window);
    if line.width <= room {
        return Some(line);
    }
    let letters = text.chars().count();
    let keep = (letters as f32 * (room / line.width)) as usize;
    let short: String = text.chars().take(keep.saturating_sub(2)).collect();
    (keep > 4).then(|| shape(&format!("{}…", short.trim_end()), points, weight, color, window))
}

fn draw(line: &ShapedLine, at: Point<Pixels>, window: &mut Window, cx: &mut App) {
    _ = line.paint(at, px(14.0), TextAlign::Left, None, window, cx);
}

/// The folders sharing a card, outermost first.
fn chain(t: &Tree, card: &Card) -> Vec<Node> {
    let above = t.ancestry(card.node);
    above.into_iter().skip_while(|n| *n != card.outer).collect()
}

/// Name on the left of a card's top, space used on the right.
fn header(t: &Tree, card: &Card, spot: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    let top = spot.origin.y + px((HEADER - 14.0) / 2.0);
    let (left, right) = (spot.origin.x + px(7.0), spot.origin.x + spot.size.width - px(7.0));
    let amount = shape(&bytes(t.alloc(card.outer)), 10.5, FontWeight::NORMAL, rgb(FAINT), window);
    let mut room = right - left;
    if room > amount.width + px(60.0) {
        draw(&amount, point(right - amount.width, top), window, cx);
        room -= amount.width + px(8.0);
    }
    let names: Vec<_> = chain(t, card).into_iter().map(|n| t.name(n)).collect();
    if let Some(name) = shape_within(&names.join(" / "), room, 11.5, FontWeight::SEMIBOLD, rgb(TEXT), window) {
        draw(&name, point(left, top), window, cx);
    }
}

/// Name, and space used below it, on tiles with room for them.
fn caption(t: &Tree, n: Node, spot: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    if spot.size.width < px(46.0) || spot.size.height < px(20.0) {
        return;
    }
    let room = spot.size.width - px(12.0);
    let at = spot.origin + point(px(6.0), px(4.0));
    let Some(name) = shape_within(t.name(n), room, 11.0, FontWeight::MEDIUM, rgb(WHITE), window) else { return };
    draw(&name, at, window, cx);
    if spot.size.height >= px(38.0) {
        let amount = shape(&bytes(t.alloc(n)), 10.5, FontWeight::NORMAL, Rgba { a: 0.65, ..rgb(WHITE) }, window);
        if amount.width <= room {
            draw(&amount, at + point(px(0.0), px(15.0)), window, cx);
        }
    }
}
