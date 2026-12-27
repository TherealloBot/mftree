//! Rendering.
use super::{Col, Drag, Field, List, Mftree, ROW, Tab, theme::*};
use gpui::{
    AnyElement, AppContext, ClickEvent, Context, CursorStyle, Div, FontWeight, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Render, SharedString, Stateful, StatefulInteractiveElement,
    Styled, TextAlign, TextRun, Window, WindowControlArea, anchored, canvas, deferred, div, outline, point,
    prelude::FluentBuilder, px, relative, rgb, size, uniform_list,
};
use mftree::{
    Method,
    tree::{Node, Tree},
    win,
};
use std::{ops::Range, sync::atomic::Ordering::Relaxed};

pub const STATUS: f32 = 26.0;
const ICONS: &str = "Segoe Fluent Icons";
const COLUMNS: [(Col, &str, f32); 7] = [
    (Col::Name, "Name", 0.0),
    (Col::Percent, "% of parent", 104.0),
    (Col::Size, "Size", 84.0),
    (Col::Alloc, "Allocated", 84.0),
    (Col::Files, "Files", 78.0),
    (Col::Folders, "Folders", 72.0),
    (Col::Modified, "Modified", 128.0),
];

fn icon(glyph: &'static str, color: u32) -> Div {
    div().flex_none().w(px(16.0)).font_family(ICONS).text_size(px(12.0)).text_color(rgb(color)).child(glyph)
}

fn button(id: &'static str, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap_1p5()
        .h(px(26.0))
        .px_2p5()
        .rounded_md()
        .border_1()
        .border_color(rgb(BORDER))
        .bg(rgb(PANEL))
        .hover(|s| s.bg(rgb(HOVER)))
        .active(|s| s.bg(rgb(SELECTED)))
        .child(label.into())
}

/// A thin meter; `part` is 0 to 1.
fn meter(part: f32, color: u32) -> Div {
    div()
        .h(px(6.0))
        .w_full()
        .rounded_full()
        .bg(rgb(BORDER_SOFT))
        .child(div().h_full().rounded_full().bg(rgb(color)).w(relative(part.clamp(0.0, 1.0))))
}

fn number(width: f32, text: String) -> Div {
    div().flex_none().w(px(width)).px_2().text_align(TextAlign::Right).text_color(rgb(MUTED)).whitespace_nowrap().child(text)
}

fn node_icon(tree: &Tree, node: Node) -> AnyElement {
    if node == tree.root() {
        return icon("\u{eda2}", ACCENT).into_any_element();
    }
    if tree.is_dir(node) {
        return icon("\u{e8b7}", YELLOW).into_any_element();
    }
    let dot = div().size(px(8.0)).rounded_sm().bg(type_color(tree.ext(node)));
    div().flex_none().w(px(16.0)).pl(px(2.0)).child(dot).into_any_element()
}

struct Tip(&'static str);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(rgb(BORDER))
            .bg(rgb(PANEL))
            .shadow_md()
            .font_family("Segoe UI")
            .text_size(px(12.0))
            .text_color(rgb(TEXT))
            .child(self.0)
    }
}

impl Render for Mftree {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("app")
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(EDITOR))
            .text_color(rgb(TEXT))
            .text_size(px(13.0))
            .font_family("Segoe UI")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_move(cx.listener(|this, e, window, cx| this.mouse_move(e, window, cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    if this.drag.take().is_some() {
                        cx.notify()
                    }
                }),
            )
            .child(self.title_bar(window, cx))
            .child(self.toolbar(cx))
            .children(self.filter_bar.then(|| self.filter_row(window, cx)))
            .child(self.tabs(window, cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(match self.tab {
                        _ if self.scan.is_none() => self.welcome(cx),
                        Tab::Tree => self.tree_table(cx),
                        Tab::Files => self.file_table(cx),
                    })
                    .child(self.type_panel(cx)),
            )
            .child(
                div()
                    .id("split")
                    .flex_none()
                    .h(px(5.0))
                    .border_t_1()
                    .border_color(rgb(BORDER))
                    .bg(rgb(PANEL))
                    .cursor(CursorStyle::ResizeUpDown)
                    .hover(|s| s.bg(rgb(ACCENT)))
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, _| this.drag = Some(Drag::Split))),
            )
            .child(self.map_view(cx))
            .child(self.status_bar())
            .children(self.drive_popup(cx))
            .children(self.context_menu(cx))
    }
}

impl Mftree {
    fn title_bar(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let control = |id: &'static str, glyph: &'static str, area, hover: u32| {
            div()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .w(px(44.0))
                .h_full()
                .font_family(ICONS)
                .text_size(px(10.0))
                .hover(move |s| s.bg(rgb(hover)))
                .window_control_area(area)
                .child(glyph)
        };
        div()
            .flex()
            .flex_none()
            .h(px(34.0))
            .bg(rgb(TITLE_BAR))
            .border_b_1()
            .border_color(rgb(BORDER))
            .child(
                div()
                    .id("drag")
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .pl_3()
                    .pr_2()
                    .window_control_area(WindowControlArea::Drag)
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("mftree"))
                    .children(
                        self.scan
                            .as_ref()
                            .map(|s| div().max_w(px(500.0)).truncate().text_color(rgb(MUTED)).child(s.tree.name(0).to_string())),
                    ),
            )
            .child(self.shield(cx))
            .child(div().id("drag-rest").flex_1().window_control_area(WindowControlArea::Drag))
            .child(control("min", "\u{e921}", WindowControlArea::Min, HOVER))
            .child(control("max", if window.is_maximized() { "\u{e923}" } else { "\u{e922}" }, WindowControlArea::Max, HOVER))
            .child(control("close", "\u{e8bb}", WindowControlArea::Close, 0xc42b1c))
    }

    /// Shows whether we have admin rights, and asks for them when clicked.
    fn shield(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let admin = self.admin;
        div()
            .id("shield")
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .my_auto()
            .size(px(24.0))
            .rounded_md()
            .font_family(ICONS)
            .text_size(px(14.0))
            .text_color(rgb(if admin { GREEN } else { YELLOW }))
            .child("\u{ea18}")
            .tooltip(move |_, cx| {
                cx.new(|_| {
                    Tip(if admin { "Running as administrator" } else { "Restart as administrator for a faster, complete scan" })
                })
                .into()
            })
            .when(!admin, |d| {
                d.cursor(CursorStyle::PointingHand)
                    .hover(|s| s.bg(rgb(SELECTED)))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.restart_as_admin(cx)))
            })
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> Div {
        let drive = self.drives.get(self.drive);
        let label = drive.map_or("No drives".into(), |d| {
            format!("{}:  {}", d.letter, if d.label.is_empty() { "Local Disk" } else { &d.label })
        });
        let used = drive.map_or(0, |d| d.total - d.free);
        let part = drive.map_or(0.0, |d| percent(used, d.total));
        let stat = |name: &'static str, value: String| {
            div().flex().flex_none().gap_1p5().child(div().text_color(rgb(FAINT)).child(name)).child(value)
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .h(px(42.0))
            .px_3()
            .bg(rgb(PANEL))
            .border_b_1()
            .border_color(rgb(BORDER_SOFT))
            .child(
                button("drive", "")
                    .relative()
                    .child({
                        let spot = self.drive_button.clone();
                        canvas(move |bounds, _, _| spot.set(bounds), |_, _, _, _| {}).absolute().inset_0()
                    })
                    .w(px(190.0))
                    .child(icon("\u{eda2}", ACCENT))
                    .child(div().flex_1().min_w_0().truncate().child(label))
                    .child(icon("\u{e70d}", FAINT))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.drives = win::drives();
                        this.drive = this.drive.min(this.drives.len().saturating_sub(1));
                        this.drive_menu = !this.drive_menu;
                        cx.notify();
                    })),
            )
            .child(match self.running {
                None => button("scan", "Scan")
                    .border_color(rgb(ACCENT))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.scan_drive(cx))),
                Some(_) => button("scan", "Stop").on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.stop();
                    cx.notify();
                })),
            })
            .child(
                button("filter", if self.is_filtered() { "Filtered" } else { "Filter" })
                    .when(self.is_filtered(), |d| d.border_color(rgb(ACCENT)).text_color(rgb(ACCENT)))
                    .when(self.filter_bar, |d| d.bg(rgb(SELECTED)))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.filter_bar = !this.filter_bar;
                        window.focus(if this.filter_bar { &this.include.focus } else { &this.focus }, cx);
                        cx.notify();
                    })),
            )
            .when(self.scan.is_some(), |d| {
                d.child(button("export", "Export CSV").on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.export(0, cx))))
            })
            .child(div().flex_1())
            .children(drive.map(|d| {
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_4()
                    .child(stat("Total", bytes(d.total)))
                    .child(stat("Used", bytes(used)))
                    .child(stat("Free", bytes(d.free)))
                    .child(div().w(px(120.0)).child(meter(part, if part > 0.9 { RED } else { ACCENT })))
            }))
    }

    fn tabs(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let tab = |id: &'static str, name: &'static str, tab: Tab| {
            let on = self.tab == tab;
            div()
                .id(id)
                .flex()
                .items_center()
                .h_full()
                .px_4()
                .border_r_1()
                .border_color(rgb(BORDER_SOFT))
                .text_color(rgb(if on { TEXT } else { MUTED }))
                .when(on, |d| d.bg(rgb(EDITOR)))
                .hover(|s| s.text_color(rgb(TEXT)))
                .child(name)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.show_tab(tab);
                    cx.notify();
                }))
        };
        div()
            .flex()
            .flex_none()
            .h(px(32.0))
            .bg(rgb(PANEL))
            .border_b_1()
            .border_color(rgb(BORDER_SOFT))
            .child(tab("tab-tree", "Tree View", Tab::Tree))
            .child(tab("tab-files", "File View", Tab::Files))
            .child(div().flex_1())
            .child(
                self.text_input(Field::Search, "Search files and folders (Ctrl+F)", window, cx).my(px(3.0)).mr_2().w(px(330.0)),
            )
    }

    /// A one-line text box. The caret sits at the end; there is no cursor movement.
    fn text_input(&self, field: Field, hint: &'static str, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let input = match field {
            Field::Search => &self.search,
            Field::Include => &self.include,
            Field::Exclude => &self.exclude,
        };
        let typing = input.focus.is_focused(window);
        let wrong = self.filter_error.as_ref().is_some_and(|e| e.0 == field);
        div()
            .id(("input", field as usize))
            .track_focus(&input.focus)
            .on_key_down(cx.listener(move |this, e, window, cx| this.input_key(field, e, window, cx)))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                let focus = this.input(field).focus.clone();
                window.focus(&focus, cx);
                cx.notify();
            }))
            .flex()
            .items_center()
            .gap_1p5()
            .h(px(26.0))
            .px_2()
            .rounded_md()
            .border_1()
            .border_color(rgb(match (wrong, typing) {
                (true, _) => RED,
                (_, true) => ACCENT,
                _ => BORDER,
            }))
            .bg(rgb(EDITOR))
            .cursor(CursorStyle::IBeam)
            .when(field == Field::Search, |d| d.child(icon("\u{e721}", FAINT)))
            .child(if input.text.is_empty() && !typing {
                div().min_w_0().truncate().text_color(rgb(FAINT)).child(hint)
            } else {
                // Long text shows its end, where the typing happens.
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .items_center()
                    .child(input.text.clone())
                    .when(typing, |d| d.child(div().flex_none().w(px(1.0)).h(px(16.0)).bg(rgb(ACCENT))))
            })
            .when(!input.text.is_empty(), |d| {
                d.child(icon("\u{e711}", MUTED).id(("clear", field as usize)).cursor(CursorStyle::PointingHand).on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.input(field).text.clear();
                        if field == Field::Search {
                            this.show_tab(Tab::Tree);
                            this.find_files(cx);
                        } else {
                            this.apply_filter(cx);
                        }
                        cx.notify();
                    }),
                ))
            })
    }

    fn filter_row(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let label = |t: &'static str| div().flex_none().text_color(rgb(MUTED)).child(t);
        let problem = self.filter_error.as_ref().filter(|e| e.0 != Field::Search);
        div()
            .flex()
            .flex_none()
            .flex_col()
            .gap_1()
            .px_3()
            .py_2()
            .bg(rgb(PANEL))
            .border_b_1()
            .border_color(rgb(BORDER_SOFT))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(label("Include"))
                    .child(self.text_input(Field::Include, "for example *.mp4|*.mkv >100m", window, cx).flex_1().min_w_0())
                    .child(label("Exclude"))
                    .child(self.text_input(Field::Exclude, "for example node_modules|.git", window, cx).flex_1().min_w_0())
                    .child(button("apply", "Apply").border_color(rgb(ACCENT)).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.apply_filter(cx);
                    }))),
            )
            .child(match problem {
                Some((_, e)) => div().text_size(px(12.0)).text_color(rgb(RED)).child(e.clone()),
                None => div().text_size(px(12.0)).text_color(rgb(FAINT)).truncate().child(
                    "space = and   | = or   ! = not   \"exact text\"   \\folder\\   /regex/   >100m   a>1g   >2026/01/31   <today-30   =folder   =file",
                ),
            })
    }

    fn welcome(&self, cx: &mut Context<Self>) -> AnyElement {
        let body = div().flex().flex_col().flex_1().min_w_0().items_center().justify_center().gap_2();
        if self.running.is_some() {
            return body.text_color(rgb(MUTED)).child("Scanning…").into_any_element();
        }
        body.child(div().text_size(px(18.0)).child("Choose a drive to see what's using it"))
            .child(div().text_color(rgb(MUTED)).child("Results appear here, largest folders first."))
            .child(
                button("scan-big", "Scan")
                    .mt_2()
                    .border_color(rgb(ACCENT))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.scan_drive(cx))),
            )
            .into_any_element()
    }

    /// Wraps a list with its scrollbar.
    fn scrolled(&self, list: List, content: impl IntoElement, cx: &mut Context<Self>) -> Div {
        let held = matches!(self.drag, Some(Drag::Thumb(l, _)) if l == list);
        div().relative().flex_1().min_h_0().child(content).children(self.thumb(list).map(|(top, height, ..)| {
            div()
                .id(("thumb", list as usize))
                .absolute()
                .right(px(1.0))
                .top(top)
                .w(px(9.0))
                .h(height)
                .rounded_sm()
                .bg(rgb(if held { FAINT } else { BORDER }))
                .hover(|s| s.bg(rgb(FAINT)))
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, e: &MouseDownEvent, _, _| {
                        let Some((top, ..)) = this.thumb(list) else { return };
                        let origin = this.handle(list).0.borrow().base_handle.bounds().origin.y;
                        this.drag = Some(Drag::Thumb(list, e.position.y - origin - top));
                    }),
                )
        }))
    }

    fn header(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_none()
            .h(px(26.0))
            .items_center()
            .pr(px(12.0))
            .border_b_1()
            .border_color(rgb(BORDER_SOFT))
            .text_size(px(12.0))
            .text_color(rgb(MUTED))
            .children(COLUMNS.map(|(col, name, width)| {
                let on = self.sort.0 == col;
                div()
                    .id(name)
                    .flex()
                    .items_center()
                    .gap_1()
                    .h_full()
                    .px_2()
                    .map(|d| if width == 0.0 { d.flex_1().min_w_0() } else { d.flex_none().w(px(width)).justify_end() })
                    .when(on, |d| d.text_color(rgb(TEXT)))
                    .hover(|s| s.bg(rgb(HOVER)))
                    .child(name)
                    .when(on, |d| {
                        d.child(div().font_family(ICONS).text_size(px(8.0)).child(if self.sort.1 {
                            "\u{e70d}"
                        } else {
                            "\u{e70e}"
                        }))
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.sort_by(col);
                        cx.notify();
                    }))
            }))
    }

    /// Shared look and mouse behaviour of a file or folder row.
    fn row(&self, id: usize, node: Node, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id(id)
            .flex()
            .items_center()
            .h(px(ROW))
            .w_full()
            .pr(px(12.0))
            .map(|d| if self.marked.contains(&node) { d.bg(rgb(SELECTED)) } else { d.hover(|s| s.bg(rgb(HOVER))) })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    this.open_menu(node, e, cx);
                }),
            )
    }

    fn tree_table(&self, cx: &mut Context<Self>) -> AnyElement {
        let list =
            uniform_list("tree", self.rows.len(), cx.processor(|this, range: Range<usize>, _, cx| this.tree_rows(range, cx)))
                .track_scroll(&self.tree_scroll)
                .size_full();
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(self.header(cx))
            .child(self.scrolled(List::Tree, list, cx))
            .into_any_element()
    }

    fn tree_rows(&self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(tree) = self.tree() else { return vec![] };
        range
            .filter_map(|i| {
                let row = *self.rows.get(i)?;
                let node = row.node;
                let part = tree.parent(node).map_or(1.0, |p| percent(tree.size(node), tree.size(p)));
                let dir = tree.is_dir(node);
                let arrow = match (tree.children(node).is_empty(), self.open.contains(&node)) {
                    (true, _) => "",
                    (_, true) => "\u{e70d}",
                    (_, false) => "\u{e76c}",
                };
                let counted = |n: u32| if dir { count(n as u64) } else { String::new() };
                Some(
                    self.row(i, node, cx)
                        .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                            window.focus(&this.focus, cx);
                            this.click_row(node, e.modifiers());
                            if e.click_count() == 2 {
                                this.toggle(node)
                            }
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex()
                                .flex_1()
                                .min_w_0()
                                .items_center()
                                .gap_1()
                                .pl(px(6.0 + 14.0 * row.depth as f32))
                                .child(
                                    div()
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
                                        .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                                            // The second click of a double-click belongs to the row.
                                            cx.stop_propagation();
                                            if e.click_count() % 2 == 1 || !arrow.is_empty() {
                                                this.toggle(node)
                                            }
                                            this.select(node);
                                            cx.notify();
                                        })),
                                )
                                .child(node_icon(tree, node))
                                .child(div().min_w_0().truncate().child(tree.name(node).to_string())),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_none()
                                .items_center()
                                .gap_2()
                                .w(px(104.0))
                                .px_2()
                                .child(meter(part, if dir { ACCENT } else { FAINT }))
                                .child(
                                    div()
                                        .flex_none()
                                        .w(px(42.0))
                                        .text_align(TextAlign::Right)
                                        .text_color(rgb(MUTED))
                                        .child(format!("{:.1}%", part * 100.0)),
                                ),
                        )
                        .child(number(84.0, bytes(tree.size(node))).text_color(rgb(TEXT)))
                        .child(number(84.0, bytes(tree.alloc(node))))
                        .child(number(78.0, counted(tree.files(node))))
                        .child(number(72.0, counted(tree.folders(node))))
                        .child(number(128.0, date(win::local_time(tree.mtime(node)))))
                        .into_any_element(),
                )
            })
            .collect()
    }

    fn file_table(&self, cx: &mut Context<Self>) -> AnyElement {
        let list =
            uniform_list("files", self.files.len(), cx.processor(|this, range: Range<usize>, _, cx| this.file_rows(range, cx)))
                .track_scroll(&self.file_scroll)
                .size_full();
        let title = match (self.search.text.trim().is_empty(), self.files.len()) {
            (true, n) => format!("{} largest files", count(n as u64)),
            (false, super::MAX_FILES) => format!("{} largest matches", count(super::MAX_FILES as u64)),
            (false, 0) => "Nothing matches".into(),
            (false, n) => format!("{} matches", count(n as u64)),
        };
        let head = |w: f32, t: &'static str| div().flex_none().w(px(w)).px_2().text_align(TextAlign::Right).child(t);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(26.0))
                    .pr(px(12.0))
                    .border_b_1()
                    .border_color(rgb(BORDER_SOFT))
                    .text_size(px(12.0))
                    .text_color(rgb(MUTED))
                    .child(div().flex_1().px_2().child(title))
                    .child(head(84.0, "Size"))
                    .child(head(84.0, "Allocated"))
                    .child(head(128.0, "Modified")),
            )
            .child(self.scrolled(List::Files, list, cx))
            .into_any_element()
    }

    fn file_rows(&self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(tree) = self.tree() else { return vec![] };
        range
            .filter_map(|i| {
                let node = *self.files.get(i)?;
                let folder = tree.parent(node).map(|p| tree.path(p)).unwrap_or_default();
                Some(
                    self.row(i, node, cx)
                        .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                            window.focus(&this.focus, cx);
                            this.click_row(node, e.modifiers());
                            if e.click_count() == 2 {
                                this.reveal(node);
                            }
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex()
                                .flex_1()
                                .min_w_0()
                                .items_center()
                                .gap_1p5()
                                .pl_2()
                                .child(node_icon(tree, node))
                                .child(div().flex_none().max_w(relative(0.6)).truncate().child(tree.name(node).to_string()))
                                .child(div().min_w_0().truncate().text_size(px(12.0)).text_color(rgb(FAINT)).child(folder)),
                        )
                        .child(number(84.0, bytes(tree.size(node))).text_color(rgb(TEXT)))
                        .child(number(84.0, bytes(tree.alloc(node))))
                        .child(number(128.0, date(win::local_time(tree.mtime(node)))))
                        .into_any_element(),
                )
            })
            .collect()
    }

    fn type_panel(&self, cx: &mut Context<Self>) -> Div {
        let n = self.list_len(List::Types);
        let list = uniform_list("types", n, cx.processor(|this, range: Range<usize>, _, cx| this.type_rows(range, cx)))
            .track_scroll(&self.type_scroll)
            .size_full();
        let head = |w: f32, t: &'static str| div().flex_none().w(px(w)).text_align(TextAlign::Right).child(t);
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(290.0))
            .bg(rgb(PANEL))
            .border_l_1()
            .border_color(rgb(BORDER))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(26.0))
                    .pl_3()
                    .pr(px(16.0))
                    .border_b_1()
                    .border_color(rgb(BORDER_SOFT))
                    .text_size(px(12.0))
                    .text_color(rgb(MUTED))
                    .child(div().flex_1().child("File type"))
                    .child(head(50.0, "%"))
                    .child(head(76.0, "Allocated"))
                    .child(head(66.0, "Files")),
            )
            .child(self.scrolled(List::Types, list, cx))
    }

    fn type_rows(&self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(tree) = self.tree() else { return vec![] };
        let total = tree.alloc(0);
        range
            .filter_map(|i| {
                let t = tree.ext_stats().get(i)?;
                let on = self.type_filter == Some(i as u32);
                let cell =
                    |w: f32, s: String| div().flex_none().w(px(w)).text_align(TextAlign::Right).text_color(rgb(MUTED)).child(s);
                Some(
                    div()
                        .id(i)
                        .flex()
                        .items_center()
                        .gap_2()
                        .h(px(ROW))
                        .w_full()
                        .pl_3()
                        .pr(px(16.0))
                        .map(|d| if on { d.bg(rgb(SELECTED)) } else { d.hover(|s| s.bg(rgb(HOVER))) })
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.type_filter = if on { None } else { Some(i as u32) };
                            cx.notify();
                        }))
                        .child(div().flex_none().size(px(10.0)).rounded_sm().bg(type_color(Some(i as u32))))
                        .child(div().flex_1().min_w_0().truncate().child(if t.name.is_empty() {
                            "no extension".into()
                        } else {
                            format!(".{}", t.name)
                        }))
                        .child(
                            div()
                                .flex()
                                .flex_none()
                                .child(cell(50.0, format!("{:.1}%", percent(t.alloc, total) * 100.0)))
                                .child(cell(76.0, bytes(t.alloc)))
                                .child(cell(66.0, count(t.files as u64))),
                        )
                        .into_any_element(),
                )
            })
            .collect()
    }

    fn map_view(&self, cx: &mut Context<Self>) -> Div {
        let base = div().relative().flex_none().h(self.map_height).bg(rgb(PANEL));
        let Some(tree) = self.tree().cloned() else { return base };
        let (this, hovered) = (cx.entity(), self.hovered);
        let marked: Vec<Node> = if self.marked.len() <= 200 { self.marked.iter().copied().collect() } else { vec![] };
        // Where the map was drawn, and device pixels per point.
        let place = std::rc::Rc::new(std::cell::Cell::new((point(px(0.0), px(0.0)), 1.0f32)));
        let at = {
            let place = place.clone();
            move |this: &Mftree, p: gpui::Point<gpui::Pixels>| {
                let (origin, scale) = place.get();
                let p = p - origin;
                this.map.layout.at(f32::from(p.x) * scale, f32::from(p.y) * scale)
            }
        };
        let (at_move, at_menu) = (at.clone(), at.clone());
        let paint = canvas(
            move |bounds, window, cx| {
                let scale = window.scale_factor();
                place.set((bounds.origin, scale));
                let device = |p: gpui::Pixels| (f32::from(p) * scale).round().max(1.0) as u32;
                this.update(cx, |this, _| this.draw_map(device(bounds.size.width), device(bounds.size.height), scale, window))
            },
            move |bounds, map, window, cx| {
                let scale = window.scale_factor();
                let Some(image) = map.image else { return };
                _ = window.paint_image(bounds, bounds, Default::default(), image, 0, false);
                let spot = |r: mftree::treemap::Rect| gpui::Bounds {
                    origin: bounds.origin + point(px(r.x / scale), px(r.y / scale)),
                    size: size(px(r.w / scale), px(r.h / scale)),
                };
                let mut font = window.text_style().font();
                font.family = "Segoe UI".into();
                let shape = |text: String, color: u32, window: &Window| {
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
                let label = |r: mftree::treemap::Rect, node: Node, color: u32, window: &mut Window, cx: &mut gpui::App| {
                    let (name, end) = (tree.name(node), if tree.is_dir(node) { "\\" } else { "" });
                    let amount = bytes(tree.alloc(node));
                    let room = r.w / scale - 8.0;
                    let mut line = shape(format!("{name}{end} ({amount})"), color, window);
                    let width = f32::from(line.width);
                    if width > room {
                        // Shorten the name, keeping the size.
                        let letters = name.chars().count();
                        let over = ((width - room) / (width / (letters + amount.len() + 3) as f32)).ceil() as usize + 2;
                        if over >= letters {
                            return;
                        }
                        let short: String = name.chars().take(letters - over).collect();
                        line = shape(format!("{short}… ({amount})"), color, window);
                    }
                    let origin = spot(r).origin + point(px(4.0), px(0.0));
                    _ = line.paint(origin, px(mftree::treemap::LABEL_H + 1.0), TextAlign::Left, None, window, cx);
                };
                for (r, node) in &map.layout.boxes {
                    label(*r, *node, TEXT, window, cx);
                }
                for c in map.layout.cells.iter().filter(|c| c.rect.w >= 80.0 * scale && c.rect.h > 16.0 * scale) {
                    label(c.rect, c.node, 0xffffff, window, cx);
                }
                let find = |n: Node| {
                    let cell = map.layout.cells.iter().find(|c| c.node == n).map(|c| c.rect);
                    cell.or_else(|| map.layout.boxes.iter().find(|b| b.1 == n).map(|b| b.0))
                };
                for (n, color) in
                    hovered.iter().map(|n| (*n, TEXT)).chain(marked.iter().filter(|n| **n != 0).map(|n| (*n, 0xffffff)))
                {
                    if let Some(r) = find(n) {
                        window.paint_quad(outline(spot(r), rgb(color), gpui::BorderStyle::Solid));
                    }
                }
            },
        )
        .size_full();
        base.child(
            div()
                .id("map")
                .size_full()
                .overflow_hidden()
                .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                    let hit = at_move(this, e.position);
                    if this.hovered != hit && this.drag.is_none() {
                        this.hovered = hit;
                        cx.notify();
                    }
                }))
                .on_hover(cx.listener(|this, over: &bool, _, cx| {
                    if !over && this.hovered.take().is_some() {
                        cx.notify()
                    }
                }))
                .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                    let Some(node) = at(this, e.position()) else { return };
                    window.focus(&this.focus, cx);
                    this.reveal(node);
                    cx.notify();
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                        if let Some(node) = at_menu(this, e.position) {
                            this.open_menu(node, e, cx);
                        }
                    }),
                )
                .child(paint),
        )
        .when(self.map_root != 0, |d| {
            d.child(div().absolute().bottom_2().right_2().child(button("map-out", "Show whole drive").occlude().on_click(
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.map_root = 0;
                    cx.notify();
                }),
            )))
        })
    }

    /// Right-click shows our menu; with Shift, the one from Windows.
    fn open_menu(&mut self, node: Node, e: &MouseDownEvent, cx: &mut Context<Self>) {
        if !self.marked.contains(&node) {
            self.select(node);
        }
        if e.modifiers.shift {
            self.system_menu(node, cx);
        } else {
            self.menu = Some((e.position, node));
        }
        cx.notify();
    }

    fn status_bar(&self) -> Div {
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_3()
            .h(px(STATUS))
            .px_3()
            .bg(rgb(TITLE_BAR))
            .border_t_1()
            .border_color(rgb(BORDER))
            .text_size(px(12.0))
            .text_color(rgb(MUTED));
        if let Some(r) = &self.running {
            let (done, total) = (r.progress.done.load(Relaxed), r.progress.total.load(Relaxed));
            let text = if total > 0 {
                format!("Scanning {}  {} of {}", r.path, bytes(done), bytes(total))
            } else {
                format!("Scanning {}  {} items", r.path, count(done))
            };
            return bar
                .child(div().flex_none().text_color(rgb(TEXT)).child(text))
                .when(total > 0, |d| d.child(div().w(px(180.0)).child(meter(percent(done, total), ACCENT))))
                .child(format!("{:.1} s", r.since.elapsed().as_secs_f32()));
        }
        if let Some(e) = &self.error {
            return bar.child(div().text_color(rgb(RED)).child(format!("Scan failed: {e}")));
        }
        let Some(s) = &self.scan else { return bar.child("Ready") };
        let t = &s.tree;
        let left = match self.hovered.or(self.selected.filter(|_| self.marked.len() == 1)) {
            Some(n) => format!("{}   {}", t.path(n), bytes(t.size(n))),
            None if self.marked.len() > 1 => format!("{} items selected", count(self.marked.len() as u64)),
            None => String::new(),
        };
        let how = match s.method {
            Method::Mft => "MFT",
            Method::Walk => "folder scan",
        };
        let fact = |name: &'static str, value: String| {
            div().flex().flex_none().gap_1().child(format!("{name}:")).child(div().text_color(rgb(TEXT)).child(value))
        };
        bar.children(self.selection.map(|s| {
            div()
                .flex()
                .flex_none()
                .gap_3()
                .child(fact("Selected Files", count(s.files)))
                .child(fact("Total Size", bytes(s.size)))
                .child(fact("Allocated", bytes(s.alloc)))
        }))
        .child(div().flex_1().min_w_0().truncate().child(left))
        .children(
            self.note.as_ref().map(|(text, bad)| {
                div().min_w_0().truncate().text_color(rgb(if *bad { RED } else { GREEN })).child(text.clone())
            }),
        )
        .when(s.method == Method::Walk && t.skipped > 0, |d| {
            d.child(div().flex_none().text_color(rgb(YELLOW)).child(format!("{} folders not readable", count(t.skipped as u64))))
        })
        .child(div().flex_none().child(format!("{} files, {} folders", count(t.files(0) as u64), count(t.folders(0) as u64))))
        .child(div().flex_none().child(format!("{:.2} s ({how})", s.took.as_secs_f32())))
    }

    fn popup(&self) -> Div {
        div().occlude().flex().flex_col().p_1().rounded_lg().border_1().border_color(rgb(BORDER)).bg(rgb(PANEL)).shadow_lg()
    }

    fn drive_popup(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if !self.drive_menu {
            return None;
        }
        let list = self.popup().w(px(320.0)).children(self.drives.iter().enumerate().map(|(i, d)| {
            let used = d.total - d.free;
            div()
                .id(("drive", i))
                .flex()
                .items_center()
                .gap_2()
                .h(px(30.0))
                .px_2()
                .rounded_md()
                .when(i == self.drive, |r| r.bg(rgb(SELECTED)))
                .hover(|s| s.bg(rgb(HOVER)))
                .child(icon("\u{eda2}", ACCENT))
                .child(div().flex_1().min_w_0().truncate().child(format!("{}:  {}", d.letter, d.label)))
                .child(div().w(px(60.0)).child(meter(percent(used, d.total), ACCENT)))
                .child(
                    div()
                        .flex_none()
                        .w(px(90.0))
                        .text_align(TextAlign::Right)
                        .text_color(rgb(MUTED))
                        .child(format!("{} free", bytes(d.free))),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.drive = i;
                    this.drive_menu = false;
                    this.scan_drive(cx);
                }))
        }));
        let list = list.on_mouse_down_out(cx.listener(|this, e: &MouseDownEvent, _, cx| {
            // The drive button closes its own menu.
            if this.drive_button.get().contains(&e.position) {
                return;
            }
            this.drive_menu = false;
            cx.notify();
        }));
        Some(deferred(anchored().position(point(px(12.0), px(74.0))).child(list)).with_priority(1))
    }

    fn context_menu(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let (at, node) = self.menu?;
        let item = |id: &'static str, label: &'static str, act: fn(&mut Mftree, Node, &mut Context<Mftree>)| {
            div().id(id).flex().items_center().h(px(26.0)).px_2().rounded_md().hover(|s| s.bg(rgb(HOVER))).child(label).on_click(
                cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.menu = None;
                    act(this, node, cx);
                    cx.notify();
                }),
            )
        };
        let menu = self
            .popup()
            .w(px(200.0))
            .child(item("explorer", "Show in Explorer", |t, n, _| t.show_in_explorer(n)))
            .child(item("copy", "Copy path", |t, n, cx| t.copy_path(n, cx)))
            .child(item("system", "Windows menu…", |t, n, cx| t.system_menu(n, cx)))
            .child(item("csv", "Export to CSV", |t, n, cx| t.export(n, cx)))
            .child(item("zoom", "Focus treemap here", |t, n, _| t.zoom_map(n)))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.menu = None;
                cx.notify();
            }));
        Some(deferred(anchored().position(at).snap_to_window().child(menu)).with_priority(1))
    }
}
