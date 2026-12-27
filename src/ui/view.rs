//! The window around the lists and the treemap: bars, menus and text boxes.
use super::{Drag, Field, Mftree, Running, STATUS_BAR, browser::Tab, theme::*};
use gpui::{
    AppContext, ClickEvent, Context, CursorStyle, Div, FontWeight, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    MouseUpEvent, ParentElement, Render, SharedString, Stateful, StatefulInteractiveElement, Styled, TextAlign, Window,
    WindowControlArea, anchored, deferred, div, prelude::FluentBuilder, px, relative, rgb,
};
use mftree::{
    Method,
    fmt::{bytes, count, percent},
    tree::{Node, ROOT},
};
use std::sync::atomic::Ordering::Relaxed;

pub fn icon(glyph: &'static str, color: u32) -> Div {
    div().flex_none().w(px(16.0)).font_family(ICONS).text_size(px(12.0)).text_color(rgb(color)).child(glyph)
}

pub fn button(id: &'static str, label: impl Into<SharedString>) -> Stateful<Div> {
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
pub fn meter(part: f32, color: u32) -> Div {
    div()
        .h(px(6.0))
        .w_full()
        .rounded_full()
        .bg(rgb(BORDER_SOFT))
        .child(div().h_full().rounded_full().bg(rgb(color)).w(relative(part.clamp(0.0, 1.0))))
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
            .font_family(FONT)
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
            .font_family(FONT)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_move(cx.listener(Self::mouse_move))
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
            .child(self.lists(cx))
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
                    .children(self.loaded.as_ref().map(|l| {
                        div().max_w(px(500.0)).truncate().text_color(rgb(MUTED)).child(l.browser.tree.name(ROOT).to_string())
                    })),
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
            // The icon sits a little high in its font.
            .pt(px(2.0))
            .rounded_md()
            .font_family(ICONS)
            .text_size(px(14.0))
            .text_color(rgb(if admin { GREEN } else { YELLOW }))
            .child(SHIELD)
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
        let filtered = self.loaded.as_ref().is_some_and(|l| l.is_filtered());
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
                    .w(px(190.0))
                    .child(icon(DRIVE, ACCENT))
                    .child(div().flex_1().min_w_0().truncate().child(label))
                    .child(icon(ARROW_DOWN, FAINT))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.refresh_drives();
                        this.drive_menu = true;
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
                button("filter", if filtered { "Filtered" } else { "Filter" })
                    .when(filtered, |d| d.border_color(rgb(ACCENT)).text_color(rgb(ACCENT)))
                    .when(self.filter_bar, |d| d.bg(rgb(SELECTED)))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.filter_bar = !this.filter_bar;
                        let next = if this.filter_bar { &this.inputs[Field::Include as usize].focus } else { &this.focus };
                        window.focus(next, cx);
                        cx.notify();
                    })),
            )
            .when(self.loaded.is_some(), |d| {
                d.child(button("export", "Export CSV").on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.export(ROOT, cx))))
            })
            .child(div().flex_1())
            .children(drive.map(|d| {
                let part = percent(d.used(), d.total);
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_4()
                    .child(stat("Total", bytes(d.total)))
                    .child(stat("Used", bytes(d.used())))
                    .child(stat("Free", bytes(d.free)))
                    .child(div().w(px(120.0)).child(meter(part, if part > 0.9 { RED } else { ACCENT })))
            }))
    }

    fn tabs(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let tab = |id: &'static str, name: &'static str, tab: Tab| {
            let on = self.loaded.as_ref().map_or(Tab::Tree, |l| l.browser.tab) == tab;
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
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.browse(cx, |b| b.show(tab))))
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
        let input = &self.inputs[field as usize];
        let typing = input.focus.is_focused(window);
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
            .border_color(rgb(match (input.error.is_some(), typing) {
                (true, _) => RED,
                (_, true) => ACCENT,
                _ => BORDER,
            }))
            .bg(rgb(EDITOR))
            .cursor(CursorStyle::IBeam)
            .when(field == Field::Search, |d| d.child(icon(SEARCH, FAINT)))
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
                d.child(icon(CLEAR, MUTED).id(("clear", field as usize)).cursor(CursorStyle::PointingHand).on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.input(field).text.clear();
                        this.edited(field, cx);
                    },
                )))
            })
    }

    fn filter_row(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let label = |t: &'static str| div().flex_none().text_color(rgb(MUTED)).child(t);
        let problem = [Field::Include, Field::Exclude].iter().find_map(|f| self.inputs[*f as usize].error.clone());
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
                        this.apply_filters(cx);
                    }))),
            )
            .child(match problem {
                Some(e) => div().text_size(px(12.0)).text_color(rgb(RED)).child(e),
                None => div().text_size(px(12.0)).text_color(rgb(FAINT)).truncate().child(
                    "space = and   | = or   ! = not   \"exact text\"   \\folder\\   /regex/   >100m   a>1g   >2026/01/31   <today-30   =folder   =file",
                ),
            })
    }

    /// Right-click shows our menu; with Shift, the one from Windows.
    pub fn open_menu(&mut self, node: Node, e: &MouseDownEvent, cx: &mut Context<Self>) {
        let shift = e.modifiers.shift;
        self.browse(cx, |b| {
            if !b.marked.contains(&node) {
                b.select(node);
            }
            b.menu = (!shift).then_some((e.position, node));
        });
        if shift {
            self.system_menu(node, cx);
        }
    }

    fn status_bar(&self) -> Div {
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_3()
            .h(px(STATUS_BAR))
            .px_3()
            .bg(rgb(TITLE_BAR))
            .border_t_1()
            .border_color(rgb(BORDER))
            .text_size(px(12.0))
            .text_color(rgb(MUTED));
        if let Some(r) = &self.running {
            return bar.children(progress(r));
        }
        let note = self
            .note
            .as_ref()
            .map(|n| div().min_w_0().truncate().text_color(rgb(if n.is_error { RED } else { GREEN })).child(n.text.clone()));
        let Some(l) = &self.loaded else { return bar.children(note.or_else(|| Some(div().child("Ready")))) };
        let (b, t) = (&l.browser, &l.browser.tree);
        let current = match (b.hovered, b.marked.len()) {
            (Some(n), _) => format!("{}   {}", t.path(n), bytes(t.size(n))),
            (None, 1) => b.marked.iter().map(|n| format!("{}   {}", t.path(*n), bytes(t.size(*n)))).collect(),
            (None, n) => format!("{} items selected", count(n as u64)),
        };
        let fact = |name: &'static str, value: String| {
            div().flex().flex_none().gap_1().child(name).child(div().text_color(rgb(TEXT)).child(value))
        };
        let took = l.took.as_secs_f32();
        bar.child(fact("Selected Files:", count(b.totals.files)))
            .child(fact("Total Size:", bytes(b.totals.size)))
            .child(fact("Allocated:", bytes(b.totals.alloc)))
            .child(div().flex_1().min_w_0().truncate().child(current))
            .children(note)
            .when(l.method == Method::Folders && l.skipped > 0, |d| {
                let text = format!("{} folders not readable", count(l.skipped as u64));
                d.child(div().flex_none().text_color(rgb(YELLOW)).child(text))
            })
            .child(div().flex_none().child(format!(
                "{} files, {} folders",
                count(t.files(ROOT) as u64),
                count(t.folders(ROOT) as u64)
            )))
            .child(div().flex_none().child(match l.method {
                Method::Mft => format!("{took:.2} s (MFT)"),
                Method::Folders => format!("{took:.2} s (folder scan)"),
            }))
    }

    fn drive_popup(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if !self.drive_menu {
            return None;
        }
        let items = self.drives.iter().enumerate().map(|(i, d)| {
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
                .child(icon(DRIVE, ACCENT))
                .child(div().flex_1().min_w_0().truncate().child(format!("{}:  {}", d.letter, d.label)))
                .child(div().w(px(60.0)).child(meter(percent(d.used(), d.total), ACCENT)))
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
        });
        // Covers the window, so a click anywhere else only closes the menu.
        let behind = div().id("behind").size_full().occlude().on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.drive_menu = false;
            cx.notify();
        }));
        let menu = popup().absolute().left(px(12.0)).top(px(74.0)).w(px(320.0)).children(items);
        Some(deferred(div().absolute().inset_0().child(behind).child(menu)).with_priority(1))
    }

    fn context_menu(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let (at, node) = self.loaded.as_ref()?.browser.menu?;
        let item = |label: &'static str, act: fn(&mut Self, Node, &mut Context<Self>)| {
            div()
                .id(label)
                .flex()
                .items_center()
                .h(px(26.0))
                .px_2()
                .rounded_md()
                .hover(|s| s.bg(rgb(HOVER)))
                .child(label)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.browse(cx, |b| b.menu = None);
                    act(this, node, cx);
                }))
        };
        let menu = popup()
            .w(px(200.0))
            .child(item("Show in Explorer", Self::show_in_explorer))
            .child(item("Copy path", Self::copy_paths))
            .child(item("Windows menu…", Self::system_menu))
            .child(item("Export to CSV", Self::export))
            .child(item("Focus treemap here", |this, n, cx| this.browse(cx, |b| b.zoom_map(n))))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.browse(cx, |b| b.menu = None)));
        Some(deferred(anchored().position(at).snap_to_window().child(menu)).with_priority(1))
    }
}

fn popup() -> Div {
    div().occlude().flex().flex_col().p_1().rounded_lg().border_1().border_color(rgb(BORDER)).bg(rgb(PANEL)).shadow_lg()
}

fn progress(r: &Running) -> [Div; 3] {
    let (done, total) = (r.progress.done.load(Relaxed), r.progress.total.load(Relaxed));
    let (text, part) = if total > 0 {
        (format!("Scanning {}  {} of {}", r.path, bytes(done), bytes(total)), Some(percent(done, total)))
    } else {
        (format!("Scanning {}  {} items", r.path, count(done)), None)
    };
    [
        div().flex_none().text_color(rgb(TEXT)).child(text),
        div().children(part.map(|p| div().w(px(180.0)).child(meter(p, ACCENT)))),
        div().child(format!("{:.1} s", r.since.elapsed().as_secs_f32())),
    ]
}
