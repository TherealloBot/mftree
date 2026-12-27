//! Tree View, File View and the file type panel.
use super::{
    Drag, Field, MAX_FILES, Mftree, ROW,
    browser::{Browser, Col, List, Tab},
    theme::*,
    view::{button, icon, meter},
};
use gpui::{
    AnyElement, ClickEvent, Context, Div, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ParentElement, Stateful,
    StatefulInteractiveElement, Styled, TextAlign, div, prelude::FluentBuilder, px, relative, rgb, uniform_list,
};
use mftree::{
    fmt::{bytes, count, date, percent},
    tree::{Node, ROOT, Tree},
};
use std::ops::Range;

/// Columns after the name.
const TREE_COLUMNS: [Col; 6] = [Col::Percent, Col::Size, Col::Alloc, Col::Files, Col::Folders, Col::Modified];
const FILE_COLUMNS: [Col; 3] = [Col::Size, Col::Alloc, Col::Modified];
const TYPE_WIDTHS: [f32; 3] = [50.0, 76.0, 66.0];
/// Room for the scrollbar.
const GUTTER: f32 = 12.0;

impl Col {
    fn title(self) -> &'static str {
        match self {
            Col::Name => "Name",
            Col::Percent => "% of parent",
            Col::Size => "Size",
            Col::Alloc => "Allocated",
            Col::Files => "Files",
            Col::Folders => "Folders",
            Col::Modified => "Modified",
        }
    }

    fn sized(self, d: Div) -> Div {
        let width = match self {
            Col::Name => return d.flex_1().min_w_0().px_2(),
            Col::Percent => 104.0,
            Col::Size | Col::Alloc => 84.0,
            Col::Files => 78.0,
            Col::Folders => 72.0,
            Col::Modified => 128.0,
        };
        d.flex_none().w(px(width)).px_2().justify_end()
    }

    fn cell(self, t: &Tree, n: Node) -> Div {
        let d = self.sized(div()).flex().items_center().whitespace_nowrap().text_color(rgb(MUTED));
        let counted = |v: u32| if t.is_dir(n) { count(v as u64) } else { String::new() };
        match self {
            Col::Name => d.child(t.name(n).to_string()),
            Col::Percent => {
                let part = t.parent(n).map_or(1.0, |p| percent(t.size(n), t.size(p)));
                let text = div().flex_none().w(px(42.0)).text_align(TextAlign::Right).child(format!("{:.1}%", part * 100.0));
                d.gap_2().child(meter(part, if t.is_dir(n) { ACCENT } else { FAINT })).child(text)
            }
            Col::Size => d.text_color(rgb(TEXT)).child(bytes(t.size(n))),
            Col::Alloc => d.child(bytes(t.alloc(n))),
            Col::Files => d.child(counted(t.files(n))),
            Col::Folders => d.child(counted(t.folders(n))),
            Col::Modified => d.child(date(t.mtime(n))),
        }
    }
}

fn header() -> Div {
    div()
        .flex()
        .flex_none()
        .h(px(26.0))
        .items_center()
        .pr(px(GUTTER))
        .border_b_1()
        .border_color(rgb(BORDER_SOFT))
        .text_size(px(12.0))
        .text_color(rgb(MUTED))
}

fn table() -> Div {
    div().flex().flex_col().flex_1().min_w_0()
}

fn node_icon(t: &Tree, n: Node) -> Div {
    if n == ROOT {
        return icon(DRIVE, ACCENT);
    }
    if t.is_dir(n) {
        return icon(FOLDER, YELLOW);
    }
    div().flex_none().w(px(16.0)).pl(px(2.0)).child(div().size(px(8.0)).rounded_sm().bg(type_color(t.ext(n))))
}

impl Mftree {
    pub fn lists(&self, cx: &mut Context<Self>) -> Div {
        let main = match self.loaded.as_ref().map(|l| &l.browser) {
            None => self.welcome(cx),
            Some(b) if b.tab == Tab::Tree => self.tree_table(b, cx),
            Some(b) => self.file_table(b, cx),
        };
        div().flex().flex_1().min_h_0().child(main).child(self.type_panel(cx))
    }

    fn welcome(&self, cx: &mut Context<Self>) -> Div {
        let body = table().items_center().justify_center().gap_2();
        if self.running.is_some() {
            return body.text_color(rgb(MUTED)).child("Scanning…");
        }
        body.child(div().text_size(px(18.0)).child("Choose a drive to see what's using it"))
            .child(div().text_color(rgb(MUTED)).child("Results appear here, largest folders first."))
            .child(
                button("scan-big", "Scan")
                    .mt_2()
                    .border_color(rgb(ACCENT))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.scan_drive(cx))),
            )
    }

    /// A list of equally tall rows with its scrollbar.
    fn list(
        &self,
        b: &Browser,
        list: List,
        items: usize,
        row: impl Fn(&Self, &Browser, usize, &mut Context<Self>) -> Option<Stateful<Div>> + 'static,
        cx: &mut Context<Self>,
    ) -> Div {
        let rows = move |this: &mut Self, range: Range<usize>, _: &mut gpui::Window, cx: &mut Context<Self>| -> Vec<AnyElement> {
            let Some(b) = this.loaded.as_ref().map(|l| &l.browser) else { return vec![] };
            range.filter_map(|i| row(this, b, i, cx)).map(|r| r.h(px(ROW)).w_full().into_any_element()).collect()
        };
        let held = matches!(self.drag, Some(Drag::Thumb(l, _)) if l == list);
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(uniform_list(("list", list as usize), items, cx.processor(rows)).track_scroll(b.scroll(list)).size_full())
            .children(b.scrollbar(list).map(|s| {
                div()
                    .id(("thumb", list as usize))
                    .absolute()
                    .right(px(1.0))
                    .top(s.top)
                    .w(px(9.0))
                    .h(s.height)
                    .rounded_sm()
                    .bg(rgb(if held { FAINT } else { SCROLLBAR }))
                    .hover(|s| s.bg(rgb(FAINT)))
                    .occlude()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, e: &MouseDownEvent, _, _| {
                            let Some(b) = this.loaded.as_ref().map(|l| &l.browser) else { return };
                            let Some(s) = b.scrollbar(list) else { return };
                            this.drag = Some(Drag::Thumb(list, e.position.y - b.list_bounds(list).origin.y - s.top));
                        }),
                    )
            }))
    }

    /// A row for a file or folder. `open` is what a double-click does.
    fn row(&self, b: &Browser, i: usize, node: Node, open: fn(&mut Browser, Node), cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id(i)
            .flex()
            .items_center()
            .pr(px(GUTTER))
            .map(|d| if b.marked.contains(&node) { d.bg(rgb(SELECTED)) } else { d.hover(|s| s.bg(rgb(HOVER))) })
            .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                window.focus(&this.focus, cx);
                this.browse(cx, |b| {
                    b.click(node, e.modifiers());
                    if e.click_count() == 2 {
                        open(b, node)
                    }
                });
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, e: &MouseDownEvent, _, cx| this.open_menu(node, e, cx)))
    }

    fn tree_table(&self, b: &Browser, cx: &mut Context<Self>) -> Div {
        let titles = [Col::Name].into_iter().chain(TREE_COLUMNS).map(|col| {
            let on = b.sort.by == col;
            let arrow = if b.sort.descending { ARROW_DOWN } else { ARROW_UP };
            col.sized(div())
                .id(col.title())
                .flex()
                .items_center()
                .gap_1()
                .h_full()
                .when(on, |d| d.text_color(rgb(TEXT)))
                .hover(|s| s.bg(rgb(HOVER)))
                .child(col.title())
                .when(on, |d| d.child(div().font_family(ICONS).text_size(px(8.0)).child(arrow)))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.browse(cx, |b| b.sort_by(col))))
        });
        table().child(header().children(titles)).child(self.list(b, List::Tree, b.rows.len(), Self::tree_row, cx))
    }

    fn tree_row(&self, b: &Browser, i: usize, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let (row, t) = (b.rows.get(i)?, &b.tree);
        let node = row.node;
        let arrow = match (t.children(node).is_empty(), b.is_open(node)) {
            (true, _) => "",
            (_, true) => ARROW_DOWN,
            (_, false) => ARROW_RIGHT,
        };
        let toggle = div()
            .id("arrow")
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(18.0))
            .font_family(ICONS)
            .text_size(px(8.0))
            .text_color(rgb(MUTED))
            .child(arrow)
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.browse(cx, |b| {
                    b.toggle(node);
                    b.select(node);
                });
            }));
        let name = div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap_1()
            .pl(px(6.0 + 14.0 * row.depth as f32))
            .child(toggle)
            .child(node_icon(t, node))
            .child(div().min_w_0().truncate().child(t.name(node).to_string()));
        Some(self.row(b, i, node, Browser::toggle, cx).child(name).children(TREE_COLUMNS.map(|c| c.cell(t, node))))
    }

    fn file_table(&self, b: &Browser, cx: &mut Context<Self>) -> Div {
        let n = b.files.len();
        let title = match (self.inputs[Field::Search as usize].text.trim().is_empty(), n) {
            (true, _) => format!("{} largest files", count(n as u64)),
            (false, 0) => "Nothing matches".into(),
            (false, MAX_FILES) => format!("{} largest matches", count(n as u64)),
            (false, _) => format!("{} matches", count(n as u64)),
        };
        let titles = FILE_COLUMNS.map(|c| c.sized(div()).flex().child(c.title()));
        table().child(header().child(div().flex_1().px_2().child(title)).children(titles)).child(self.list(
            b,
            List::Files,
            n,
            Self::file_row,
            cx,
        ))
    }

    fn file_row(&self, b: &Browser, i: usize, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let (node, t) = (*b.files.get(i)?, &b.tree);
        let folder = t.parent(node).map(|p| t.path(p)).unwrap_or_default();
        let name = div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap_1p5()
            .pl_2()
            .child(node_icon(t, node))
            .child(div().flex_none().max_w(relative(0.6)).truncate().child(t.name(node).to_string()))
            .child(div().min_w_0().truncate().text_size(px(12.0)).text_color(rgb(FAINT)).child(folder));
        Some(self.row(b, i, node, Browser::reveal, cx).child(name).children(FILE_COLUMNS.map(|c| c.cell(t, node))))
    }

    fn type_panel(&self, cx: &mut Context<Self>) -> Div {
        let titles = ["%", "Allocated", "Files"];
        let cells = std::array::from_fn::<_, 3, _>(|i| type_cell(i, titles[i].into()));
        let panel = div().flex().flex_col().flex_none().w(px(290.0)).bg(rgb(PANEL)).border_l_1().border_color(rgb(BORDER));
        let panel = panel.child(header().pl_3().child(div().flex_1().child("File type")).children(cells));
        match self.loaded.as_ref().map(|l| &l.browser) {
            Some(b) => panel.child(self.list(b, List::Types, b.tree.ext_stats().len(), Self::type_row, cx)),
            None => panel,
        }
    }

    fn type_row(&self, b: &Browser, i: usize, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let (rank, t) = (i as u32, b.tree.ext_stats().get(i)?);
        let on = b.file_type == Some(rank);
        let share = percent(t.alloc, b.tree.alloc(ROOT)) * 100.0;
        let name = if t.name.is_empty() { "no extension".into() } else { format!(".{}", t.name) };
        let row = div()
            .id(i)
            .flex()
            .items_center()
            .pl_3()
            .pr(px(GUTTER))
            .map(|d| if on { d.bg(rgb(SELECTED)) } else { d.hover(|s| s.bg(rgb(HOVER))) })
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.browse(cx, |b| b.file_type = (b.file_type != Some(rank)).then_some(rank))
            }))
            .child(div().flex_none().size(px(10.0)).mr_2().rounded_sm().bg(type_color(Some(rank))))
            .child(div().flex_1().min_w_0().truncate().child(name))
            .child(type_cell(0, format!("{share:.1}%")))
            .child(type_cell(1, bytes(t.alloc)))
            .child(type_cell(2, count(t.files as u64)));
        Some(row)
    }
}

fn type_cell(i: usize, text: String) -> Div {
    div().flex_none().w(px(TYPE_WIDTHS[i])).text_align(TextAlign::Right).text_color(rgb(MUTED)).child(text)
}
