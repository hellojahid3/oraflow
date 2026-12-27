use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, Context, ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle,
    Focusable, KeyBinding, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Role, ScrollEvent,
    ShapedLine, SharedString, TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window, actions, canvas, div, fill,
    point, prelude::*, px, size,
};
use unicode_segmentation::UnicodeSegmentation;
use zeroize::Zeroizing;

use super::theme::{CONTROL, MONO, Palette, RADIUS};

const LINE: Pixels = px(20.);
const BULLET: &str = "\u{2022}";

actions!(
    text_field,
    [
        CharLeft,
        CharRight,
        WordLeft,
        WordRight,
        LineUp,
        LineDown,
        LineStart,
        LineEnd,
        PickLeft,
        PickRight,
        PickWordLeft,
        PickWordRight,
        PickUp,
        PickDown,
        PickStart,
        PickEnd,
        PickAll,
        EraseBack,
        EraseNext,
        EraseWord,
        NewLine,
        CopyText,
        CutText,
        PasteText
    ]
);

/**
 * The keyboard shortcuts inside a text box.
 */
pub fn key_bindings() -> Vec<KeyBinding> {
    let any = Some("TextField");
    let many = Some("TextField && lines");
    vec![
        KeyBinding::new("left", CharLeft, any),
        KeyBinding::new("right", CharRight, any),
        KeyBinding::new("ctrl-left", WordLeft, any),
        KeyBinding::new("ctrl-right", WordRight, any),
        KeyBinding::new("home", LineStart, any),
        KeyBinding::new("end", LineEnd, any),
        KeyBinding::new("shift-left", PickLeft, any),
        KeyBinding::new("shift-right", PickRight, any),
        KeyBinding::new("ctrl-shift-left", PickWordLeft, any),
        KeyBinding::new("ctrl-shift-right", PickWordRight, any),
        KeyBinding::new("shift-home", PickStart, any),
        KeyBinding::new("shift-end", PickEnd, any),
        KeyBinding::new("ctrl-a", PickAll, any),
        KeyBinding::new("backspace", EraseBack, any),
        KeyBinding::new("shift-backspace", EraseBack, any),
        KeyBinding::new("delete", EraseNext, any),
        KeyBinding::new("ctrl-backspace", EraseWord, any),
        KeyBinding::new("ctrl-c", CopyText, any),
        KeyBinding::new("ctrl-x", CutText, any),
        KeyBinding::new("ctrl-v", PasteText, any),
        KeyBinding::new("up", LineUp, many),
        KeyBinding::new("down", LineDown, many),
        KeyBinding::new("shift-up", PickUp, many),
        KeyBinding::new("shift-down", PickDown, many),
        KeyBinding::new("enter", NewLine, many),
    ]
}

/**
 * Sent when the user changes the text.
 */
pub struct Edited;

pub struct TextField {
    focus: FocusHandle,
    label: SharedString,
    placeholder: SharedString,
    masked: bool,
    lines: bool,
    text: Zeroizing<String>,
    /**
     * The fixed end and the moving end of the selection.
     */
    anchor: usize,
    caret: usize,
    composing: Option<Range<usize>>,
    scroll: Point<Pixels>,
    /**
     * Bring the caret into view at the next paint.
     */
    follow: bool,
    dragging: bool,
    shaped: Vec<ShapedLine>,
    area: Bounds<Pixels>,
}

impl EventEmitter<Edited> for TextField {}

impl Focusable for TextField {
    /**
     * The keyboard focus of this box.
     */
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TextField {
    /**
     * A box for one line of text. `label` is read by screen readers.
     */
    pub fn new(label: &str, placeholder: &str, cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle().tab_index(0).tab_stop(true),
            label: label.to_string().into(),
            placeholder: placeholder.to_string().into(),
            masked: false,
            lines: false,
            text: Zeroizing::default(),
            anchor: 0,
            caret: 0,
            composing: None,
            scroll: Point::default(),
            follow: false,
            dragging: false,
            shaped: Vec::new(),
            area: Bounds::default(),
        }
    }

    /**
     * Show bullets instead of the text and never copy it.
     */
    pub fn masked(mut self) -> Self {
        self.masked = true;
        self
    }

    /**
     * Allow more than one line.
     */
    pub fn lines(mut self) -> Self {
        self.lines = true;
        self
    }

    /**
     * The text as typed.
     */
    pub fn text(&self) -> &str {
        &self.text
    }

    /**
     * Replace the text from code. This does not send `Edited`.
     */
    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.text = Zeroizing::new(text.to_string());
        self.anchor = text.len();
        self.caret = text.len();
        self.composing = None;
        self.follow = true;
        cx.notify();
    }

    /**
     * Change the hint shown while the box is empty.
     */
    pub fn set_placeholder(&mut self, text: &str, cx: &mut Context<Self>) {
        self.placeholder = text.to_string().into();
        cx.notify();
    }

    /**
     * The selected bytes, empty when nothing is selected.
     */
    fn selected(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    /**
     * Put `new` in place of `range`, keeping the caret after it.
     */
    fn replace(&mut self, range: Range<usize>, new: &str, cx: &mut Context<Self>) {
        let new = new.replace("\r\n", "\n");
        let new = if self.lines { new } else { new.trim_end_matches('\n').replace('\n', " ") };
        let mut text = Zeroizing::new(String::with_capacity(self.text.len() + new.len()));
        text.push_str(&self.text[..range.start]);
        text.push_str(&new);
        text.push_str(&self.text[range.end..]);
        self.text = text;
        self.caret = range.start + new.len();
        self.anchor = self.caret;
        self.follow = true;
        cx.emit(Edited);
        cx.notify();
    }

    /**
     * Move the caret, and the other end of the selection unless `keep_anchor` is set.
     */
    fn move_caret(&mut self, to: usize, keep_anchor: bool, cx: &mut Context<Self>) {
        self.caret = to;
        if !keep_anchor {
            self.anchor = to;
        }
        self.follow = true;
        cx.notify();
    }

    /**
     * The start of the character before `at`.
     */
    fn left_of(&self, at: usize) -> usize {
        self.text[..at].grapheme_indices(true).next_back().map_or(0, |(index, _)| index)
    }

    /**
     * The end of the character after `at`.
     */
    fn right_of(&self, at: usize) -> usize {
        self.text[at..].graphemes(true).next().map_or(at, |next| at + next.len())
    }

    /**
     * The start of the word before `at`. A masked box does not reveal its words.
     */
    fn word_left(&self, at: usize) -> usize {
        if self.masked {
            return 0;
        }
        let words = self.text[..at].split_word_bound_indices();
        words.rev().find(|(_, word)| !word.trim().is_empty()).map_or(0, |(index, _)| index)
    }

    /**
     * The start of the word after `at`. A masked box does not reveal its words.
     */
    fn word_right(&self, at: usize) -> usize {
        if self.masked {
            return self.text.len();
        }
        let mut words = self.text[at..].split_word_bound_indices().skip(1);
        words.find(|(_, word)| !word.trim().is_empty()).map_or(self.text.len(), |(index, _)| at + index)
    }

    /**
     * The start of the line that holds `at`.
     */
    fn line_start(&self, at: usize) -> usize {
        self.text[..at].rfind('\n').map_or(0, |index| index + 1)
    }

    /**
     * The end of the line that holds `at`.
     */
    fn line_end(&self, at: usize) -> usize {
        self.text[at..].find('\n').map_or(self.text.len(), |index| at + index)
    }

    /**
     * Where a byte offset is drawn, from the top left of the text.
     */
    fn place(&self, at: usize) -> Point<Pixels> {
        let start = self.line_start(at);
        let row = self.text[..start].matches('\n').count();
        let before = &self.text[start..at];
        let index = if self.masked { before.chars().count() * BULLET.len() } else { before.len() };
        point(self.shaped.get(row).map_or(px(0.), |line| line.x_for_index(index)), LINE * row as f32)
    }

    /**
     * The byte offset drawn closest to a place in the text.
     */
    fn offset_at(&self, place: Point<Pixels>) -> usize {
        if self.text.is_empty() || self.shaped.is_empty() {
            return 0;
        }
        let row = ((place.y / LINE).floor().max(0.) as usize).min(self.shaped.len() - 1);
        let index = self.shaped[row].closest_index_for_x(place.x);
        let start: usize = self.text.split('\n').take(row).map(|line| line.len() + 1).sum();
        let line = &self.text[start.min(self.text.len())..];
        let line = line.split('\n').next().unwrap_or_default();
        let index = if self.masked {
            line.char_indices().nth(index / BULLET.len()).map_or(line.len(), |(at, _)| at)
        } else {
            index.min(line.len())
        };
        start + index
    }

    /**
     * The byte offset under the mouse.
     */
    fn offset_under(&self, mouse: Point<Pixels>) -> usize {
        self.offset_at(mouse - self.area.origin + self.scroll)
    }

    /**
     * Move the caret up or down by rows.
     */
    fn row_step(&mut self, rows: f32, keep_anchor: bool, cx: &mut Context<Self>) {
        let mut place = self.place(self.caret);
        place.y += LINE * rows + LINE / 2.;
        let to = if place.y < px(0.) {
            0
        } else if place.y > LINE * self.shaped.len() as f32 {
            self.text.len()
        } else {
            self.offset_at(place)
        };
        self.move_caret(to, keep_anchor, cx);
    }

    /**
     * Delete the selection, or the text from the caret to `to`.
     */
    fn erase(&mut self, to: usize, cx: &mut Context<Self>) {
        let range = match self.selected() {
            range if range.is_empty() => to.min(self.caret)..to.max(self.caret),
            range => range,
        };
        if !range.is_empty() {
            self.replace(range, "", cx);
        }
    }

    /**
     * Copy the selection. Returns false when nothing may be copied.
     */
    fn copy(&self, cx: &mut Context<Self>) -> bool {
        let range = self.selected();
        let allowed = !self.masked && !range.is_empty();
        if allowed {
            cx.write_to_clipboard(ClipboardItem::new_string(self.text[range].to_string()));
        }
        allowed
    }

    /**
     * Place the caret, select a word on a double click, or everything on a triple click.
     */
    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let at = self.offset_under(event.position);
        match event.click_count {
            1 => {
                self.dragging = true;
                self.move_caret(at, event.modifiers.shift, cx);
            }
            2 if !self.masked => {
                let words = self.text.split_word_bound_indices();
                if let Some((start, word)) = words.take_while(|(start, _)| *start <= at).last() {
                    self.anchor = start;
                    self.move_caret(start + word.len(), true, cx);
                }
            }
            _ => {
                self.anchor = 0;
                self.move_caret(self.text.len(), true, cx);
            }
        }
    }

    /**
     * Scroll a box that has more lines than fit.
     */
    fn wheel(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let hidden = LINE * self.shaped.len() as f32 - self.area.size.height;
        if self.lines && hidden > px(0.) {
            let y = self.scroll.y - event.delta.pixel_delta(LINE).y;
            self.scroll.y = y.clamp(px(0.), hidden);
            cx.stop_propagation();
            cx.notify();
        }
    }

    /**
     * Lay out the text for drawing and keep the caret in view. Text still being composed is underlined.
     */
    fn shape(&mut self, area: Bounds<Pixels>, palette: Palette, window: &mut Window) {
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let empty = self.text.is_empty();
        let mut start = 0;
        self.shaped.clear();
        for line in self.text.split('\n') {
            let shown: SharedString = if empty {
                self.placeholder.clone()
            } else if self.masked {
                BULLET.repeat(line.chars().count()).into()
            } else {
                line.to_string().into()
            };
            let run = |len, underline| TextRun {
                len,
                font: style.font(),
                color: if empty { palette.mute } else { palette.ink },
                background_color: None,
                underline,
                strikethrough: None,
            };
            let mut runs = vec![run(shown.len(), None)];
            if let Some(marked) = self.composing.as_ref().filter(|_| !self.masked && !empty) {
                let from = marked.start.clamp(start, start + line.len()) - start;
                let to = marked.end.clamp(start, start + line.len()) - start;
                let underline = UnderlineStyle { thickness: px(1.), color: None, wavy: false };
                runs = vec![run(from, None), run(to - from, Some(underline)), run(line.len() - to, None)];
                runs.retain(|run| run.len > 0);
            }
            self.shaped.push(window.text_system().shape_line(shown, font_size, &runs, None));
            start += line.len() + 1;
        }
        self.area = area;
        if std::mem::take(&mut self.follow) {
            let caret = self.place(self.caret);
            let keep = |scroll: Pixels, at: Pixels, extent: Pixels, room: Pixels| {
                scroll.min(at).max(at + extent - room).max(px(0.))
            };
            self.scroll.x = keep(self.scroll.x, caret.x, px(2.), area.size.width);
            self.scroll.y = keep(self.scroll.y, caret.y, LINE, area.size.height);
        }
    }

    /**
     * Draw selection, text and caret, and follow the mouse while it drags.
     */
    fn paint(entity: Entity<Self>, area: Bounds<Pixels>, palette: Palette, window: &mut Window, cx: &mut App) {
        let focus = entity.read(cx).focus.clone();
        window.handle_input(&focus, ElementInputHandler::new(area, entity.clone()), cx);
        let (lines, origin, range, caret, empty) = {
            let field = entity.read(cx);
            (
                field.shaped.clone(),
                area.origin - field.scroll,
                field.selected(),
                field.place(field.caret),
                field.text.is_empty(),
            )
        };
        let focused = focus.is_focused(window);
        if focused && !range.is_empty() {
            for bounds in entity.read(cx).selection_boxes(range.clone()) {
                let bounds = Bounds::new(origin + bounds.origin, bounds.size);
                window.paint_quad(fill(bounds, palette.accent.opacity(0.28)));
            }
        }
        for (row, line) in lines.iter().enumerate() {
            let at = origin + point(px(0.), LINE * row as f32);
            let _ = line.paint(at, LINE, TextAlign::Left, None, window, cx);
        }
        if focused && range.is_empty() {
            let caret = if empty { Point::default() } else { caret };
            window.paint_quad(fill(
                Bounds::new(origin + caret + point(px(0.), px(2.)), size(px(1.), LINE - px(4.))),
                palette.ink,
            ));
        }
        if entity.read(cx).dragging {
            let field = entity.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, _, _, cx| {
                field.update(cx, |field, cx| {
                    let to = field.offset_under(event.position);
                    if field.dragging && to != field.caret {
                        field.move_caret(to, true, cx);
                    }
                });
            });
            window.on_mouse_event(move |_: &MouseUpEvent, _, _, cx| {
                entity.update(cx, |field, _| field.dragging = false);
            });
        }
    }

    /**
     * One box for each selected row, from the top left of the text.
     * A selected line break shows as a small box.
     */
    fn selection_boxes(&self, range: Range<usize>) -> Vec<Bounds<Pixels>> {
        let mut boxes = Vec::new();
        let mut from = range.start;
        while from < range.end {
            let to = self.line_end(from).min(range.end);
            let (a, b) = (self.place(from), self.place(to));
            let extra = if to < range.end { px(6.) } else { px(0.) };
            boxes.push(Bounds::new(a, size(b.x - a.x + extra, LINE)));
            from = to + 1;
        }
        boxes
    }

    /**
     * Convert a byte offset to the UTF-16 offset Windows uses.
     */
    fn to_utf16(&self, at: usize) -> usize {
        self.text[..at].encode_utf16().count()
    }

    /**
     * Convert a UTF-16 offset to a byte offset.
     */
    fn byte_at_utf16(&self, at: usize) -> usize {
        let mut units = 0;
        for (index, c) in self.text.char_indices() {
            if units >= at {
                return index;
            }
            units += c.len_utf16();
        }
        self.text.len()
    }

    /**
     * Convert a UTF-16 range to bytes.
     */
    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.byte_at_utf16(range.start)..self.byte_at_utf16(range.end)
    }

    /**
     * Convert a byte range to UTF-16.
     */
    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.to_utf16(range.start)..self.to_utf16(range.end)
    }

    /**
     * The range new input replaces: the one given, the text being composed, or the selection.
     */
    fn input_range(&self, range: Option<Range<usize>>) -> Range<usize> {
        range
            .map(|range| self.range_from_utf16(&range))
            .or_else(|| self.composing.clone())
            .unwrap_or_else(|| self.selected())
    }
}

impl EntityInputHandler for TextField {
    /**
     * Give an input method the text around the caret. A masked box gives nothing.
     */
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        if self.masked {
            return None;
        }
        let range = self.range_from_utf16(&range);
        *adjusted = Some(self.range_to_utf16(&range));
        Some(self.text[range].to_string())
    }

    /**
     * Tell an input method what is selected.
     */
    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: self.range_to_utf16(&self.selected()), reversed: self.caret < self.anchor })
    }

    /**
     * Tell an input method which text is still being composed.
     */
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.composing.as_ref().map(|range| self.range_to_utf16(range))
    }

    /**
     * Accept the text being composed.
     */
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.composing = None;
        cx.notify();
    }

    /**
     * Insert typed text.
     */
    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.input_range(range);
        self.composing = None;
        self.replace(range, text, cx);
    }

    /**
     * Insert text that is still being composed.
     */
    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.input_range(range);
        let start = range.start;
        self.replace(range, text, cx);
        self.composing = (self.caret > start).then_some(start..self.caret);
        if let Some(selected) = selected {
            let base = self.to_utf16(start);
            let picked = self.range_from_utf16(&(base + selected.start..base + selected.end));
            self.anchor = picked.start;
            self.caret = picked.end;
        }
    }

    /**
     * Where an input method may show its window.
     */
    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        area: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let place = self.place(self.byte_at_utf16(range.start));
        Some(Bounds::new(area.origin - self.scroll + place, size(px(1.), LINE)))
    }

    /**
     * The UTF-16 offset under a point.
     */
    fn character_index_for_point(&mut self, at: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.to_utf16(self.offset_under(at)))
    }
}

impl Render for TextField {
    /**
     * Draw the box and connect its keys and mouse.
     */
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::of(window);
        let focused = self.focus.is_focused(window);
        let (before, after) = (cx.entity(), cx.entity());
        div()
            .id("text-field")
            .role(if self.lines { Role::MultilineTextInput } else { Role::TextInput })
            .aria_label(self.label.clone())
            .key_context(if self.lines { "TextField lines" } else { "TextField" })
            .track_focus(&self.focus)
            .w_full()
            .h(if self.lines { px(132.) } else { CONTROL })
            .px(px(10.))
            .py(px(5.))
            .border_1()
            .border_color(if focused { palette.accent } else { palette.edge })
            .rounded(RADIUS)
            .bg(palette.field)
            .cursor_text()
            .when(self.lines, |this| this.font_family(MONO).text_size(px(13.)))
            .when(!self.lines, |this| this.text_size(px(14.)))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_scroll(cx.listener(Self::wheel))
            .on_action(cx.listener(|this, _: &CharLeft, _, cx| {
                let range = this.selected();
                let to = if range.is_empty() { this.left_of(this.caret) } else { range.start };
                this.move_caret(to, false, cx);
            }))
            .on_action(cx.listener(|this, _: &CharRight, _, cx| {
                let range = this.selected();
                let to = if range.is_empty() { this.right_of(this.caret) } else { range.end };
                this.move_caret(to, false, cx);
            }))
            .on_action(cx.listener(|this, _: &WordLeft, _, cx| this.move_caret(this.word_left(this.caret), false, cx)))
            .on_action(
                cx.listener(|this, _: &WordRight, _, cx| this.move_caret(this.word_right(this.caret), false, cx)),
            )
            .on_action(
                cx.listener(|this, _: &LineStart, _, cx| this.move_caret(this.line_start(this.caret), false, cx)),
            )
            .on_action(cx.listener(|this, _: &LineEnd, _, cx| this.move_caret(this.line_end(this.caret), false, cx)))
            .on_action(cx.listener(|this, _: &PickLeft, _, cx| this.move_caret(this.left_of(this.caret), true, cx)))
            .on_action(cx.listener(|this, _: &PickRight, _, cx| this.move_caret(this.right_of(this.caret), true, cx)))
            .on_action(
                cx.listener(|this, _: &PickWordLeft, _, cx| this.move_caret(this.word_left(this.caret), true, cx)),
            )
            .on_action(
                cx.listener(|this, _: &PickWordRight, _, cx| this.move_caret(this.word_right(this.caret), true, cx)),
            )
            .on_action(cx.listener(|this, _: &PickStart, _, cx| this.move_caret(this.line_start(this.caret), true, cx)))
            .on_action(cx.listener(|this, _: &PickEnd, _, cx| this.move_caret(this.line_end(this.caret), true, cx)))
            .on_action(cx.listener(|this, _: &LineUp, _, cx| this.row_step(-1., false, cx)))
            .on_action(cx.listener(|this, _: &LineDown, _, cx| this.row_step(1., false, cx)))
            .on_action(cx.listener(|this, _: &PickUp, _, cx| this.row_step(-1., true, cx)))
            .on_action(cx.listener(|this, _: &PickDown, _, cx| this.row_step(1., true, cx)))
            .on_action(cx.listener(|this, _: &PickAll, _, cx| {
                this.anchor = 0;
                this.move_caret(this.text.len(), true, cx);
            }))
            .on_action(cx.listener(|this, _: &EraseBack, _, cx| this.erase(this.left_of(this.caret), cx)))
            .on_action(cx.listener(|this, _: &EraseNext, _, cx| this.erase(this.right_of(this.caret), cx)))
            .on_action(cx.listener(|this, _: &EraseWord, _, cx| this.erase(this.word_left(this.caret), cx)))
            .on_action(cx.listener(|this, _: &NewLine, _, cx| this.replace(this.selected(), "\n", cx)))
            .on_action(cx.listener(|this, _: &CopyText, _, cx| {
                this.copy(cx);
            }))
            .on_action(cx.listener(|this, _: &CutText, _, cx| {
                if this.copy(cx) {
                    this.replace(this.selected(), "", cx);
                }
            }))
            .on_action(cx.listener(|this, _: &PasteText, _, cx| {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    this.replace(this.selected(), &text, cx);
                }
            }))
            .child(
                div().size_full().overflow_hidden().child(
                    canvas(
                        move |area, window, cx| {
                            before.update(cx, |field, _| field.shape(area, palette, window));
                        },
                        move |area, (), window, cx| Self::paint(after, area, palette, window, cx),
                    )
                    .size_full(),
                ),
            )
    }
}

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, VisualTestContext};

    use super::*;

    /**
     * Show one text box in a test window.
     */
    fn open(
        cx: &mut TestAppContext,
        build: fn(&mut Context<TextField>) -> TextField,
    ) -> (Entity<TextField>, &mut VisualTestContext) {
        cx.update(|cx| cx.bind_keys(key_bindings()));
        let (field, cx) = cx.add_window_view(|_, cx| build(cx));
        cx.update(|window, cx| window.focus(&field.read(cx).focus.clone(), cx));
        (field, cx)
    }

    /**
     * Typing, selecting, cutting and pasting change the text as expected.
     */
    #[gpui::test]
    fn typing_selecting_and_clipboard(cx: &mut TestAppContext) {
        let (field, cx) = open(cx, |cx| TextField::new("Name", "", cx));
        cx.simulate_input("HR PROD");
        cx.simulate_keystrokes("ctrl-shift-left ctrl-x home ctrl-v");
        assert_eq!(field.read_with(cx, |f, _| f.text().to_string()), "PRODHR ");
        cx.simulate_keystrokes("ctrl-a");
        cx.simulate_input("\u{995}\u{9be}x");
        cx.simulate_keystrokes("left backspace");
        assert_eq!(field.read_with(cx, |f, _| f.text().to_string()), "x");
        cx.write_to_clipboard(ClipboardItem::new_string("a\r\nb\r\n".into()));
        cx.simulate_keystrokes("ctrl-a ctrl-v");
        assert_eq!(field.read_with(cx, |f, _| f.text().to_string()), "a b");
    }

    /**
     * Copy and cut leave the clipboard alone in a masked box.
     */
    #[gpui::test]
    fn password_cannot_be_copied(cx: &mut TestAppContext) {
        let (_, cx) = open(cx, |cx| TextField::new("Password", "", cx).masked());
        cx.write_to_clipboard(ClipboardItem::new_string("old".into()));
        cx.simulate_input("secret");
        cx.simulate_keystrokes("ctrl-a ctrl-c ctrl-x");
        assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "old");
    }

    /**
     * A box for several lines keeps its line breaks.
     */
    #[gpui::test]
    fn sql_box_keeps_lines(cx: &mut TestAppContext) {
        let (field, cx) = open(cx, |cx| TextField::new("SQL", "", cx).lines());
        cx.simulate_input("BEGIN");
        cx.simulate_keystrokes("enter");
        cx.simulate_input("END;");
        cx.simulate_keystrokes("up home");
        cx.simulate_input("-");
        assert_eq!(field.read_with(cx, |f, _| f.text().to_string()), "-BEGIN\nEND;");
    }
}
