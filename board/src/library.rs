//! Card placement lives beside the board's command and selection state.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Sheet {
    Options,
    Save(u64),
    Reply(u64),
    Trash(u64, bool),
    Check(u64),
    DiscardTags(bool),
    Limits,
}

pub(super) struct Library {
    pub view: &'static str,
    pub query: String,
    pub cursors: Vec<i64>,
    pub search: Entity<TagInput>,
    pub proof: Entity<TagInput>,
    pub answer: Entity<TagInput>,
    pub answer_id: Option<String>,
    pub sheet: Option<Sheet>,
    pub from_card: bool,
    pub undo: Option<Action>,
    pub feedback: Option<String>,
    pub scroll: ScrollHandle,
    pub generation: u64,
}

impl Library {
    pub fn new(cx: &mut Context<Board>) -> Self {
        let proof = cx.new(|cx| TagInput::editor(cx, "填写检查结果", 3));
        let answer = cx.new(|cx| TagInput::editor(cx, "填写回复，继续原来的任务…", 4));
        cx.observe(&answer, |_, _, cx| cx.notify()).detach();
        cx.observe(&proof, |_, _, cx| cx.notify()).detach();
        Self {
            view: "board",
            query: String::new(),
            cursors: vec![],
            search: cx.new(|cx| TagInput::editor(cx, "搜索标题、任务编号或标签", 1)),
            proof,
            answer,
            answer_id: None,
            sheet: None,
            from_card: false,
            undo: None,
            feedback: None,
            scroll: ScrollHandle::new(),
            generation: 0,
        }
    }
}

pub(super) fn label(view: &str) -> &'static str {
    match view {
        "archived" => "已归档",
        "trash" => "回收站",
        _ => "看板",
    }
}

pub(super) fn activity(ticket: &Ticket) -> String {
    let Some(card) = &ticket.card else {
        return String::new();
    };
    if card.unknown > 0 {
        format!("{} 个进程待确认", card.unknown)
    } else if card.running > 0 {
        format!("占用 {} 个名额", card.running)
    } else if ticket.sessions.iter().any(|s| s.active && !s.managed) {
        "手动打开的会话".into()
    } else {
        "未运行".into()
    }
}

impl Board {
    pub(super) fn go_view(&mut self, view: &'static str, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        self.select(None, cx);
        self.library.view = view;
        self.library.feedback = None;
        self.library.undo = None;
        self.library.query.clear();
        self.library.cursors.clear();
        self.library
            .search
            .update(cx, |input, cx| input.replace_all(String::new(), cx));
        self.refresh_view(cx);
    }

    fn refresh_view(&mut self, cx: &mut Context<Self>) {
        self.library.scroll.set_offset(Point::default());
        self.snapshot = None;
        self.sync = SyncState::Refreshing;
        self.poll(cx);
        cx.notify();
    }

    pub(super) fn run_search(&mut self, cx: &mut Context<Self>) {
        if self.library.view == "board" || self.selected.is_some() || self.pending.is_some() {
            return;
        }
        let Some(query) = self.library.search.read(cx).value() else {
            return;
        };
        if query.trim().len() > 512 {
            self.library.feedback = Some("关键词太长，请缩短后重试".into());
            cx.notify();
            return;
        }
        self.library.query = query.trim().into();
        self.library.cursors.clear();
        self.refresh_view(cx);
    }

    pub(super) fn placement_notice(
        &mut self,
        action: &Action,
        destination: String,
        revision: u64,
        cx: &mut Context<Self>,
    ) {
        let Action::Move {
            ticket,
            action: kind,
            ..
        } = action
        else {
            return;
        };
        self.library.sheet = None;
        self.select(None, cx);
        self.library.feedback = Some(match *kind {
            "cancel" => "已取消任务并移入回收站".into(),
            "restore" => format!("已还原到{}", label(&destination)),
            _ => format!("已移至{}", label(&destination)),
        });
        self.library.undo = (*kind == "archive").then(|| Action::Move {
            ticket: ticket.clone(),
            revision,
            action: "restore",
            event: uuid::Uuid::new_v4().to_string(),
        });
        if self.tickets().len() == 1 {
            self.library.cursors.pop();
        }
    }

    pub(super) fn views_bar(&self, cx: &Context<Self>) -> Div {
        let mut bar = row().gap(px(6.)).flex_shrink_0();
        if let Some(views) = self.snapshot.as_ref().and_then(|s| s.views.as_ref()) {
            for (view, count) in [
                ("board", views.board),
                ("archived", views.archived),
                ("trash", views.trash),
            ] {
                let current = self.library.view == view;
                bar = bar.child(
                    row()
                        .id(view)
                        .px(px(10.))
                        .h(px(30.))
                        .rounded(px(7.))
                        .bg(rgb(if current { 0xd9ede9 } else { 0xeef2f5 }))
                        .cursor_pointer()
                        .child(text(
                            format!("{}  {count}", label(view)),
                            13.,
                            if current { TEAL } else { MUTED },
                        ))
                        .on_click(cx.listener(move |b, _, _, cx| {
                            if !current {
                                b.go_view(view, cx)
                            }
                        })),
                );
            }
        } else if self.library.view != "board" {
            bar = bar.child(
                button("back-board", "回看板", None, true)
                    .on_click(cx.listener(|b, _, _, cx| b.go_view("board", cx))),
            );
        }
        if self.library.view != "board" {
            bar = bar
                .child(div().w(px(241.)).child(self.library.search.clone()))
                .child(
                    button("history-search", "查找", None, true)
                        .on_click(cx.listener(|b, _, _, cx| b.run_search(cx))),
                );
            if !self.library.query.is_empty() {
                bar = bar.child(
                    button("history-clear", "清空", None, true)
                        .on_click(cx.listener(|b, _, _, cx| b.go_view(b.library.view, cx))),
                );
            }
        }
        bar
    }

    pub(super) fn banner(&self, cx: &Context<Self>) -> Div {
        row()
            .gap(px(10.))
            .child(text(
                self.library.feedback.clone().unwrap_or_default(),
                13.,
                INK,
            ))
            .when_some(self.library.undo.clone(), |bar, action| {
                bar.child(
                    button("undo", "撤销", None, self.sync == SyncState::Current)
                        .on_click(cx.listener(move |b, _, _, cx| b.run(action.clone(), cx))),
                )
            })
            .child(
                button("dismiss-hint", "关闭", None, true).on_click(cx.listener(|b, _, _, cx| {
                    b.library.undo = None;
                    b.library.feedback = None;
                    cx.notify()
                })),
            )
    }

    pub(super) fn history_list(&self, cx: &Context<Self>) -> Div {
        let mut list = column()
            .id("history-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.library.scroll)
            .gap(px(7.));
        for t in self.tickets() {
            let Some(card) = &t.card else { continue };
            let id = t.id.clone();
            let moved = card
                .moved_at
                .and_then(chrono::DateTime::from_timestamp_millis)
                .map(|d| {
                    d.with_timezone(&chrono::Local)
                        .format("%Y-%m-%d %H:%M")
                        .to_string()
                })
                .unwrap_or_default();
            let dest = label(card.trash_origin.as_deref().unwrap_or("board"));
            list = list.child(
                row()
                    .id(SharedString::from(id.clone()))
                    .gap(px(14.))
                    .p(px(13.))
                    .flex_shrink_0()
                    .bg(rgb(0xffffff))
                    .rounded(px(9.))
                    .cursor_pointer()
                    .child(
                        column()
                            .min_w_0()
                            .flex_1()
                            .child(
                                text(t.title.clone(), 15., INK)
                                    .font_weight(FontWeight::BOLD)
                                    .truncate(),
                            )
                            .child(
                                text(format!("{}    {}", id, t.tags.join("  ·  ")), 12., MUTED)
                                    .truncate(),
                            ),
                    )
                    .child(text(
                        if t.state == "stopped" {
                            "已叫停"
                        } else {
                            "已交付"
                        },
                        13.,
                        TEAL,
                    ))
                    .child(text(format!("{moved} 移入 · 还原到{dest}"), 12., MUTED))
                    .child(self.more(t, cx))
                    .on_click(cx.listener(move |b, _, _, cx| b.select(Some(id.clone()), cx))),
            );
        }
        if self.tickets().is_empty() && self.sync == SyncState::Current {
            list = list.child(text("没有匹配的任务", 14., MUTED).mt(px(32.)).text_center());
        }
        let next = self.snapshot.as_ref().and_then(|s| s.views.as_ref()?.next);
        column().flex_1().min_h_0().gap(px(8.)).child(list).child(
            row()
                .gap(px(8.))
                .child(text(
                    if self.library.view == "trash" {
                        "还原后不会自动开始。"
                    } else {
                        "可从「⋯」还原任务。"
                    },
                    13.,
                    MUTED,
                ))
                .child(div().flex_1())
                .when(!self.library.cursors.is_empty(), |bar| {
                    bar.child(
                        button("history-prev", "上一页", None, true).on_click(cx.listener(
                            |b, _, _, cx| {
                                b.library.cursors.pop();
                                b.refresh_view(cx)
                            },
                        )),
                    )
                })
                .when_some(next, |bar, cursor| {
                    bar.child(
                        button("history-next", "下一页", None, true).on_click(cx.listener(
                            move |b, _, _, cx| {
                                b.library.cursors.push(cursor);
                                b.refresh_view(cx)
                            },
                        )),
                    )
                }),
        )
    }

    pub(super) fn more(&self, t: &Ticket, cx: &Context<Self>) -> Stateful<Div> {
        let id = t.id.clone();
        let enabled =
            self.sync == SyncState::Current && self.pending.is_none() && self.tag_draft.is_none();
        button(
            SharedString::from(format!("options-{id}")),
            "⋯",
            None,
            enabled,
        )
        .h(px(25.))
        .px(px(7.))
        .on_click(cx.listener(move |b, e: &ClickEvent, _, cx| {
            cx.stop_propagation();
            if enabled && e.click_count() == 1 {
                let direct = b.selected.is_none();
                b.select(Some(id.clone()), cx);
                b.library.from_card = direct;
                b.confirm_stop = None;
                b.library.sheet = Some(Sheet::Options);
                cx.notify()
            }
        }))
    }
    pub(super) fn open_check(
        &mut self,
        revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending.is_some() || self.sync != SyncState::Current {
            return;
        }
        self.library.sheet = Some(Sheet::Check(revision));
        self.library.proof.update(cx, |i, cx| {
            i.replace_all(String::new(), cx);
            i.focus(window)
        });
        cx.notify();
    }

    pub(super) fn request_close(
        &mut self,
        detail: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(draft) = &self.tag_draft {
            if self.pending.is_some() {
                return;
            }
            let raw = self.tag_input.read(cx).value();
            let before = draft
                .selected
                .and_then(|i| draft.tags.get(i))
                .map(String::as_str)
                .unwrap_or("");
            if raw != Some(before)
                || self
                    .tickets()
                    .iter()
                    .find(|t| Some(&t.id) == self.selected.as_ref())
                    .is_some_and(|t| t.tags != draft.tags)
            {
                self.library.sheet = Some(Sheet::DiscardTags(detail));
                cx.notify();
                return;
            }
            self.close_tag_editor(window, cx);
        }
        if detail {
            self.select(None, cx);
        }
    }

    fn move_button(
        &self,
        t: &Ticket,
        kind: &'static str,
        caption: &'static str,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let action = Action::Move {
            ticket: t.id.clone(),
            revision: t.revision,
            event: uuid::Uuid::new_v4().to_string(),
            action: kind,
        };
        let enabled =
            self.sync == SyncState::Current && self.pending.is_none() && action.available_for(t);
        button(
            kind,
            caption,
            Some(if matches!(kind, "cancel" | "trash") {
                AMBER
            } else {
                TEAL
            }),
            enabled,
        )
        .on_click(cx.listener(move |b, e: &ClickEvent, _, cx| {
            if enabled && e.click_count() == 1 {
                b.library.sheet = None;
                b.run(action.clone(), cx);
                cx.notify()
            }
        }))
    }
    pub(super) fn close_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.library.sheet = None;
        if self.library.from_card {
            self.select(None, cx)
        }
        self.library.from_card = false;
        self.focus.focus(window);
        cx.notify();
    }
    pub(super) fn sheet(&self, sheet: Sheet, cx: &Context<Self>) -> Div {
        let mut panel = column()
            .id("organize-dialog")
            .occlude()
            .w(px(535.))
            .max_w(relative(0.94))
            .max_h(relative(0.90))
            .overflow_y_scroll()
            .gap(px(13.))
            .p(px(22.))
            .bg(rgb(0xffffff))
            .rounded(px(13.))
            .shadow_lg();
        let enabled = self.sync == SyncState::Current && self.pending.is_none();
        let mut actions = row().gap(px(8.)).flex_wrap().justify_end();
        let title = match sheet {
            Sheet::Options => "任务操作",
            Sheet::Save(_) => "保存进度并退出？",
            Sheet::Reply(_) => "回复并继续",
            Sheet::Check(_) => "释放占用前，请先检查",
            Sheet::Trash(_, true) => "取消任务并移入回收站？",
            Sheet::Trash(_, false) => "移入回收站？",
            Sheet::DiscardTags(_) => "放弃未保存的标签修改？",
            Sheet::Limits => "并发上限",
        };
        panel = panel.child(text(title, 18., INK).font_weight(FontWeight::BOLD));
        if sheet == Sheet::Limits {
            if let Some(slots) = self
                .snapshot
                .as_ref()
                .and_then(|s| s.execution_limit.as_ref())
            {
                panel = panel.child(self.limit_control(slots, cx)).child(
                    text(
                        "调高可能立即开始排队任务。调低不会中断当前任务。",
                        13.,
                        MUTED,
                    )
                    .whitespace_normal(),
                );
            }
        } else if let Some(t) = self
            .tickets()
            .iter()
            .find(|t| Some(&t.id) == self.selected.as_ref())
        {
            let rev = t.revision;
            panel = panel.child(text(t.title.clone(), 16., INK).truncate());
            match sheet {
                Sheet::Save(v) if v == rev => {
                    if let Some(session) = t
                        .sessions
                        .iter()
                        .find(|s| s.terminal.as_ref().is_some_and(|u| u.can_save))
                    {
                        let action = terminal_action(t, session, true);
                        panel = panel
                            .child(
                                text(
                                    "退出后会释放名额。任务已占用的目录会保留，稍后可回来回复。",
                                    14.,
                                    INK,
                                )
                                .whitespace_normal(),
                            )
                            .child(
                                text(
                                    "只在没有工具运行、没有待处理的表单或审批时保存。",
                                    13.,
                                    MUTED,
                                )
                                .whitespace_normal(),
                            );
                        actions = actions.child(
                            button("save-session", "保存并退出", Some(TEAL), enabled).on_click(
                                cx.listener(move |b, e: &ClickEvent, _, cx| {
                                    if enabled && e.click_count() == 1 {
                                        b.library.sheet = None;
                                        b.run(action.clone(), cx);
                                        cx.notify()
                                    }
                                }),
                            ),
                        );
                    } else {
                        panel = panel.child(text(
                            "当前会话还不能退出，请先处理终端中的操作。",
                            14.,
                            AMBER,
                        ))
                    }
                }
                Sheet::Reply(v) if v == rev && t.state == "parked" => {
                    if let Some(saved) = t.saved.as_ref().filter(|p| p.status == "saved") {
                        if let Some(q) = t.questions().next() {
                            panel =
                                panel.child(text(q.summary.clone(), 14., INK).whitespace_normal());
                        }
                        if let Some(path) = &t.working_directory {
                            panel = panel.child(text(path.clone(), 12., MUTED).whitespace_normal());
                        }
                        let action = Action::Reply {
                            ticket: t.id.clone(),
                            revision: v,
                            checkpoint: saved.id.clone(),
                            answer: self
                                .library
                                .answer
                                .read(cx)
                                .value()
                                .unwrap_or_default()
                                .to_owned(),
                        };
                        let valid = enabled && action.available_for(t);
                        panel = panel.child(self.library.answer.clone()).child(
                            text(
                                "请确认项目没有意外变更。发送后会重新排队，在原会话继续。",
                                13.,
                                MUTED,
                            )
                            .whitespace_normal(),
                        );
                        actions = actions.child(
                            button("send-answer", "发送并继续", Some(TEAL), valid).on_click(
                                cx.listener(move |b, e: &ClickEvent, _, cx| {
                                    if valid && e.click_count() == 1 {
                                        b.library.sheet = None;
                                        b.run(action.clone(), cx);
                                        cx.notify()
                                    }
                                }),
                            ),
                        );
                    }
                }
                Sheet::DiscardTags(detail) => {
                    actions = actions.child(
                        button("discard-tags", "放弃修改", Some(AMBER), true).on_click(
                            cx.listener(move |b, _, w, cx| {
                                b.library.sheet = None;
                                b.close_tag_editor(w, cx);
                                if detail {
                                    b.select(None, cx)
                                }
                                cx.notify()
                            }),
                        ),
                    );
                }
                Sheet::Check(version)
                    if version == rev && t.card.as_ref().is_some_and(|c| c.can_reconcile) =>
                {
                    let value = self
                        .library
                        .proof
                        .read(cx)
                        .value()
                        .unwrap_or_default()
                        .trim();
                    let valid = enabled && !value.is_empty() && value.len() <= 8192;
                    let action = Action::Reconcile {
                        ticket: t.id.clone(),
                        revision: rev,
                        evidence: value.into(),
                    };
                    panel=panel.child(resource_details(&t.resource_claims))
                        .child(text("确认进程已退出、文件改动已检查。释放后，其他任务就能使用这些资源。",13.,AMBER).whitespace_normal())
                        .child(self.library.proof.clone());
                    actions =
                        actions.child(button("checked", "释放占用", Some(TEAL), valid).on_click(
                            cx.listener(move |b, _, _, cx| {
                                if valid {
                                    b.library.sheet = None;
                                    b.run(action.clone(), cx);
                                    cx.notify()
                                }
                            }),
                        ));
                }
                Sheet::Trash(version, cancel) if version == rev => {
                    panel = panel.child(
                        text(
                            if cancel {
                                "任务还没开始。还原后不会自动执行。"
                            } else {
                                "会话和项目文件都会保留，可从回收站还原。"
                            },
                            14.,
                            AMBER,
                        )
                        .whitespace_normal(),
                    );
                    actions = actions.child(if cancel {
                        self.move_button(t, "cancel", "移入回收站", cx)
                    } else {
                        self.move_button(t, "trash", "确认移入回收站", cx)
                    });
                }
                Sheet::Options => {
                    if let Some(card) = &t.card {
                        panel = panel.child(text(
                            if card.running + card.unknown > 0 {
                                activity(t)
                            } else {
                                t.headline(self.dispatch()).into()
                            },
                            13.,
                            MUTED,
                        ));
                        if !t.on_board() {
                            actions = actions.child(self.move_button(
                                t,
                                "restore",
                                if card.trash_origin.as_deref() == Some("archived") {
                                    "还原到已归档"
                                } else {
                                    "恢复到看板"
                                },
                                cx,
                            ));
                        } else if card.blocked.is_none() {
                            actions = actions.child(self.move_button(t, "archive", "归档", cx));
                        } else if !card.can_cancel {
                            panel = panel.child(
                                text(card.blocked.clone().unwrap_or_default(), 13., AMBER)
                                    .whitespace_normal(),
                            );
                            if card.can_reconcile {
                                actions = actions.child(
                                    button("reconcile", "检查占用", Some(TEAL), enabled).on_click(
                                        cx.listener(move |b, _, w, cx| b.open_check(rev, w, cx)),
                                    ),
                                );
                            }
                        }
                        let cancel = card.can_cancel;
                        if card.location != "trash" && (card.blocked.is_none() || cancel) {
                            actions = actions.child(
                                button(
                                    "to-trash",
                                    if cancel {
                                        "取消任务并移入回收站…"
                                    } else {
                                        "移入回收站…"
                                    },
                                    None,
                                    enabled,
                                )
                                .on_click(cx.listener(
                                    move |b, _, _, cx| {
                                        if enabled {
                                            b.library.sheet = Some(Sheet::Trash(rev, cancel));
                                            cx.notify()
                                        }
                                    },
                                )),
                            );
                        }
                    }
                    if t.on_board() && t.tags_revision.is_some() {
                        actions =
                            actions.child(button("edit-tags", "编辑标签", None, enabled).on_click(
                                cx.listener(move |b, _, w, cx| {
                                    if enabled {
                                        b.library.sheet = None;
                                        b.library.from_card = false;
                                        b.open_tag_editor(w, cx)
                                    }
                                }),
                            ));
                    }
                }
                _ => {
                    panel = panel.child(text("任务已更新，请重新打开", 14., AMBER));
                }
            }
        } else {
            panel = panel.child(text("任务已移出此列表", 14., AMBER))
        }
        let close = |b: &mut Board, w: &mut Window, cx: &mut Context<Board>| b.close_sheet(w, cx);
        panel = panel.child(
            actions.child(
                button(
                    "cancel-organize",
                    if matches!(sheet, Sheet::Trash(..)) {
                        "保留任务"
                    } else if matches!(sheet, Sheet::Options | Sheet::Limits) {
                        "返回"
                    } else {
                        "取消"
                    },
                    None,
                    true,
                )
                .on_click(cx.listener(move |b, _, w, cx| close(b, w, cx))),
            ),
        );
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("sheet-shade")
                    .occlude()
                    .absolute()
                    .inset_0()
                    .bg(rgba(0x152a405c))
                    .on_click(cx.listener(move |b, _, w, cx| close(b, w, cx))),
            )
            .child(panel)
    }
}

pub(super) fn terminal_action(t: &Ticket, session: &Session, save: bool) -> Action {
    Action::Terminal {
        ticket: t.id.clone(),
        session: session.id.clone(),
        revision: t.revision,
        save,
        instance: session
            .terminal
            .as_ref()
            .expect("visible terminal")
            .instance
            .clone(),
    }
}
pub(super) fn wait_label(since: i64) -> String {
    let mins = (chrono::Utc::now().timestamp() - since).max(0) / 60;
    match mins {
        0 => "刚刚".into(),
        1..=59 => format!("已等 {mins} 分钟"),
        60..=1439 => format!("已等 {} 小时", mins / 60),
        _ => format!("已等 {} 天", mins / 1440),
    }
}
