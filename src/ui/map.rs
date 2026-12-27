//! The treemap panel.
use super::{
    Mftree,
    browser::Browser,
    theme::{self, *},
    view::button,
};
use gpui::{
    App, BorderStyle, Bounds, ClickEvent, Context, Div, InteractiveElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    ParentElement, Pixels, Point, RenderImage, SharedString, StatefulInteractiveElement, Styled, TextAlign, TextRun, Window,
    canvas, div, outline, point, prelude::FluentBuilder, px, rgb, size,
};
use mftree::{
    fmt,
    tree::{Node, ROOT, Tree},
    treemap::{self, LABEL_H, Rect},
};
use std::{rc::Rc, sync::Arc};

/// Outlining more selected items than this would only slow drawing down.
const MAX_OUTLINES: usize = 200;

/// The treemap on screen, and what it was drawn from. Its layout is in device pixels.
pub struct Drawn {
    tree: Arc<Tree>,
    root: Node,
    size: (u32, u32),
    /// Device pixels per point.
    scale: f32,
    origin: Point<Pixels>,
    file_type: Option<u32>,
    layout: Rc<treemap::Map>,
    image: Arc<RenderImage>,
}

impl Mftree {
    /// Brings the treemap up to date, reusing whatever still fits.
    fn draw_map(&mut self, bounds: Bounds<Pixels>, window: &mut Window) -> Option<(Rc<treemap::Map>, Arc<RenderImage>)> {
        let b = &self.loaded.as_ref()?.browser;
        let scale = window.scale_factor();
        let device = |p: Pixels| (f32::from(p) * scale).round().max(1.0) as u32;
        let (w, h) = (device(bounds.size.width), device(bounds.size.height));
        let old = self.map.take();
        let layout = old
            .as_ref()
            .filter(|d| Arc::ptr_eq(&d.tree, &b.tree) && (d.root, d.size, d.scale) == (b.map_root, (w, h), scale))
            .map(|d| d.layout.clone());
        let image = old.as_ref().filter(|d| layout.is_some() && d.file_type == b.file_type).map(|d| d.image.clone());
        let layout = layout.unwrap_or_else(|| Rc::new(treemap::layout(&b.tree, b.map_root, w as f32, h as f32, scale)));
        let image = match image {
            Some(image) => image,
            None => {
                if let Some(old) = old {
                    _ = window.drop_image(old.image);
                }
                paint(b, &layout, w, h)?
            }
        };
        self.map = Some(Drawn {
            tree: b.tree.clone(),
            root: b.map_root,
            size: (w, h),
            scale,
            origin: bounds.origin,
            file_type: b.file_type,
            layout: layout.clone(),
            image: image.clone(),
        });
        Some((layout, image))
    }

    fn map_node_at(&self, position: Point<Pixels>) -> Option<Node> {
        let (map, l) = (self.map.as_ref()?, self.loaded.as_ref()?);
        if !Arc::ptr_eq(&map.tree, &l.browser.tree) {
            return None;
        }
        let p = position - map.origin;
        map.layout.at(f32::from(p.x) * map.scale, f32::from(p.y) * map.scale)
    }

    pub fn map_view(&self, cx: &mut Context<Self>) -> Div {
        let base = div().relative().flex_none().h(self.map_height).bg(rgb(PANEL));
        let Some(b) = self.loaded.as_ref().map(|l| &l.browser) else { return base };
        let tree = b.tree.clone();
        let mut outlined: Vec<(Node, u32)> = b.hovered.map(|n| (n, TEXT)).into_iter().collect();
        if b.marked.len() <= MAX_OUTLINES {
            outlined.extend(b.marked.iter().filter(|n| **n != ROOT).map(|n| (*n, WHITE)));
        }
        let this = cx.entity();
        let picture = canvas(
            move |bounds, window, cx| this.update(cx, |this, _| this.draw_map(bounds, window)),
            move |bounds, drawn, window, cx| {
                let Some((layout, image)) = drawn else { return };
                _ = window.paint_image(bounds, bounds, Default::default(), image, 0, false);
                let scale = window.scale_factor();
                let place = |r: Rect| Bounds {
                    origin: bounds.origin + point(px(r.x / scale), px(r.y / scale)),
                    size: size(px(r.w / scale), px(r.h / scale)),
                };
                for (r, folder) in &layout.boxes {
                    label(&tree, *folder, place(*r), TEXT, window, cx);
                }
                for c in &layout.cells {
                    let spot = place(c.rect);
                    if spot.size.width >= px(80.0) && spot.size.height > px(16.0) {
                        label(&tree, c.node, spot, WHITE, window, cx);
                    }
                }
                for (node, color) in outlined {
                    if let Some(r) = layout.find(node) {
                        window.paint_quad(outline(place(r), rgb(color), BorderStyle::Solid));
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
            d.child(div().absolute().bottom_2().right_2().child(out))
        })
    }
}

fn paint(b: &Browser, layout: &treemap::Map, w: u32, h: u32) -> Option<Arc<RenderImage>> {
    let color = |n: Node| {
        let rank = b.tree.ext(n);
        let c = if b.tree.is_dir(n) { rgb(BORDER) } else { type_color(rank) };
        // The light adds about half again, so start darker.
        let c = mix(c, BLACK, 0.36);
        let c = if b.file_type.is_some() && b.file_type != rank { mix(c, EDITOR, 0.82) } else { c };
        [c.r, c.g, c.b]
    };
    let back = rgb(theme::PANEL);
    let pixels = treemap::render(layout, w as usize, h as usize, [back.r, back.g, back.b], color);
    let frame = image::Frame::new(image::RgbaImage::from_raw(w, h, pixels)?);
    Some(Arc::new(RenderImage::new(vec![frame])))
}

/// Writes an item's name and space at the top of its box, shortening the name to fit.
fn label(tree: &Tree, node: Node, spot: Bounds<Pixels>, color: u32, window: &mut Window, cx: &mut App) {
    let mut font = window.text_style().font();
    font.family = FONT.into();
    let shape = |text: String| {
        let text: SharedString = text.replace(['\n', '\r'], " ").into();
        let run = TextRun {
            len: text.len(),
            font: font.clone(),
            color: rgb(color).into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        window.text_system().shape_line(text, px(10.5), &[run], None)
    };
    let (name, end) = (tree.name(node), if tree.is_dir(node) { "\\" } else { "" });
    let amount = fmt::bytes(tree.alloc(node));
    let room = spot.size.width - px(8.0);
    let mut line = shape(format!("{name}{end} ({amount})"));
    if line.width > room {
        let letters = name.chars().count();
        let average = line.width / (letters + amount.len() + 3) as f32;
        let cut = ((line.width - room) / average).ceil() as usize + 2;
        if cut >= letters {
            return;
        }
        let short: String = name.chars().take(letters - cut).collect();
        line = shape(format!("{short}… ({amount})"));
    }
    _ = line.paint(spot.origin + point(px(4.0), px(0.0)), px(LABEL_H + 1.0), TextAlign::Left, None, window, cx);
}
