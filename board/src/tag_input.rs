use gpui::{prelude::*, *};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;
mod attachments;

/// Editable text with IME composition. Tag and search editors stay single-line.
pub struct TagInput {
    focus: FocusHandle,
    value: String,
    anchor: usize,
    cursor: usize,
    marked: Option<Range<usize>>,
    layout: Option<InputLayout>,
    dragging: bool,
    placeholder: &'static str,
    rows: usize,
    attachments: Option<attachments::Attachments>,
}

struct InputLayout {
    lines: Vec<WrappedLine>,
    bounds: Bounds<Pixels>,
    shift: Point<Pixels>,
}

impl InputLayout {
    fn position(&self, index: usize) -> Point<Pixels> {
        let mut origin = self.bounds.origin - self.shift;
        let mut offset = 0;
        for line in &self.lines {
            if index <= offset + line.len() {
                return origin
                    + line
                        .position_for_index(index - offset, px(21.))
                        .unwrap_or_default();
            }
            offset += line.len() + 1;
            origin.y += line.size(px(21.)).height;
        }
        origin
    }

    fn offset(&self, position: Point<Pixels>) -> usize {
        let mut delta = position - self.bounds.origin + self.shift;
        if delta.y < px(0.) {
            return 0;
        }
        let mut offset = 0;
        for line in &self.lines {
            let height = line.size(px(21.)).height;
            if delta.y < height {
                return offset
                    + line
                        .closest_index_for_position(delta, px(21.))
                        .unwrap_or_else(|i| i);
            }
            offset += line.len() + 1;
            delta.y -= height;
        }
        offset.saturating_sub(1)
    }
}

impl TagInput {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self::editor(cx, "输入一个标签", 1)
    }
    pub fn editor(cx: &mut Context<Self>, placeholder: &'static str, rows: usize) -> Self {
        Self {
            focus: cx.focus_handle(),
            value: String::new(),
            anchor: 0,
            cursor: 0,
            marked: None,
            layout: None,
            dragging: false,
            placeholder,
            rows,
            attachments: None,
        }
    }

    pub fn value(&self) -> Option<&str> {
        self.marked.is_none().then_some(&self.value)
    }

    pub fn focus(&self, window: &mut Window) {
        self.focus.focus(window);
    }

    pub fn replace_all(&mut self, value: String, cx: &mut Context<Self>) {
        self.attachments = None;
        self.cursor = value.len();
        self.anchor = 0;
        self.value = value;
        self.marked = None;
        self.layout = None;
        cx.notify();
    }

    pub fn resume_text(&mut self, value: String, cx: &mut Context<Self>) {
        self.replace_all(value, cx);
        self.anchor = self.cursor;
    }
    fn range(&self) -> Range<usize> {
        self.anchor.min(self.cursor)..self.anchor.max(self.cursor)
    }

    fn move_to(&mut self, to: usize, extend: bool) {
        self.cursor = to;
        if !extend {
            self.anchor = to;
        }
    }

    fn neighbor(&self, forward: bool) -> usize {
        let positions = self.value.grapheme_indices(true).map(|(offset, _)| offset);
        if forward {
            positions
                .filter(|offset| *offset > self.cursor)
                .next()
                .unwrap_or(self.value.len())
        } else {
            positions
                .take_while(|offset| *offset < self.cursor)
                .last()
                .unwrap_or(0)
        }
    }

    fn replace(&mut self, target: Range<usize>, new_text: &str) {
        self.move_to(target.start + new_text.len(), false);
        self.value.replace_range(target, new_text);
        self.layout = None;
    }

    fn offset_at(&self, position: Point<Pixels>) -> usize {
        self.layout.as_ref().map_or(self.cursor, |layout| {
            layout.offset(position).min(self.value.len())
        })
    }
    fn normalize(&self, value: &str) -> String {
        if self.rows == 1 {
            return single_line(value);
        }
        value
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .chars()
            .filter(|ch| !ch.is_control() || *ch == '\n' || *ch == '\t')
            .collect()
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.marked.is_some() {
            return;
        }
        let key = &event.keystroke;
        let selection = self.range();
        let shortcut = key.modifiers.control || key.modifiers.platform;
        if shortcut {
            match key.key.as_str() {
                "a" => {
                    self.anchor = 0;
                    self.cursor = self.value.len();
                }
                "c" | "x" => {
                    if !selection.is_empty() {
                        cx.write_to_clipboard(ClipboardItem::new_string(
                            self.value[selection.clone()].to_owned(),
                        ));
                        if key.key == "x" {
                            self.replace(selection, "");
                        }
                    }
                }
                "v" => {
                    let clipboard = cx.read_from_clipboard();
                    if self.paste_picture(clipboard.as_ref(), cx) {
                        window.prevent_default();
                        cx.stop_propagation();
                        return;
                    }
                    if let Some(value) = clipboard.and_then(|item| item.text()) {
                        self.replace(selection, &self.normalize(&value));
                    }
                }
                _ => return,
            }
        } else {
            match key.key.as_str() {
                "enter" if self.rows > 1 => self.replace(selection, "\n"),
                "up" | "down" if self.rows > 1 => {
                    if let Some(layout) = &self.layout {
                        let mut pos = layout.position(self.cursor);
                        pos.y += if key.key == "down" { px(26.) } else { px(-16.) };
                        self.move_to(self.offset_at(pos), key.modifiers.shift);
                    }
                }
                "left" | "right" => {
                    let forward = key.key == "right";
                    let offset = if selection.is_empty() || key.modifiers.shift {
                        self.neighbor(forward)
                    } else if forward {
                        selection.end
                    } else {
                        selection.start
                    };
                    self.move_to(offset, key.modifiers.shift);
                }
                "home" => self.move_to(0, key.modifiers.shift),
                "end" => self.move_to(self.value.len(), key.modifiers.shift),
                "backspace" | "delete" => {
                    let target = if selection.is_empty() {
                        let adjacent = self.neighbor(key.key == "delete");
                        self.cursor.min(adjacent)..self.cursor.max(adjacent)
                    } else {
                        selection
                    };
                    self.replace(target, "");
                }
                _ => return,
            }
        }
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }

    fn input_target(&self, range: Option<Range<usize>>) -> Range<usize> {
        range
            .map(|range| utf8_range(&self.value, range))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.range())
    }
}

fn single_line(text: &str) -> String {
    text.chars()
        .filter_map(|ch| match ch {
            '\n' | '\r' | '\t' => Some(' '),
            ch if ch.is_control() => None,
            ch => Some(ch),
        })
        .collect()
}

fn utf8_offset(text: &str, offset: usize) -> usize {
    let mut units = 0;
    for (index, ch) in text.char_indices() {
        units += ch.len_utf16();
        if units > offset {
            return index;
        }
    }
    text.len()
}

fn utf8_range(text: &str, range: Range<usize>) -> Range<usize> {
    utf8_offset(text, range.start)..utf8_offset(text, range.end)
}

fn utf16_range(text: &str, range: Range<usize>) -> Range<usize> {
    text[..range.start].encode_utf16().count()..text[..range.end].encode_utf16().count()
}

impl EntityInputHandler for TagInput {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = utf8_range(&self.value, range);
        *adjusted = Some(utf16_range(&self.value, range.clone()));
        Some(self.value[range].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: utf16_range(&self.value, self.range()),
            reversed: self.cursor < self.anchor,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked
            .clone()
            .map(|range| utf16_range(&self.value, range))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace(self.input_target(range), &self.normalize(text));
        self.marked = None;
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = self.input_target(range);
        let start = target.start;
        let text = self.normalize(text);
        self.replace(target, &text);
        self.marked = (!text.is_empty()).then_some(start..start + text.len());
        if let Some(selection) = selected {
            let selection = utf8_range(&text, selection);
            self.anchor = start + selection.start;
            self.cursor = start + selection.end;
        }
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let layout = self.layout.as_ref()?;
        let range = utf8_range(&self.value, range);
        let start = layout.position(range.start);
        let end = layout.position(range.end);
        Some(Bounds::from_corners(
            start,
            point(end.x.max(start.x + px(1.)), end.y + px(21.)),
        ))
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        self.layout.as_ref()?;
        Some(
            self.value[..self.offset_at(position)]
                .encode_utf16()
                .count(),
        )
    }
}

impl Render for TagInput {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shape = cx.entity();
        let paint = shape.clone();
        let field = div()
            .id(self.placeholder)
            .w_full()
            .h(px(10. + 21. * self.rows as f32))
            .px(px(8.))
            .py(px(4.))
            .rounded(px(7.))
            .border_1()
            .border_color(rgb(0xc7d6da))
            .bg(rgb(0xffffff))
            .line_height(px(21.))
            .text_size(px(14.))
            .overflow_hidden()
            .cursor(CursorStyle::IBeam)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|input, event: &MouseDownEvent, window, cx| {
                    input.focus(window);
                    input.move_to(input.offset_at(event.position), event.modifiers.shift);
                    input.dragging = true;
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|input, _, _, _| input.dragging = false),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|input, _, _, _| input.dragging = false),
            )
            .on_mouse_move(cx.listener(|input, event: &MouseMoveEvent, _, cx| {
                if input.dragging {
                    input.move_to(input.offset_at(event.position), true);
                    cx.notify();
                }
            }))
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let input = shape.read(cx);
                        let style = window.text_style();
                        let (display, color) = if input.value.is_empty() {
                            (input.placeholder, rgb(0x627680).into())
                        } else {
                            (input.value.as_str(), style.color)
                        };
                        let run = TextRun {
                            len: display.len(),
                            font: style.font(),
                            color,
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        };
                        let runs = if let Some(marked) = &input.marked {
                            vec![
                                TextRun {
                                    len: marked.start,
                                    ..run.clone()
                                },
                                TextRun {
                                    len: marked.len(),
                                    underline: Some(UnderlineStyle {
                                        color: Some(color),
                                        thickness: px(1.),
                                        wavy: false,
                                    }),
                                    ..run.clone()
                                },
                                TextRun {
                                    len: display.len() - marked.end,
                                    ..run
                                },
                            ]
                            .into_iter()
                            .filter(|run| run.len > 0)
                            .collect()
                        } else {
                            vec![run]
                        };
                        let lines = window
                            .text_system()
                            .shape_text(
                                display.to_owned().into(),
                                style.font_size.to_pixels(window.rem_size()),
                                &runs,
                                (input.rows > 1).then_some(bounds.size.width),
                                None,
                            )
                            .unwrap_or_default()
                            .into_vec();
                        let mut layout = InputLayout {
                            lines,
                            bounds,
                            shift: Point::default(),
                        };
                        let cursor = layout.position(input.cursor);
                        layout.shift.x = (cursor.x - bounds.right() + px(2.)).max(px(0.));
                        layout.shift.y = (cursor.y + px(21.) - bounds.bottom()).max(px(0.));
                        layout
                    },
                    move |bounds, layout, window, cx| {
                        let input = paint.read(cx);
                        window.handle_input(
                            &input.focus,
                            ElementInputHandler::new(bounds, paint.clone()),
                            cx,
                        );
                        let selection = input.range();
                        let height = px(21.);
                        if input.focus.is_focused(window) {
                            let start = layout.position(selection.start);
                            let end = layout.position(selection.end);
                            if selection.is_empty() {
                                window.paint_quad(fill(
                                    Bounds::new(start, size(px(1.), height)),
                                    rgb(0x087969),
                                ));
                            } else {
                                let mut y = start.y.max(bounds.top());
                                while y <= end.y && y < bounds.bottom() {
                                    let left = if y == start.y { start.x } else { bounds.left() };
                                    let right = if y == end.y { end.x } else { bounds.right() };
                                    window.paint_quad(fill(
                                        Bounds::from_corners(
                                            point(left, y),
                                            point(right.max(left), y + height),
                                        ),
                                        rgb(0xd2ebe4),
                                    ));
                                    y += height;
                                }
                            }
                        }
                        let mut origin = bounds.origin - layout.shift;
                        for line in &layout.lines {
                            if origin.y >= bounds.bottom() {
                                break;
                            }
                            let next = origin.y + line.size(height).height;
                            if next > bounds.top() {
                                let _ =
                                    line.paint(origin, height, TextAlign::Left, None, window, cx);
                            }
                            origin.y = next;
                        }
                        paint.update(cx, |input, _| input.layout = Some(layout));
                    },
                )
                .w_full()
                .h(px(21. * self.rows as f32)),
            );
        if self.attachments.is_none() {
            return field.into_any_element();
        }
        div()
            .id("task-input")
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w_full()
            .on_drop(cx.listener(Self::drop_files))
            .drag_over::<ExternalPaths>(|d, _, _, _| d.bg(rgb(0xd2ebe4)))
            .child(field)
            .child(self.picture_strip(cx))
            .into_any_element()
    }
}
