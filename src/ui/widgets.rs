use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, Bounds, Context, Div, FontWeight, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Role, ScrollHandle, SharedString, Stateful, Toggled, Window, canvas, deferred, div, fill, point, prelude::*, px,
    size, svg,
};

use super::shell::Shell;
use super::theme::{CONTROL, GAP, Palette, RADIUS};

#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    Plain,
    Primary,
    Danger,
}

#[derive(Clone, Copy)]
pub enum Tone {
    Info,
    Good,
    Warn,
    Bad,
}

impl Tone {
    /**
     * The background colour of this tone.
     */
    fn back(self, p: Palette) -> gpui::Hsla {
        match self {
            Self::Info => p.soft,
            Self::Good => p.good_back,
            Self::Warn => p.warn_back,
            Self::Bad => p.bad_back,
        }
    }
}

/**
 * A one-colour icon, `side` pixels wide and high.
 */
pub fn icon(shape: &'static str, side: f32) -> gpui::Svg {
    svg().data(shape.as_bytes()).size(px(side)).flex_none()
}

/**
 * What a button shows: a text, or an icon and a text.
 */
pub struct Caption {
    shape: Option<&'static str>,
    text: SharedString,
}

impl From<&'static str> for Caption {
    /**
     * A text without an icon.
     */
    fn from(text: &'static str) -> Self {
        Self { shape: None, text: text.into() }
    }
}

/**
 * A button text with an icon before it.
 */
pub fn with_icon(shape: &'static str, text: impl Into<SharedString>) -> Caption {
    Caption { shape: Some(shape), text: text.into() }
}

/**
 * Background, text and border colour of a button. When off, every kind has the same gray so that it stays readable.
 */
fn button_colors(look: Look, enabled: bool, p: Palette) -> (gpui::Hsla, gpui::Hsla, gpui::Hsla) {
    match look {
        _ if !enabled => (p.track, p.mute, p.track),
        Look::Plain => (p.card, p.ink, p.line),
        Look::Primary => (p.accent, p.on_accent, p.accent),
        Look::Danger => (p.bad, p.on_bad, p.bad),
    }
}

/**
 * A push button.
 */
pub fn button(
    id: impl Into<SharedString>,
    caption: impl Into<Caption>,
    look: Look,
    enabled: bool,
    p: Palette,
    cx: &mut Context<Shell>,
    click: impl Fn(&mut Shell, &mut Window, &mut Context<Shell>) + 'static,
) -> Stateful<Div> {
    let Caption { shape, text } = caption.into();
    let ink = button_colors(look, enabled, p).1;
    let content = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .children(shape.map(|shape| icon(shape, 16.).text_color(ink)))
        .child(text.clone());
    press(id, text, any(content), look, enabled, p, cx, click).px(px(12.))
}

/**
 * A square button with an icon. Its label shows as a tooltip and is read by screen readers.
 */
#[allow(clippy::too_many_arguments)]
pub fn icon_button(
    id: impl Into<SharedString>,
    label: &'static str,
    shape: &'static str,
    ink: gpui::Hsla,
    enabled: bool,
    p: Palette,
    cx: &mut Context<Shell>,
    click: impl Fn(&mut Shell, &mut Window, &mut Context<Shell>) + 'static,
) -> Stateful<Div> {
    let content = any(icon(shape, 16.).text_color(if enabled { ink } else { p.mute }));
    press(id, label.into(), content, Look::Plain, enabled, p, cx, click)
        .w(CONTROL)
        .tooltip(move |_, cx| cx.new(|_| Tip(label)).into())
}

/**
 * The name of an icon button, shown while the mouse rests on it.
 */
pub struct Tip(pub &'static str);

impl Render for Tip {
    /**
     * Draw the name in a small box.
     */
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(window);
        div()
            .px(px(8.))
            .py(px(3.))
            .rounded(RADIUS)
            .bg(p.ink)
            .text_color(p.back)
            .font_family("Segoe UI")
            .text_size(px(12.))
            .child(self.0)
    }
}

/**
 * The shared base of a button with text and one with an icon.
 */
#[allow(clippy::too_many_arguments)]
fn press(
    id: impl Into<SharedString>,
    label: SharedString,
    content: AnyElement,
    look: Look,
    enabled: bool,
    p: Palette,
    cx: &mut Context<Shell>,
    click: impl Fn(&mut Shell, &mut Window, &mut Context<Shell>) + 'static,
) -> Stateful<Div> {
    let id = id.into();
    let (back, ink, edge) = button_colors(look, enabled, p);
    let hover = if look == Look::Plain { p.track } else { back.opacity(0.88) };
    div()
        .id(id.clone())
        .debug_selector(move || id.to_string())
        .role(Role::Button)
        .aria_label(label)
        .h(CONTROL)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .border_1()
        .border_color(edge)
        .rounded(RADIUS)
        .bg(back)
        .text_color(ink)
        .whitespace_nowrap()
        .when(look != Look::Plain, |this| this.font_weight(FontWeight::SEMIBOLD))
        .child(content)
        .map(|this| {
            if enabled {
                this.tab_index(0)
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .focus_visible(move |style| style.border_color(p.ink))
                    .on_click(cx.listener(move |shell, _, window, cx| click(shell, window, cx)))
            } else {
                this.cursor_not_allowed()
            }
        })
}

/**
 * An on/off switch with its label.
 */
pub fn toggle(
    id: &'static str,
    label: &'static str,
    hint: &'static str,
    on: bool,
    p: Palette,
    cx: &mut Context<Shell>,
    change: impl Fn(&mut Shell, bool, &mut Context<Shell>) + 'static,
) -> Stateful<Div> {
    let knob = div().size(px(12.)).rounded_full().bg(if on { p.on_accent } else { p.edge });
    let track = div()
        .w(px(40.))
        .h(px(20.))
        .flex()
        .flex_none()
        .items_center()
        .px(px(3.))
        .rounded(px(10.))
        .border_1()
        .border_color(if on { p.accent } else { p.edge })
        .when(on, |this| this.bg(p.accent).justify_end())
        .child(knob);
    choice(id, label, hint, on, p, cx, track, Role::Switch, change)
}

/**
 * A tick box, used only to accept something in a dialog.
 */
pub fn tick(
    id: &'static str,
    label: impl Into<SharedString>,
    on: bool,
    p: Palette,
    cx: &mut Context<Shell>,
    change: impl Fn(&mut Shell, bool, &mut Context<Shell>) + 'static,
) -> Stateful<Div> {
    let mark = div()
        .size(px(20.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(RADIUS)
        .border_1()
        .border_color(if on { p.accent } else { p.edge })
        .when(on, |this| this.bg(p.accent).text_color(p.on_accent).child("\u{2713}"));
    choice(id, label, "", on, p, cx, mark, Role::CheckBox, change)
}

/**
 * The shared base of a check box and a switch.
 */
#[allow(clippy::too_many_arguments)]
fn choice(
    id: &'static str,
    label: impl Into<SharedString>,
    hint: &'static str,
    on: bool,
    p: Palette,
    cx: &mut Context<Shell>,
    mark: Div,
    role: Role,
    change: impl Fn(&mut Shell, bool, &mut Context<Shell>) + 'static,
) -> Stateful<Div> {
    let label = label.into();
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .role(role)
        .aria_label(label.clone())
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .tab_index(0)
        .flex()
        .gap(px(10.))
        .cursor_pointer()
        .rounded(RADIUS)
        .focus_visible(move |style| style.bg(p.track))
        .child(mark)
        .child(div().min_w_0().flex_1().child(label).when(!hint.is_empty(), |this| this.child(small(hint, p))))
        .on_click(cx.listener(move |shell, _, _, cx| {
            change(shell, !on, cx);
            cx.notify();
        }))
}

/**
 * A row of buttons of which one is chosen.
 */
pub fn segments<T: Copy + PartialEq + 'static>(
    id: &'static str,
    options: &[(T, &'static str)],
    current: T,
    p: Palette,
    cx: &mut Context<Shell>,
    pick: impl Fn(&mut Shell, T, &mut Context<Shell>) + Clone + 'static,
) -> Div {
    let mut row = div().flex().flex_wrap().gap(px(3.)).p(px(2.)).bg(p.track).rounded(RADIUS);
    for (index, (value, label)) in options.iter().copied().enumerate() {
        let (on, pick) = (value == current, pick.clone());
        row = row.child(
            div()
                .id((id, index))
                .debug_selector(move || format!("{id}-{index}"))
                .role(Role::RadioButton)
                .aria_label(label)
                .aria_selected(on)
                .tab_index(0)
                .h(px(28.))
                .px(px(12.))
                .flex()
                .items_center()
                .rounded(px(3.))
                .cursor_pointer()
                .border_1()
                .border_color(gpui::transparent_black())
                .focus_visible(move |style| style.border_color(p.ink))
                .text_color(if on { p.accent } else { p.mute })
                .when(on, |this| this.bg(p.card).font_weight(FontWeight::SEMIBOLD))
                .when(!on, |this| this.hover(move |style| style.text_color(p.ink)))
                .child(label)
                .on_click(cx.listener(move |shell, _, _, cx| {
                    pick(shell, value, cx);
                    cx.notify();
                })),
        );
    }
    div().flex().child(row)
}

/**
 * A drop-down list. Only one can be open at a time.
 */
#[allow(clippy::too_many_arguments)]
pub fn select(
    id: &'static str,
    label: &'static str,
    options: impl IntoIterator<Item = impl Into<SharedString>>,
    current: usize,
    open: bool,
    p: Palette,
    cx: &mut Context<Shell>,
    pick: impl Fn(&mut Shell, usize, &mut Context<Shell>) + Clone + 'static,
) -> Div {
    let options: Vec<SharedString> = options.into_iter().map(Into::into).collect();
    let chosen = options[current].clone();
    let list = open.then(|| {
        let mut list = div()
            .id(SharedString::from(format!("{id}-list")))
            .max_h(px(180.))
            .overflow_y_scroll()
            .absolute()
            .top(px(34.))
            .left_0()
            .w_full()
            .p(px(4.))
            .occlude()
            .bg(p.card)
            .border_1()
            .border_color(p.edge)
            .rounded(RADIUS)
            .shadow_md()
            .on_mouse_down_out(cx.listener(|shell, _, _, cx| {
                shell.menu = None;
                cx.notify();
            }));
        for (index, option) in options.into_iter().enumerate() {
            let pick = pick.clone();
            list = list.child(
                div()
                    .id((id, index))
                    .debug_selector(move || format!("{id}-{index}"))
                    .role(Role::ListBoxOption)
                    .aria_label(option.clone())
                    .aria_selected(index == current)
                    .tab_index(0)
                    .h(px(28.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .rounded(px(3.))
                    .cursor_pointer()
                    .when(index == current, |this| this.bg(p.soft).text_color(p.accent))
                    .hover(move |style| style.bg(p.track))
                    .focus_visible(move |style| style.bg(p.track))
                    .child(div().min_w_0().truncate().child(option))
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        shell.menu = None;
                        pick(shell, index, cx);
                        cx.notify();
                    })),
            );
        }
        deferred(list).with_priority(1)
    });
    labelled(
        label,
        div()
            .relative()
            .child(
                div()
                    .id(id)
                    .debug_selector(move || id.to_string())
                    .role(Role::ComboBox)
                    .aria_label(label)
                    .aria_value(chosen.clone())
                    .aria_expanded(open)
                    .tab_index(0)
                    .h(CONTROL)
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .border_1()
                    .border_color(p.edge)
                    .rounded(RADIUS)
                    .bg(p.field)
                    .cursor_pointer()
                    .focus_visible(move |style| style.border_color(p.accent))
                    .child(div().min_w_0().truncate().child(chosen))
                    .child(icon(CHEVRON, 14.).text_color(p.mute))
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        shell.menu = (!open).then_some(id);
                        cx.notify();
                    })),
            )
            .children(list),
    )
}

/**
 * A control with its label above it.
 */
pub fn labelled(label: impl Into<SharedString>, control: impl IntoElement) -> Div {
    div().min_w_0().flex().flex_col().gap(px(4.)).child(div().text_size(px(13.)).child(label.into())).child(control)
}

/**
 * A bordered box that groups related content.
 */
pub fn card(p: Palette) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(GAP)
        .px(px(16.))
        .py(px(14.))
        .bg(p.card)
        .border_1()
        .border_color(p.line)
        .rounded(RADIUS)
}

/**
 * A group heading inside a card. It gets 18px above, except as the first one.
 */
pub fn group(label: &'static str, first: bool) -> Div {
    div().font_weight(FontWeight::SEMIBOLD).when(!first, |this| this.mt(px(6.))).child(label)
}

/**
 * Small, muted text.
 */
pub fn small(text: impl Into<SharedString>, p: Palette) -> Div {
    div().text_size(px(12.)).text_color(p.mute).child(text.into())
}

/**
 * A short status word on a coloured background.
 */
pub fn tag(text: impl Into<SharedString>, tone: Tone, p: Palette) -> Div {
    let ink = match tone {
        Tone::Good => p.good,
        Tone::Bad => p.bad,
        _ => p.ink,
    };
    let back = if matches!(tone, Tone::Info) { p.track } else { tone.back(p) };
    div()
        .flex_none()
        .px(px(8.))
        .py(px(1.))
        .rounded(RADIUS)
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .bg(back)
        .text_color(ink)
        .child(text.into())
}

/**
 * A coloured box for a message.
 */
pub fn note(tone: Tone, p: Palette) -> Div {
    div().w_full().flex().flex_col().gap(px(4.)).px(px(12.)).py(px(8.)).rounded(RADIUS).bg(tone.back(p))
}

/**
 * Rows of a name and its value.
 */
pub fn facts(rows: Vec<(&'static str, String)>, p: Palette) -> Div {
    let mut list = div().flex().flex_col().gap(px(4.)).text_size(px(13.));
    for (name, value) in rows {
        list = list.child(
            div()
                .flex()
                .gap(GAP)
                .child(div().w(px(96.)).flex_none().text_color(p.mute).child(name))
                .child(div().flex_1().min_w_0().child(value)),
        );
    }
    list
}

/**
 * A thin bar filled to `part`, from 0 to 1.
 */
pub fn progress(part: f32, color: gpui::Hsla, p: Palette) -> Div {
    div()
        .w_full()
        .h(px(4.))
        .flex_none()
        .rounded(px(2.))
        .bg(p.track)
        .child(div().h_full().w(gpui::relative(part.clamp(0., 1.))).rounded(px(2.)).bg(color))
}

/**
 * What the round mark of a step shows. Drawn as shapes, because text symbols
 * differ in size between fonts and do not sit in the middle.
 */
#[derive(Clone, Copy)]
pub enum Mark {
    Empty,
    Dot,
    Dash,
    Check,
    Alert,
    Cross,
}

/**
 * One step of a plan or a run: a round mark, the name and what is known of it.
 */
pub fn step_row(
    mark: Mark,
    mark_colors: (gpui::Hsla, gpui::Hsla),
    ink: gpui::Hsla,
    name: &'static str,
    detail: Option<String>,
    time: Option<String>,
    p: Palette,
) -> Div {
    let shape = match mark {
        Mark::Empty => None,
        Mark::Dot => Some(any(div().size(px(6.)).rounded_full().bg(mark_colors.1))),
        Mark::Dash => Some(any(div().w(px(8.)).h(px(2.)).rounded(px(1.)).bg(mark_colors.1))),
        Mark::Check => Some(any(icon(CHECK, 12.).text_color(mark_colors.1))),
        Mark::Alert => Some(any(icon(ALERT, 12.).text_color(mark_colors.1))),
        Mark::Cross => Some(any(icon(CROSS, 12.).text_color(mark_colors.1))),
    };
    div()
        .flex()
        .gap(px(10.))
        .py(px(3.))
        .text_size(px(13.))
        .text_color(ink)
        .child(
            div()
                .size(px(18.))
                .mt(px(1.))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(mark_colors.0)
                .children(shape),
        )
        .child(div().flex_1().min_w_0().child(name).children(detail.map(|text| small(text, p).text_color(ink))))
        .children(time.map(|text| small(text, p)))
}

/**
 * A scroll position with a visible, draggable scroll bar.
 */
#[derive(Clone, Default)]
pub struct Scroller {
    pub handle: ScrollHandle,
    grabbed: Rc<Cell<Option<Pixels>>>,
}

impl Scroller {
    /**
     * Show `content` in the remaining height. `bar` moves the scroll bar sideways.
     */
    pub fn view(&self, id: &'static str, content: impl IntoElement, bar: Pixels, p: Palette) -> Div {
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(div().id(id).size_full().overflow_y_scroll().track_scroll(&self.handle).child(content))
            .child(self.bar(bar, p))
    }

    /**
     * Show `content` as high as it is, up to `limit`. The scroll bar lies at the right edge.
     */
    pub fn view_up_to(&self, limit: Pixels, id: &'static str, content: impl IntoElement, p: Palette) -> Div {
        let content = div().pr(px(14.)).child(content);
        div()
            .relative()
            .child(div().id(id).max_h(limit).overflow_y_scroll().track_scroll(&self.handle).child(content))
            .child(self.bar(px(0.), p))
    }

    /**
     * The scroll bar along the right side of the content.
     */
    fn bar(&self, right: Pixels, p: Palette) -> impl IntoElement {
        let this = self.clone();
        canvas(|_, _, _| (), move |area, (), window, _| this.paint(area, p, window))
            .absolute()
            .top_0()
            .bottom_0()
            .right(right)
            .w(px(8.))
    }

    /**
     * The thumb inside the scroll bar, or nothing when all content fits.
     */
    fn thumb(&self, area: Bounds<Pixels>) -> Option<Bounds<Pixels>> {
        let hidden = self.handle.max_offset().y;
        if hidden <= px(1.) {
            return None;
        }
        let height = (area.size.height * (area.size.height / (area.size.height + hidden))).max(px(24.));
        let top = (area.size.height - height) * (-self.handle.offset().y / hidden);
        Some(Bounds::new(area.origin + point(px(1.), top), size(px(6.), height)))
    }

    /**
     * Draw the scroll bar and let the mouse drag it.
     */
    fn paint(&self, area: Bounds<Pixels>, p: Palette, window: &mut Window) {
        let Some(thumb) = self.thumb(area) else { return };
        window.paint_quad(fill(thumb, p.edge.opacity(0.6)).corner_radii(px(3.)));
        let this = self.clone();
        window.on_mouse_event(move |event: &MouseDownEvent, phase, _, cx| {
            if phase.bubble() && event.button == MouseButton::Left && area.contains(&event.position) {
                let inside = event.position.y - thumb.top();
                let on_thumb = inside >= px(0.) && inside <= thumb.size.height;
                this.grabbed.set(Some(if on_thumb { inside } else { thumb.size.height / 2. }));
                cx.stop_propagation();
            }
        });
        let this = self.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, _, window, _| {
            if let Some(grab) = this.grabbed.get() {
                let room = area.size.height - thumb.size.height;
                let part = ((event.position.y - grab - area.top()) / room).clamp(0., 1.);
                let mut offset = this.handle.offset();
                offset.y = -this.handle.max_offset().y * part;
                this.handle.set_offset(offset);
                window.refresh();
            }
        });
        let this = self.clone();
        window.on_mouse_event(move |_: &MouseUpEvent, _, _, _| this.grabbed.set(None));
    }
}

/**
 * Shorthand that turns any element into an `AnyElement`.
 */
pub fn any(element: impl IntoElement) -> AnyElement {
    element.into_any_element()
}

macro_rules! shape {
    ($paths:literal) => {
        concat!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">"##,
            $paths,
            "</svg>"
        )
    };
}

pub const DATABASE: &str = shape!(
    r#"<ellipse cx="12" cy="6" rx="7" ry="3"/><path d="M5 6v12c0 1.7 3.1 3 7 3s7-1.3 7-3V6M5 12c0 1.7 3.1 3 7 3s7-1.3 7-3"/>"#
);
pub const IMPORT: &str = shape!(r#"<path d="M12 3v11m-4-4 4 4 4-4M4 16v4h16v-4"/>"#);
pub const EXPORT: &str = shape!(r#"<path d="M12 14V3M8 7l4-4 4 4M4 16v4h16v-4"/>"#);
pub const PLUG: &str = shape!(r#"<path d="M9 3v5m6-5v5M6 8h12v3a6 6 0 0 1-12 0zM12 17v4"/>"#);
pub const SCRIPT: &str = shape!(r#"<path d="m8 8-4 4 4 4m8-8 4 4-4 4M13.5 5l-3 14"/>"#);
pub const CHEVRON: &str = shape!(r#"<path d="m6 9 6 6 6-6"/>"#);
pub const UP: &str = shape!(r#"<path d="M12 19V5m-6 6 6-6 6 6"/>"#);
pub const DOWN: &str = shape!(r#"<path d="M12 5v14m-6-6 6 6 6-6"/>"#);
pub const POWER: &str = shape!(r#"<path d="M12 3v8M6.8 6.8a7.5 7.5 0 1 0 10.4 0"/>"#);
pub const PENCIL: &str = shape!(r#"<path d="M4 20l1-4.5L16.5 4 20 7.5 8.5 19zM14 6.5l3.5 3.5"/>"#);
pub const TRASH: &str = shape!(r#"<path d="M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 11v5m4-5v5"/>"#);
pub const SAVE: &str = shape!(r#"<path d="M5 4h11l4 4v12H4V5a1 1 0 0 1 1-1zM8 4v5h7V4M8 20v-6h8v6"/>"#);
pub const FOLDER: &str = shape!(r#"<path d="M3 19V6a1 1 0 0 1 1-1h5l2 3h9a1 1 0 0 1 1 1v10z"/>"#);
pub const RESET: &str = shape!(r#"<path d="M4 4v5h5M4.6 9a8 8 0 1 1-.6 4"/>"#);
pub const COG: &str = shape!(
    r#"<circle cx="12" cy="12" r="3"/><path d="M10.4 3h3.2l.5 2.6 1.9 1.1 2.5-.9 1.6 2.8-2 1.7v2.4l2 1.7-1.6 2.8-2.5-.9-1.9 1.1-.5 2.6h-3.2l-.5-2.6L8 16.3l-2.5.9-1.6-2.8 2-1.7v-2.4l-2-1.7 1.6-2.8 2.5.9 1.9-1.1z"/>"#
);
pub const PLAY: &str = shape!(r#"<path d="M7 4.5v15l12-7.5z"/>"#);
pub const STOP: &str = shape!(r#"<path d="M6 6h12v12H6z"/>"#);
pub const PLUS: &str = shape!(r#"<path d="M12 5v14M5 12h14"/>"#);
pub const LESS: &str = shape!(r#"<path d="m6 15 6-6 6 6"/>"#);
pub const CHECK: &str = shape!(r#"<path stroke-width="3" d="m5 12.5 4.5 4.5L19 7.5"/>"#);
const ALERT: &str = shape!(r#"<path stroke-width="3.5" d="M12 4v9.5M12 19.5v.1"/>"#);
const CROSS: &str = shape!(r#"<path stroke-width="3" d="m6 6 12 12M18 6 6 18"/>"#);
