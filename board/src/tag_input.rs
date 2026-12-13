use gpui::{prelude::*, *};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

/// One line of editable text with Windows IME composition and clipboard support.
pub struct TagInput {
    focus: FocusHandle,
    value: String,
    anchor: usize,
    cursor: usize,
    marked: Option<Range<usize>>,
    layout: Option<InputLayout>,
    dragging: bool,
}

struct InputLayout {
    line: ShapedLine,
    bounds: Bounds<Pixels>,
    shift: Pixels,
}

impl TagInput {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            value: String::new(),
            anchor: 0,
            cursor: 0,
            marked: None,
            layout: None,
            dragging: false,
        }
    }

    pub fn value(&self) -> Option<&str> {
        self.marked.is_none().then_some(&self.value)
    }

    pub fn focus(&self, window: &mut Window) {
        self.focus.focus(window);
    }

    pub fn replace_all(&mut self, value: String, cx: &mut Context<Self>) {
        self.cursor = value.len();
        self.anchor = 0;
        self.value = value;
        self.marked = None;
        self.layout = None;
        cx.notify();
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
            layout
                .line
                .closest_index_for_x(position.x - layout.bounds.left() + layout.shift)
                .min(self.value.len())
        })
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
                    if let Some(value) = cx.read_from_clipboard().and_then(|item| item.text()) {
                        self.replace(selection, &single_line(&value));
                    }
                }
                _ => return,
            }
        } else {
            match key.key.as_str() {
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
        self.replace(self.input_target(range), &single_line(text));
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
        let text = single_line(text);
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
        let x = |index| layout.bounds.left() + layout.line.x_for_index(index) - layout.shift;
        Some(Bounds::from_corners(
            point(x(range.start), layout.bounds.top()),
            point(x(range.end), layout.bounds.bottom()),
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
        div()
            .id("tag-input")
            .w_full()
            .h(px(31.))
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
                            ("输入一个标签", rgb(0x627680).into())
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
                        let line = window.text_system().shape_line(
                            display.to_owned().into(),
                            style.font_size.to_pixels(window.rem_size()),
                            &runs,
                            None,
                        );
                        let shift = (line.x_for_index(input.cursor) - bounds.size.width + px(2.))
                            .max(px(0.));
                        InputLayout {
                            line,
                            bounds,
                            shift,
                        }
                    },
                    move |bounds, layout, window, cx| {
                        let input = paint.read(cx);
                        window.handle_input(
                            &input.focus,
                            ElementInputHandler::new(bounds, paint.clone()),
                            cx,
                        );
                        let selection = input.range();
                        let x =
                            |offset| bounds.left() + layout.line.x_for_index(offset) - layout.shift;
                        if input.focus.is_focused(window) {
                            if selection.is_empty() {
                                window.paint_quad(fill(
                                    Bounds::new(
                                        point(x(input.cursor), bounds.top()),
                                        size(px(1.), bounds.size.height),
                                    ),
                                    rgb(0x087969),
                                ));
                            } else {
                                window.paint_quad(fill(
                                    Bounds::from_corners(
                                        point(x(selection.start), bounds.top()),
                                        point(x(selection.end), bounds.bottom()),
                                    ),
                                    rgb(0xd2ebe4),
                                ));
                            }
                        }
                        let _ = layout.line.paint(
                            point(bounds.left() - layout.shift, bounds.top()),
                            window.line_height(),
                            window,
                            cx,
                        );
                        paint.update(cx, |input, _| input.layout = Some(layout));
                    },
                )
                .w_full()
                .h(px(21.)),
            )
    }
}
