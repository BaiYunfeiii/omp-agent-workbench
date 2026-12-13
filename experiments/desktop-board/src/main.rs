#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
use gpui::{prelude::*, *};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{Duration, Instant},
};

mod parallel;
type Palette = BTreeMap<String, [String; 2]>;

#[derive(Clone, Debug, Deserialize, PartialEq)]
struct Ticket {
    id: String,
    title: String,
    tags: Vec<String>,
    #[serde(default)]
    parallel: bool,
    sessions: Vec<Session>,
    goal: String,
    #[serde(flatten)]
    live: Status,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
struct Status {
    waiting: bool,
    next: String,
    col: usize,
    session: String,
    question: String,
    detail: String,
}

// A small, ordered, synthetic outline. Fork rows follow their source.
// Sequential tickets use Status.session. Parallel tickets keep independent entries.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Relation {
    Root,
    Fork,
    Handover,
    Pending,
    Parallel,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
struct Session {
    id: String,
    title: String,
    from: String,
    kind: Relation,
    status: String,
    summary: String,
    notes: Vec<(String, String)>,
    #[serde(default)]
    topic: String,
    #[serde(default)]
    question: String,
    #[serde(default, rename = "afterReply")]
    after_reply: String,
}

impl Ticket {
    fn record(&self, selection: Option<&str>) -> &Session {
        let find = |id: &str| self.sessions.iter().find(|s| s.id == id);
        selection
            .and_then(find)
            .or_else(|| find(&self.live.session))
            .unwrap()
    }
}

#[derive(Deserialize)]
struct Change {
    id: String,
    sessions: Option<Vec<Session>>,
    #[serde(flatten)]
    live: Status,
}

#[derive(Deserialize)]
struct Frame {
    note: String,
    updates: Vec<Change>,
}

#[derive(Deserialize)]
struct Column {
    label: String,
    color: String,
}

#[derive(Deserialize)]
struct Sample {
    colors: Palette,
    columns: Vec<Column>,
    tickets: Vec<Ticket>,
    frames: Vec<Frame>,
}

struct Story {
    colors: Arc<Palette>,
    columns: Vec<Column>,
    scenes: Vec<(String, Vec<Ticket>)>,
}

impl Story {
    fn load() -> Self {
        let Sample {
            colors,
            columns,
            tickets,
            frames,
        } = serde_json::from_str(include_str!("../board.json")).unwrap();
        let mut scenes = vec![("5 件待我处理".to_owned(), tickets)];
        for frame in frames {
            let mut items = scenes.last().unwrap().1.clone();
            for update in frame.updates {
                let item = items.iter_mut().find(|t| t.id == update.id).unwrap();
                item.live = update.live;
                if let Some(rows) = update.sessions {
                    item.sessions = rows;
                }
            }
            scenes.push((frame.note, items));
        }
        Self {
            colors: Arc::new(colors),
            columns,
            scenes,
        }
    }
    fn at(&self, step: usize) -> &(String, Vec<Ticket>) {
        &self.scenes[step % self.scenes.len()]
    }
    fn preview_status(&self, index: usize, start: usize, end: usize) -> (&Status, bool) {
        let stale = self.stale(index, start, end);
        let frame = if stale { start } else { end };
        (&self.at(frame).1[index].live, stale)
    }
    fn stale(&self, index: usize, start: usize, end: usize) -> bool {
        let original = &self.at(start).1[index].live;
        (start + 1..=end.min(start + self.scenes.len())).any(|n| {
            let now = &self.at(n).1[index].live;
            original.question != now.question || original.session != now.session
        })
    }
}

fn matches(t: &Ticket, tags: &[String]) -> bool {
    tags.iter().all(|tag| t.tags.contains(tag))
}

fn color(hex: &str) -> Rgba {
    rgb(u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap())
}

fn row() -> Div {
    div().flex().flex_row().items_center()
}

fn label(t: impl Into<SharedString>, size: f32, fg: u32) -> Div {
    div()
        .text_size(px(size))
        .text_color(rgb(fg))
        .child(t.into())
}

// Package the same line icons as the offline React reference. No files are loaded at runtime.
struct BoardIcons;
impl AssetSource for BoardIcons {
    fn load(&self, path: &str) -> gpui::Result<Option<std::borrow::Cow<'static, [u8]>>> {
        let source: &'static [u8] = match path {
            "attention" => include_bytes!("../icons/attention.svg"),
            "progress" => include_bytes!("../icons/progress.svg"),
            "done" => include_bytes!("../icons/done.svg"),
            "chat" => include_bytes!("../icons/chat.svg"),
            "clock" => include_bytes!("../icons/clock.svg"),
            "step" => include_bytes!("../icons/step.svg"),
            "play" => include_bytes!("../icons/play.svg"),
            "pause" => include_bytes!("../icons/pause.svg"),
            "reset" => include_bytes!("../icons/reset.svg"),
            _ => return Ok(None),
        };
        Ok(Some(std::borrow::Cow::Borrowed(source)))
    }
    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(vec![])
    }
}
fn icon(name: &'static str, size: f32, fg: Rgba) -> Svg {
    svg()
        .path(name)
        .size(px(size))
        .flex_shrink_0()
        .text_color(fg)
}

fn button(
    id: &'static str,
    text: impl Into<SharedString>,
    primary: bool,
    toolbar: bool,
) -> Stateful<Div> {
    let text = text.into();
    let fg = if primary { 0xffffff } else { 0x304651 };
    let symbol = match id {
        "play" if text.as_ref() == "暂停" => "pause",
        "play" => "play",
        "next" => "step",
        _ => "reset",
    };
    row()
        .id(id)
        .justify_center()
        .cursor_pointer()
        .gap(px(6.))
        .h(px(32.))
        .px(px(12.))
        .rounded(px(8.))
        .text_size(px(13.))
        .text_color(rgb(fg))
        .when(toolbar, |b| {
            b.w(px(match id {
                "play" => 108.,
                "next" => 96.,
                _ => 80.,
            }))
        })
        .when(primary, |b| {
            b.bg(rgb(0x087969))
                .font_weight(FontWeight::BOLD)
                .min_w(px(82.))
                .hover(|s| s.bg(rgb(0x006355)))
        })
        .when(!primary, |b| {
            b.bg(rgb(0xffffff))
                .border_1()
                .border_color(rgb(0xdce3e7))
                .hover(|s| s.bg(rgb(0xf1f5fa)))
        })
        .when(toolbar, |b| b.child(icon(symbol, 15., rgb(fg))))
        .child(text)
}

fn tag(palette: &Palette, text: &str, active: bool) -> Div {
    let [bg, fg] = palette.get(text).unwrap();
    let fore = color(fg);
    row()
        .h(px(21.))
        .px(px(6.))
        .rounded(px(4.))
        .flex_shrink_0()
        .text_size(px(12.))
        .line_height(px(18.))
        .text_color(fore)
        .bg(color(bg))
        .border_1()
        .border_color(if active { fore } else { color(bg) })
        .child(text.to_owned())
}

fn picker(palette: &Palette, text: &str, active: bool, owner: WeakEntity<Board>) -> Stateful<Div> {
    let value = text.to_owned();
    let fg = color(&palette[text][1]);
    tag(palette, text, active)
        .id(SharedString::from(format!("tag-{text}")))
        .cursor_pointer()
        .hover(move |s| s.border_color(fg))
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            let _ = owner.update(cx, |b, cx| b.toggle(&value, cx));
        })
}

// The data source decides when a personal action is needed. Waiting is not a lane or a tag.
fn wait_badge(status: &Status) -> Div {
    let (text, bg, fg, symbol) = if status.col == 0 {
        ("需协调", 0xfdeddd, 0x954913, "attention")
    } else {
        ("等待", 0xefe8fc, 0x664398, "clock")
    };
    row()
        .flex_shrink_0()
        .gap(px(4.))
        .h(px(21.))
        .px(px(7.))
        .rounded(px(6.))
        .bg(rgb(bg))
        .child(icon(symbol, 13., rgb(fg)))
        .child(label(text, 12., fg).line_height(px(18.)))
}

const CARD_H: f32 = 104.;
const GAP: f32 = 8.;

impl Ticket {
    fn has_topic_row(&self) -> bool {
        self.parallel && self.sessions.iter().any(Session::has_pending_topic)
    }
    fn card_height(&self) -> f32 {
        if self.has_topic_row() { 118. } else { CARD_H }
    }
}

const LANE_TONES: [u32; 3] = [0xf5f0e9, 0xeaf0f8, 0xe6f2ee];
const LANE_ICONS: [&str; 3] = ["attention", "progress", "done"];

struct Card {
    owner: WeakEntity<Board>,
    index: usize,
    ticket: Ticket,
    palette: Arc<Palette>,
    active: Vec<String>,
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let t = &self.ticket;
        let owner = self.owner.clone();
        let i = self.index;
        div()
            .id("card")
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(0xffffff))
            .rounded(px(11.))
            .border_1()
            .border_color(rgb(0xe0e5ea))
            .shadow_sm()
            .px(px(14.))
            .py(px(11.))
            .cursor_pointer()
            .hover(|s| s.border_color(rgb(0x62a99d)))
            .on_click(move |_, _, cx| {
                let _ = owner.update(cx, |b, cx| {
                    if !b.bench {
                        b.selected = Some(i);
                        b.reading = None;
                        b.preview = None;
                        cx.notify();
                    }
                });
            })
            .child(
                row()
                    .h(px(22.))
                    .gap(px(6.))
                    .child(
                        label(t.title.clone(), 16., 0x162e3a)
                            .font_weight(FontWeight::BOLD)
                            .line_height(px(22.))
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                    )
                    .when(t.live.waiting, |r| r.child(wait_badge(&t.live))),
            )
            .child(if t.parallel {
                parallel::progress(t)
            } else {
                label(t.live.next.clone(), 14., 0x4f6471)
                    .mt(px(5.))
                    .h(px(20.))
                    .line_height(px(20.))
                    .truncate()
            })
            .child(
                row()
                    .h(px(21.))
                    .mt(px(if t.has_topic_row() { 7. } else { 12. }))
                    .gap(px(5.))
                    .children(t.tags.iter().map(|s| {
                        picker(
                            &self.palette,
                            s,
                            self.active.contains(s),
                            self.owner.clone(),
                        )
                    }))
                    .child(div().flex_1())
                    .child(
                        row()
                            .gap(px(5.))
                            .flex_shrink_0()
                            .child(icon("chat", 14., rgb(0x6b7e89)))
                            .child(
                                label(format!("{} 会话", t.sessions.len()), 12., 0x627680)
                                    .whitespace_nowrap(),
                            ),
                    ),
            )
    }
}

// Use the same handle for wheel input, dragging, click-to-jump and clearing filters.
type ThumbDrag = std::rc::Rc<std::cell::Cell<Option<f32>>>;
fn lane_scrollbar(handle: ScrollHandle, drag: ThumbDrag, input: bool) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |_, _, window, _| {
            let bounds = handle.bounds();
            let top = f32::from(bounds.top());
            let viewport = f32::from(bounds.size.height);
            let max = f32::from(handle.max_offset().height);
            if max <= 0. || viewport <= 22. || !input {
                drag.set(None);
                return;
            }
            let thumb = (viewport * viewport / (viewport + max)).max(22.);
            let track = viewport - thumb;
            if track <= 0. {
                return;
            }
            let start = top + track * (-f32::from(handle.offset().y) / max).clamp(0., 1.);
            let right = bounds.right();
            window.paint_quad(
                fill(
                    Bounds::new(point(right - px(7.), px(start)), size(px(4.), px(thumb))),
                    rgba(0x617b9555),
                )
                .corner_radii(px(2.)),
            );
            let seek = move |y: f32, grab: f32, w: &mut Window| {
                let offset = ((y - top - grab) / track).clamp(0., 1.);
                handle.set_offset(point(px(0.), px(-offset * max)));
                w.refresh();
            };
            let down = drag.clone();
            let down_seek = seek.clone();
            window.on_mouse_event(move |event: &MouseDownEvent, phase, w, cx| {
                if !phase.bubble() || event.button != MouseButton::Left {
                    return;
                }
                down.set(None);
                if !bounds.contains(&event.position) || event.position.x < right - px(10.) {
                    return;
                }
                let y = f32::from(event.position.y);
                let grab = if y >= start && y < start + thumb {
                    y - start
                } else {
                    thumb / 2.
                };
                down.set(Some(grab));
                down_seek(y, grab, w);
                cx.stop_propagation();
            });
            let moving = drag.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, w, _| {
                if phase.bubble()
                    && event.dragging()
                    && let Some(grab) = moving.get()
                {
                    seek(f32::from(event.position.y), grab, w);
                }
            });
            window.on_mouse_event(move |_: &MouseUpEvent, _, _, _| drag.set(None));
        },
    )
    .absolute()
    .inset_0()
}

struct Board {
    drags: [ThumbDrag; 3],
    scrolls: [ScrollHandle; 3],
    story: Story,
    cards: Vec<Entity<Card>>,
    tags: Vec<String>,
    selected: Option<usize>,
    reading: Option<String>,
    preview: Option<usize>,
    step: usize,
    bench: bool,
    timer: Option<Task<()>>,
    clock: Option<(Instant, usize)>,
    focus: FocusHandle,
    check: bool,
    marked: Option<String>,
}

impl Board {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let story = Story::load();
        let owner = cx.weak_entity();
        let cards = story
            .at(0)
            .1
            .iter()
            .enumerate()
            .map(|(index, ticket)| {
                cx.new(|_| Card {
                    owner: owner.clone(),
                    palette: story.colors.clone(),
                    index,
                    ticket: ticket.clone(),
                    active: vec![],
                })
            })
            .collect();
        let focus = cx.focus_handle();
        focus.focus(window);
        let bench = std::env::var("OMP_BOARD_BENCH").as_deref() == Ok("1");
        let check = std::env::var("OMP_BOARD_CHECK").as_deref() == Ok("1");
        let mut b = Self {
            drags: Default::default(),
            scrolls: std::array::from_fn(|_| ScrollHandle::new()),
            story,
            cards,
            bench,
            check,
            focus,
            tags: vec![],
            selected: None,
            reading: None,
            preview: None,
            step: 0,
            clock: None,
            timer: None,
            marked: None,
        };
        if bench {
            b.play(window, cx);
        }
        b
    }
    fn sync(&self, cx: &mut Context<Self>) {
        for (card, t) in self.cards.iter().zip(&self.story.at(self.step).1) {
            let old = card.read(cx);
            if old.ticket != *t || old.active != self.tags {
                card.update(cx, |card, cx| {
                    card.ticket = t.clone();
                    card.active = self.tags.clone();
                    cx.notify();
                });
            }
        }
        cx.notify();
    }
    fn top(&self) {
        for h in &self.scrolls {
            h.set_offset(Point::default());
        }
    }
    fn toggle(&mut self, tag: &str, cx: &mut Context<Self>) {
        if self.bench || self.selected.is_some() {
            return;
        }
        if let Some(i) = self.tags.iter().position(|x| x == tag) {
            self.tags.remove(i);
        } else {
            self.tags.push(tag.to_owned());
        }
        self.top();
        self.sync(cx);
    }
    fn back(&mut self, cx: &mut Context<Self>) {
        self.reading = None;
        if self.preview.take().is_none() && self.selected.take().is_none() {
            self.tags.clear();
            self.top();
        }
        self.sync(cx);
    }
    fn pause(&mut self) {
        self.clock = None;
        self.timer = None;
    }
    fn play(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let base = Instant::now() + Duration::from_millis(if self.bench { 4000 } else { 0 });
        self.clock = Some((base, self.step));
        self.arm(window, cx);
    }
    // At most one pending frame. While minimised the Windows backend suspends frame callbacks.
    // On return derive the latest replaceable summary instead of replaying intermediate renders.
    fn arm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((start, first)) = self.clock else {
            return;
        };
        let interval = if self.bench { 500 } else { 3000 };
        let until = start + Duration::from_millis((self.step - first + 1) as u64 * interval);
        self.timer = Some(cx.spawn_in(window, async move |this, cx| {
            Timer::after(until.saturating_duration_since(Instant::now())).await;
            let _ = this.update_in(cx, |_, window, cx| {
                let weak = cx.weak_entity();
                window.on_next_frame(move |win, app| {
                    let _ = weak.update(app, |b, c| {
                        if b.clock != Some((start, first)) {
                            return;
                        }
                        let step =
                            first + (start.elapsed().as_millis() as usize) / (interval as usize);
                        if b.selected.is_some_and(|i| {
                            b.story.at(b.step).1[i].live.session
                                != b.story.at(step).1[i].live.session
                        }) {
                            b.reading = None;
                        }
                        b.step = step;
                        b.sync(c);
                        b.arm(win, c);
                    });
                });
            });
        }));
    }
    fn header(&self, cx: &mut Context<Self>) -> Div {
        let step = self.step % self.story.scenes.len() + 1;
        let total = self.story.scenes.len();
        row()
            .h(px(56.))
            .justify_center()
            .bg(rgb(0xffffff))
            .border_b_1()
            .border_color(rgb(0xe3e8ed))
            .flex_shrink_0()
            .child(
                row()
                    .w_full()
                    .max_w(px(1392.))
                    .px(px(24.))
                    .gap(px(10.))
                    .child(
                        row()
                            .w(px(32.))
                            .h(px(32.))
                            .justify_center()
                            .items_end()
                            .pb(px(7.))
                            .gap(px(3.))
                            .rounded(px(9.))
                            .bg(rgb(0x0a6259))
                            .children([14., 19., 10.].into_iter().map(|h| {
                                div().w(px(4.)).h(px(h)).rounded(px(2.)).bg(rgb(0xffffff))
                            })),
                    )
                    .child(label("OMP 工作台", 17., 0x142f3b).font_weight(FontWeight::BOLD))
                    .child(
                        label("离线演练", 13., 0x617381)
                            .border_l_1()
                            .border_color(rgb(0xd8e1e6))
                            .pl(px(15.))
                            .ml(px(5.)),
                    )
                    .child(div().flex_1())
                    .child(label(format!("{step:02} / {total:02}"), 13., 0x596c78).pr(px(5.)))
                    .child(button("next", "下一步", false, true).on_click(cx.listener(
                        |b, _, _, c| {
                            if !b.bench {
                                b.pause();
                                b.step += 1;
                                b.sync(c);
                            }
                        },
                    )))
                    .child(
                        button(
                            "play",
                            if self.clock.is_some() {
                                "暂停"
                            } else {
                                "自动演示"
                            },
                            true,
                            true,
                        )
                        .on_click(cx.listener(|b, _, win, c| {
                            if !b.bench {
                                if b.clock.is_some() {
                                    b.pause()
                                } else {
                                    b.play(win, c)
                                }
                                c.notify();
                            }
                        })),
                    )
                    .child(button("reset", "重置", false, true).on_click(cx.listener(
                        |b, _, _, c| {
                            if !b.bench {
                                b.pause();
                                b.step = 0;
                                b.story = Story::load();
                                b.tags.clear();
                                b.top();
                                b.selected = None;
                                b.reading = None;
                                b.preview = None;
                                b.sync(c);
                            }
                        },
                    ))),
            )
    }
    fn outline(&self, t: &Ticket, selected: &Session, cx: &mut Context<Self>) -> Div {
        let n = t.sessions.len();
        // Keep the trunk behind the nodes, connecting only the main sessions.
        let last = t
            .sessions
            .iter()
            .rposition(|v| v.kind != Relation::Fork)
            .unwrap();
        let line = 0xb8cbd2;
        div()
            .relative()
            .w(px(316.))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .when(last > 0, |r| {
                r.child(
                    div()
                        .absolute()
                        .top(px(30.))
                        .left(px(14.))
                        .w(px(2.))
                        .h(px(last as f32 * 62.))
                        .bg(rgb(line)),
                )
            })
            .children(t.sessions.iter().enumerate().map(|(i, node)| {
                let selected = node.id == selected.id;
                let current = node.id == t.live.session;
                let fork = node.kind == Relation::Fork;
                let pending = node.kind == Relation::Pending;
                let id = node.id.clone();
                let subtitle = match node.kind {
                    Relation::Root => "主线起点".to_string(),
                    Relation::Fork => format!("从 {} 分叉 · Fork", node.from),
                    Relation::Handover => format!("由 {} 交接 · Handover", node.from),
                    Relation::Pending => format!("已创建，等 {} 交接", node.from),
                    Relation::Parallel => unreachable!("parallel sessions have no predecessor"),
                };
                let state = if current {
                    if t.live.col == 2 {
                        "已交付"
                    } else if !t.live.question.is_empty() {
                        "当前待答"
                    } else {
                        "当前"
                    }
                } else {
                    node.status.as_str()
                };
                let (fg, soft, edge) = if fork {
                    (0x7241ae, 0xf4eefc, 0xc4a6e6)
                } else if current || selected && !pending {
                    (0x076e60, 0xe6f6f1, 0x72b9aa)
                } else {
                    (0x536979, 0xeff3f7, 0xb4c7d4)
                };
                let chip = row()
                    .size(px(30.))
                    .justify_center()
                    .flex_shrink_0()
                    .rounded(px(16.))
                    .border_1()
                    .border_color(rgb(if current { fg } else { edge }))
                    .bg(rgb(if current { fg } else { soft }))
                    .child(
                        label(
                            id.clone(),
                            if id.len() > 1 { 12. } else { 14. },
                            if current { 0xffffff } else { fg },
                        )
                        .font_weight(FontWeight::BOLD),
                    );
                row()
                    .id(("record", i))
                    .cursor_pointer()
                    .relative()
                    .h(px(60.))
                    .flex_shrink_0()
                    .mb(px(if i + 1 == n { 0. } else { 2. }))
                    .when(fork, |r| {
                        r.child(
                            div()
                                .absolute()
                                .left(px(14.))
                                .top(px(11.))
                                .h(px(20.))
                                .w(px(32.))
                                .border_color(rgb(0xbea8d9))
                                .border_l_2()
                                .border_b_2()
                                .rounded_bl(px(10.)),
                        )
                        .child(div().w(px(32.)).flex_shrink_0())
                    })
                    .child(chip)
                    .child(
                        row()
                            .flex_1()
                            .h(px(56.))
                            .ml(px(9.))
                            .px(px(11.))
                            .rounded(px(9.))
                            .bg(rgb(if selected { soft } else { 0xffffff }))
                            .border_1()
                            .border_color(rgb(if selected { edge } else { 0xe4eaee }))
                            .hover(move |s| s.border_color(rgb(edge)))
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap(px(1.))
                                    .child(
                                        label(node.title.clone(), 14., 0x192f3e)
                                            .font_weight(FontWeight::BOLD)
                                            .line_height(px(20.)),
                                    )
                                    .child(
                                        label(subtitle, 12., if fork { fg } else { 0x586f80 })
                                            .line_height(px(18.)),
                                    ),
                            )
                            .child(
                                label(state.to_owned(), 12., fg)
                                    .rounded(px(5.))
                                    .line_height(px(21.))
                                    .px(px(6.))
                                    .bg(rgb(if selected { 0xffffff } else { soft })),
                            ),
                    )
                    .on_click(cx.listener(move |b, _, _, c| {
                        b.reading = Some(id.clone());
                        c.notify();
                    }))
            }))
    }
    fn detail(&self, i: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let t = &self.story.at(self.step).1[i];
        let description = format!(
            "{} · {} 会话",
            self.story.columns[t.live.col].label,
            t.sessions.len()
        );
        let status_label = || {
            row()
                .gap(px(6.))
                .when(t.live.waiting, |r| r.child(wait_badge(&t.live)))
                .child(label(description.clone(), 13., 0x516670))
        };
        let close =
            button("cancel", "关闭", false, false).on_click(cx.listener(|b, _, _, c| b.back(c)));
        let mut panel = div()
            .id("dialog")
            .bg(rgb(0xffffff))
            .rounded(px(12.))
            .w(px(530.))
            .p(px(24.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .occlude()
            .shadow_lg()
            .line_height(px(23.))
            .on_click(|_, _, c| c.stop_propagation());
        let top = row().gap(px(5.)).justify_between();
        let title = label(t.title.clone(), 20., 0x142f3b)
            .font_weight(FontWeight::BOLD)
            .line_height(px(30.));
        if t.parallel {
            panel = self.parallel_detail(t, panel, close, cx);
        } else if let Some(n) = self.preview {
            let (p, stale) = self.story.preview_status(i, n, self.step);
            panel = panel
                .child(
                    top.child(label("模拟终端", 14., 0x007157).font_weight(FontWeight::BOLD))
                        .child(status_label()),
                )
                .child(title)
                .when(stale, |v| {
                    v.child(
                        label("此预览已失效，请返回详情核对当前会话。", 14., 0x924413)
                            .bg(rgb(0xffefda))
                            .rounded(px(5.))
                            .p(px(10.)),
                    )
                })
                .child(
                    div()
                        .bg(rgb(0x112e39))
                        .p(px(18.))
                        .rounded(px(7.))
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(
                            label(format!("OMP · 会话 {}", p.session), 15., 0x93e5ce)
                                .font_weight(FontWeight::BOLD),
                        )
                        .when(!p.question.is_empty(), |v| {
                            v.child(label(p.question.clone(), 14., 0x9ddbe2))
                        })
                        .child(label(p.next.clone(), 15., 0xffffff)),
                )
                .child(label("离线演练，仅预览会话。不会发送答复。", 13., 0x576e7a))
                .child(
                    row().justify_end().child(
                        button("back", "返回详情", true, false)
                            .on_click(cx.listener(|b, _, _, c| b.back(c))),
                    ),
                );
        } else {
            let s = t.record(self.reading.as_deref());
            let question = !t.live.question.is_empty();
            let mut owner = format!(
                "{}  ·  会话 {}",
                self.story.columns[t.live.col].label, t.live.session
            );
            if question {
                owner.push_str(&format!("  ·  {}", t.live.question));
            }
            let multi = t.sessions.len() > 1;
            let action_label = match (multi, question) {
                (true, true) => format!("去会话 {}", t.live.session),
                (true, false) => format!("看 {} 的记录", t.live.session),
                (false, true) => "去会话".into(),
                (false, false) => "看记录".into(),
            };
            let action = button("enter", action_label, true, false)
                .h(px(36.))
                .on_click(cx.listener(|b, _, _, c| {
                    b.reading = None;
                    b.preview = Some(b.step);
                    c.notify();
                }));
            let next = row()
                .h(px(76.))
                .flex_shrink_0()
                .gap(px(12.))
                .px(px(16.))
                .bg(rgb(0xe8f7f3))
                .rounded(px(10.))
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .child(
                            row()
                                .h(px(20.))
                                .gap(px(7.))
                                .child(dot(7., rgb(0x128775)))
                                .child(label(owner, 13., 0x146859))
                                .when(t.live.waiting, |r| r.child(wait_badge(&t.live))),
                        )
                        .child(
                            label(t.live.next.clone(), 17., 0x0b483e)
                                .line_height(px(24.))
                                .font_weight(FontWeight::BOLD),
                        ),
                )
                .child(action);
            let lead = row()
                .h(px(32.))
                .gap(px(8.))
                .child(
                    label(
                        if multi {
                            "会话脉络"
                        } else {
                            "会话记录"
                        },
                        16.,
                        0x142f3b,
                    )
                    .font_weight(FontWeight::BOLD),
                )
                .child(
                    label(format!("{}", t.sessions.len()), 12., 0x516775)
                        .bg(rgb(0xedf1f5))
                        .rounded(px(5.))
                        .line_height(px(20.))
                        .px(px(7.)),
                )
                .child(div().flex_1())
                .when(
                    t.id == "T01" && self.step % self.story.scenes.len() == 0,
                    |r| {
                        r.child(
                            button("handover", "演示交接 →", false, false)
                                .h(px(30.))
                                .text_color(rgb(0x087969))
                                .on_click(cx.listener(|b, _, _, c| {
                                    if b.step % b.story.scenes.len() == 0 {
                                        b.pause();
                                        b.reading = None;
                                        b.step += 1;
                                        b.sync(c);
                                    }
                                })),
                        )
                    },
                );
            let body = div()
                .flex()
                .gap(px(20.))
                .h(px(if multi { 246. } else { 200. }))
                .when(multi, |r| r.child(self.outline(t, s, cx)))
                .child(session_notes(t, s));
            panel = panel
                .w(px(if multi { 828. } else { 620. }))
                .gap_0()
                .px(px(24.))
                .py(px(20.))
                .rounded(px(16.))
                .child(
                    top.h(px(28.))
                        .child(
                            row()
                                .gap(px(5.))
                                .children(t.tags.iter().map(|v| tag(&self.story.colors, v, false))),
                        )
                        .child(close.h(px(28.))),
                )
                .child(title.mt(px(3.)))
                .child(
                    label(format!("原始委托   {}", t.goal), 14., 0x536973)
                        .mt(px(1.))
                        .line_height(px(22.)),
                )
                .child(next.mt(px(12.)))
                .child(lead.mt(px(14.)))
                .child(body.mt(px(10.)));
        }
        div()
            .id("scrim")
            .absolute()
            .inset_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x102a3d61))
            .occlude()
            .on_click(cx.listener(|b, _, _, c| b.back(c)))
            .child(panel)
    }
}

fn session_notes(t: &Ticket, s: &Session) -> Stateful<Div> {
    let current = s.id == t.live.session;
    let fork = s.kind == Relation::Fork;
    let accent = if fork {
        0x7241ae
    } else if current {
        0x076e60
    } else {
        0x526876
    };
    let badge = if fork {
        "分叉记录 · 只读"
    } else if s.kind == Relation::Pending {
        "等待交接"
    } else if !current {
        "历史记录 · 只读"
    } else if s.kind == Relation::Handover {
        "交接记录"
    } else {
        "会话摘要"
    };
    div()
        .id(SharedString::from(format!("notes-{}-{}", t.id, s.id)))
        .flex_1()
        .min_w_0()
        .h_full()
        .rounded(px(10.))
        .bg(rgb(0xf5f8fa))
        .px(px(18.))
        .py(px(14.))
        .overflow_y_scroll()
        .child(
            row()
                .gap(px(7.))
                .child(icon("chat", 16., rgb(accent)))
                .child(
                    label(format!("会话 {}  ·  {}", s.id, s.title), 15., 0x152f3d)
                        .font_weight(FontWeight::BOLD),
                )
                .child(div().flex_1())
                .child(label(badge, 12., accent)),
        )
        .child(
            label(s.summary.clone(), 14., 0x405865)
                .line_height(px(21.))
                .mt(px(5.)),
        )
        .children(s.notes.iter().map(|(title, body)| section(title, body)))
        .when(current, |r| r.child(section("最新进展", &t.live.detail)))
}

fn section(name: &str, detail: &str) -> Div {
    div()
        .mt(px(10.))
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            label(name.to_owned(), 12., 0x536979)
                .line_height(px(18.))
                .font_weight(FontWeight::BOLD),
        )
        .child(label(detail.to_owned(), 14., 0x172f3c).line_height(px(21.)))
}

fn dot(n: f32, fg: Rgba) -> Div {
    div().size(px(n)).rounded(px(n)).bg(fg).flex_shrink_0()
}

impl Render for Board {
    fn render(&mut self, win: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (note, items) = self.story.at(self.step);
        let total = items.iter().filter(|t| matches(t, &self.tags)).count();
        // Test-only output for an owned HWND. No task data leaves the synthetic fixture.
        if self.bench || self.check {
            let title = if self.bench {
                let size = win.viewport_size();
                format!(
                    "OMPBENCH {} W{:.0} H{:.0} D{}",
                    self.step,
                    f32::from(size.width),
                    f32::from(size.height),
                    win.scale_factor()
                )
            } else {
                let id = self.selected.map_or("-", |i| items[i].id.as_str());
                let parallel = self.selected.map(|i| &items[i]).filter(|t| t.parallel);
                let current = self.selected.map_or_else(
                    || "-".to_owned(),
                    |i| {
                        let t = &items[i];
                        if !t.parallel {
                            return t.live.session.clone();
                        }
                        let targets = t
                            .sessions
                            .iter()
                            .filter(|s| s.status == "reply")
                            .map(|s| s.id.as_str())
                            .collect::<Vec<_>>();
                        if targets.is_empty() {
                            "-".to_owned()
                        } else {
                            targets.join("+")
                        }
                    },
                );
                let view = self.selected.zip(self.preview);
                let preview = view.map_or("-", |(i, n)| {
                    if parallel.is_some() {
                        self.reading.as_deref().unwrap_or("-")
                    } else {
                        self.story.at(n).1[i].live.session.as_str()
                    }
                });
                let stale = view.is_some_and(|(i, n)| self.story.stale(i, n, self.step));
                let count = |col| {
                    items
                        .iter()
                        .filter(|t| {
                            matches(t, &self.tags)
                                && t.live.col == col
                                && (col != 1 || t.live.waiting)
                        })
                        .count()
                };
                let reading = self.selected.map_or("-", |i| {
                    if parallel.is_some() {
                        self.reading.as_deref().unwrap_or("-")
                    } else {
                        items[i].record(self.reading.as_deref()).id.as_str()
                    }
                });
                format!(
                    "OMPCHECK {} {total} {id} {current} {preview} {} {} {} {} {} {reading}",
                    self.step,
                    stale as u8,
                    self.clock.is_some() as u8,
                    count(0),
                    count(1),
                    count(2)
                )
            };
            if self.marked.as_ref() != Some(&title) {
                self.marked = Some(title.clone());
                win.on_next_frame(move |win, _| win.set_window_title(&title));
            }
        }
        let header = self.header(cx);
        let caption = row()
            .gap(px(10.))
            .h(px(30.))
            .flex_shrink_0()
            .child(label("工作看板", 23., 0x142f3b).font_weight(FontWeight::BOLD))
            .child(label(format!("{total} 件"), 14., 0x5a6c78))
            .child(div().flex_1())
            .child(dot(7., rgb(0x168774)))
            .child(label(
                if self.tags.is_empty() {
                    note.clone()
                } else {
                    let pending = items
                        .iter()
                        .filter(|t| matches(t, &self.tags) && t.live.col == 0)
                        .count();
                    format!("筛选结果 · {pending} 件待我处理")
                },
                13.,
                0x445e6b,
            ));
        let filters = row()
            .h(px(22.))
            .mt(px(2.))
            .mb(px(8.))
            .gap(px(6.))
            .flex_shrink_0()
            .when(self.tags.is_empty(), |v| {
                v.child(label("点卡片查看详情，点标签组合筛选。", 13., 0x586d79))
            })
            .children(
                self.tags
                    .iter()
                    .map(|v| picker(&self.story.colors, v, true, cx.weak_entity())),
            )
            .when(!self.tags.is_empty(), |b| {
                b.child(
                    label("清空", 13., 0x066955)
                        .id("clear")
                        .pl(px(5.))
                        .cursor_pointer()
                        .on_click(cx.listener(|b, _, _, c| {
                            b.tags.clear();
                            b.top();
                            b.sync(c);
                        })),
                )
            });
        let mut lanes = div().flex().flex_row().gap(px(16.)).flex_1().min_h_0();
        for (k, column) in self.story.columns.iter().enumerate() {
            let visible: Vec<_> = items
                .iter()
                .enumerate()
                .filter(|(_, t)| t.live.col == k && matches(t, &self.tags))
                .map(|(i, _)| i)
                .collect();
            let waiting = visible.iter().filter(|i| items[**i].live.waiting).count();
            let head = row()
                .h(px(46.))
                .flex_shrink_0()
                .px(px(14.))
                .gap(px(8.))
                .child(icon(LANE_ICONS[k], 18., color(&column.color)))
                .child(label(column.label.clone(), 16., 0x182f3c).font_weight(FontWeight::BOLD))
                .child(
                    row()
                        .justify_center()
                        .min_w(px(24.))
                        .px(px(6.))
                        .h(px(22.))
                        .rounded(px(7.))
                        .bg(rgb(0xffffff))
                        .child(
                            label(visible.len().to_string(), 13., 0x445969)
                                .font_weight(FontWeight::SEMIBOLD),
                        ),
                )
                .when(k == 1 && waiting > 0, |el| {
                    el.child(div().flex_1()).child(
                        row()
                            .gap(px(5.))
                            .child(icon("clock", 14., rgb(0x66518b)))
                            .child(label(format!("{waiting} 件等待"), 13., 0x66518b)),
                    )
                });
            let mut list = div()
                .id(("lane", k))
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .px(px(10.))
                .track_scroll(&self.scrolls[k])
                .overflow_y_scroll();
            for (j, i) in visible.iter().enumerate() {
                let style = StyleRefinement::default()
                    .w_full()
                    .h(px(items[*i].card_height()))
                    .flex_shrink_0()
                    .mt(px(if j > 0 { GAP } else { 0. }));
                list = list.child(AnyView::from(self.cards[*i].clone()).cached(style));
            }
            if visible.is_empty() {
                list = list.child(
                    label("暂无匹配的工作", 13., 0x627680)
                        .mt(px(16.))
                        .text_center(),
                );
            }
            list = list.child(div().h(px(4.)).flex_shrink_0());
            lanes = lanes.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .bg(rgb(LANE_TONES[k]))
                    .relative()
                    .rounded(px(14.))
                    .pb(px(6.))
                    .overflow_hidden()
                    .child(head)
                    .child(list)
                    .child(lane_scrollbar(
                        self.scrolls[k].clone(),
                        self.drags[k].clone(),
                        self.selected.is_none(),
                    )),
            );
        }
        div()
            .relative()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            .font_family("Microsoft YaHei UI")
            .text_size(px(14.))
            .line_height(px(21.))
            .bg(rgb(0xf8f9fb))
            .text_color(rgb(0x142f3b))
            .on_key_down(cx.listener(|b, key: &KeyDownEvent, _, c| {
                if !b.bench && key.keystroke.key == "escape" {
                    b.back(c);
                }
            }))
            .items_center()
            .child(header.w_full())
            .child(
                div()
                    .w_full()
                    .max_w(px(1392.))
                    .px(px(24.))
                    .pt(px(14.))
                    .pb(px(12.))
                    .min_h_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .child(caption)
                    .child(filters)
                    .child(lanes),
            )
            .when_some(self.selected, |v, i| v.child(self.detail(i, cx)))
    }
}

fn main() {
    Application::new()
        .with_assets(BoardIcons)
        .run(|cx: &mut App| {
            let bounds = Bounds::centered(None, size(px(1320.), px(768.)), cx);
            cx.on_window_closed(|app| {
                if app.windows().is_empty() {
                    app.quit();
                }
            })
            .detach();
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("OMP 工作台".into()),
                        ..Default::default()
                    }),
                    window_min_size: Some(size(px(980.), px(540.))),
                    ..Default::default()
                },
                |w, app| app.new(|cx| Board::new(w, cx)),
            )
            .expect("Could not create the native board");
        });
}

#[cfg(test)]
mod tests {
    use super::{Relation, Story, matches};
    fn index(s: &Story, id: &str) -> usize {
        s.at(0).1.iter().position(|t| t.id == id).unwrap()
    }
    #[test]
    fn outline_matches_the_sample_and_the_live_target() {
        for (_, rows) in Story::load().scenes {
            for t in rows {
                if t.parallel {
                    continue;
                }
                let mut trunk = "";
                let mut seen = std::collections::HashSet::new();
                for (i, s) in t.sessions.iter().enumerate() {
                    assert!(seen.insert(&s.id));
                    assert_eq!(s.from, trunk);
                    assert_eq!(s.kind == Relation::Root, i == 0);
                    if s.kind != Relation::Fork {
                        trunk = &s.id;
                    }
                    assert_eq!(s.status.is_empty(), s.id == t.live.session);
                    assert_eq!(t.record(Some(&s.id)).id, s.id);
                }
                assert!(matches!(
                    t.record(None).kind,
                    Relation::Root | Relation::Handover
                ));
                assert_eq!(t.record(None).id, t.live.session);
            }
        }
    }

    #[test]
    fn fork_is_read_only_through_transfer_and_acceptance() {
        let story = Story::load();
        let order = index(&story, "T01");
        let ticket = |step| &story.at(step).1[order];
        assert_eq!(ticket(0).record(Some("C")).kind, Relation::Pending);
        assert_eq!(ticket(0).live.question, "Q2 · v3");
        assert_eq!(ticket(1).record(Some("A")).status, "已交接");
        assert_eq!(ticket(1).record(None).from, "A");
        assert_eq!(ticket(1).live.question, "Q2 · v4");
        assert!(ticket(2).live.question.is_empty());
        for step in 0..9 {
            let t = ticket(step);
            assert_eq!(t.record(Some("B")), ticket(0).record(Some("B")));
            assert_eq!(t.record(Some("B")).kind, Relation::Fork);
            assert_eq!(t.record(Some("B")).status, "未采纳");
            let owner = match step {
                0 => "A",
                1..=5 => "C",
                _ => "D",
            };
            assert_eq!(story.preview_status(order, step, step).0.session, owner);
            assert_eq!(t.sessions.len(), if step < 6 { 3 } else { 4 });
        }
        assert_eq!(ticket(6).record(None).from, "C");
        assert!(story.stale(order, 5, 6));
    }
    #[test]
    fn one_board_all_scenes() {
        let story = Story::load();
        assert_eq!(story.scenes.len(), 9);
        for (_, rows) in &story.scenes {
            assert_eq!(rows.len(), 20);
            assert_eq!(story.columns.len(), 3);
            assert!(rows.iter().all(|t| t.live.col < story.columns.len()));
            assert_eq!(
                rows.iter()
                    .map(|t| &t.id)
                    .collect::<std::collections::HashSet<_>>()
                    .len(),
                20
            );
            for t in rows {
                assert_eq!(
                    !t.live.question.is_empty() || t.pending_count() > 0,
                    t.live.col == 0
                );
                assert!(!t.live.waiting || t.live.col != 2);
                for s in &t.tags {
                    assert!(story.colors.contains_key(s));
                }
            }
        }
    }
    #[test]
    fn coordination_ends_before_the_wait_does() {
        let s = Story::load();
        let mr = s.at(0).1.iter().position(|t| t.id == "T11").unwrap();
        for (step, col, waiting) in [
            (0, 1, true),
            (3, 0, true),
            (4, 1, true),
            (5, 1, true),
            (6, 1, false),
        ] {
            let t = &s.at(step).1[mr];
            assert_eq!(t.id, "T11");
            assert_eq!((t.live.col, t.live.waiting), (col, waiting));
            assert_eq!(t.live.session, "W");
        }
        assert!(s.stale(mr, 3, 4));
        assert!(s.stale(mr, 0, 6));
        assert!(!s.stale(mr, 4, 6));
    }
    #[test]
    fn tag_intersection_and_stale_entry() {
        let story = Story::load();
        let filter = |tags: &[String]| story.at(0).1.iter().filter(|t| matches(t, tags)).count();
        assert_eq!(filter(&["ID-001".into()]), 3);
        assert_eq!(filter(&["ID-001".into(), "订单".into()]), 1);
        assert_eq!(filter(&["ID-00".into()]), 0);
        let order = index(&story, "T01");
        assert!(!story.stale(order, 0, 0));
        assert!(story.stale(order, 0, 1));
        assert!(story.stale(order, 0, 9));
        assert!(!story.stale(index(&story, "T02"), 0, 9));
        assert_eq!(story.at(1).1[order].live.session, "C");
    }
    #[test]
    fn progress_follows_same_binding_and_freezes_on_transfer() {
        let story = Story::load();
        let import = story.at(0).1.iter().position(|t| t.id == "T09").unwrap();
        let (latest, stale) = story.preview_status(import, 0, 7);
        assert!(!stale);
        assert_eq!(latest.next, "两条异常数据用例均已通过。");
        let (old, stale) = story.preview_status(index(&story, "T01"), 0, 1);
        assert!(stale);
        assert_eq!(old.session, "A");
    }
}
