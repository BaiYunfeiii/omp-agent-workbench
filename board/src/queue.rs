use super::*;
use serde_json::json;

#[derive(Clone)]
pub(super) struct CardDrag {
    id: String,
    revision: u64,
    order: i64,
    lane: usize,
    pos: i64,
    title: String,
}

impl Render for CardDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        text(self.title.clone(), 14., INK)
            .truncate()
            .w(px(248.))
            .p(px(10.))
            .bg(rgb(0xffffff))
            .rounded(px(8.))
            .shadow_md()
            .border_1()
            .border_color(rgb(TEAL))
    }
}
impl CardDrag {
    pub(super) fn after(&self, pos: i64) -> bool {
        self.lane == 3 && pos > self.pos
    }
    fn change(
        &self,
        op: &'static str,
        anchor: Option<&str>,
        after: bool,
        message: Option<&str>,
    ) -> Action {
        Action::Queue {
            ticket: self.id.clone(),
            revision: self.revision,
            op,
            body: json!({
                "ticketId":self.id,"revision":self.revision,"orderRevision":self.order,"action":op,
                "anchor":anchor,"after":after,"text":message
            }),
        }
    }
}

pub(super) enum Prompt {
    Return(CardDrag, Option<String>),
    Capacity(Action, u64, u64),
    Continue(CardDrag, String),
}

impl Board {
    fn drag_info(&self, t: &Ticket) -> CardDrag {
        CardDrag {
            id: t.id.clone(),
            revision: t.revision,
            order: self.snapshot.as_ref().map_or(0, |s| s.order_revision),
            lane: t.lane(),
            pos: t.queue.as_ref().map_or(0, |p| p.pos),
            title: t.name().to_owned(),
        }
    }
    pub(super) fn handle(&self, t: &Ticket, cx: &Context<Self>) -> Stateful<Div> {
        let info = self.drag_info(t);
        let key = info.clone();
        div()
            .id(SharedString::from(format!("drag-{}", t.id)))
            .cursor_move()
            .tab_index(0)
            .text_color(rgb(MUTED))
            .text_size(px(17.))
            .px(px(3.))
            .rounded(px(4.))
            .hover(|s| s.bg(rgb(0xe8f2f1)))
            .focus(|s| s.bg(rgb(0xd9ede9)))
            .child("⠿")
            .on_click(|_, _, cx| cx.stop_propagation())
            .on_drag(info, |info, _, _, cx| cx.new(|_| info.clone()))
            .on_key_down(cx.listener(move |b, k: &KeyDownEvent, _, cx| {
                if key.lane == 3 && matches!(k.keystroke.key.as_str(), "up" | "down") {
                    b.shift(&key, k.keystroke.key == "down", cx);
                    cx.stop_propagation()
                }
            }))
    }
    fn shift(&mut self, item: &CardDrag, down: bool, cx: &mut Context<Self>) {
        let position = |t: &&Ticket| t.queue.as_ref().map_or(0, |q| q.pos);
        let nearby = self.tickets().iter().filter(|t| {
            t.lane() == 3
                && t.matches(&self.tags)
                && (!self.flow.occupied
                    || t.card.as_ref().is_some_and(|c| c.running + c.unknown > 0))
        });
        let target = if down {
            nearby
                .filter(|t| position(t) > item.pos)
                .min_by_key(position)
        } else {
            nearby
                .filter(|t| position(t) < item.pos)
                .max_by_key(position)
        };
        if let Some(t) = target {
            self.immediate(item.change("move", Some(&t.id), down, None), cx)
        }
    }
    pub(super) fn drop_on(
        &mut self,
        item: &CardDrag,
        anchor: Option<(&str, i64)>,
        cx: &mut Context<Self>,
    ) {
        if self.queue_dialog.is_some()
            || self.pending.is_some()
            || anchor.is_some_and(|a| a.0 == item.id)
        {
            return;
        }
        let after = item.lane == 3 && anchor.is_some_and(|a| a.1 > item.pos);
        let id = anchor.map(|a| a.0);
        match item.lane {
            0 => self.immediate(item.change("returnWaiting", id, false, None), cx),
            1 => {
                self.queue_dialog = Some(Prompt::Return(item.clone(), id.map(str::to_owned)));
                cx.notify()
            }
            3 => self.immediate(item.change("move", id, after, None), cx),
            _ => {}
        }
    }
    pub(super) fn prioritize(&mut self, item: &CardDrag, cx: &mut Context<Self>) {
        if item.lane != 3 {
            return;
        }
        let Some(t) = self.tickets().iter().find(|t| t.id == item.id) else {
            return;
        };
        if t.deferred() || t.paused == Some(true) {
            let id = t.id.clone();
            let check = t.card.as_ref().is_some_and(|c| c.can_reconcile);
            let config =
                t.needs_config(self.dispatch()) || (t.state == "clarify" && !t.can_discuss());
            if check || config || t.has_failure() || t.deferred() {
                self.select(Some(id), cx);
                if config {
                    self.show_tab("config", cx);
                }
            } else {
                self.library.feedback = Some("请先点「加入排队」。".into());
            }
            cx.notify();
            return;
        }
        self.immediate(item.change("prioritize", None, false, None), cx);
    }
    pub(super) fn open_ended_editor(&mut self, t: &Ticket, w: &mut Window, cx: &mut Context<Self>) {
        let cwd = t
            .working_directory
            .clone()
            .or_else(|| t.sessions.last().map(|v| v.cwd.clone()))
            .unwrap_or_else(|| "默认工作目录".into());
        let text = self
            .vault
            .get(&t.id)
            .map(|v| v.text.clone())
            .unwrap_or_default();
        self.resume_task_input(&t.id, text, cx);
        self.queue_dialog = Some(Prompt::Continue(self.drag_info(t), cwd));
        self.next_text.read(cx).focus(w);
        cx.notify()
    }

    fn resume_task_input(&mut self, id: &str, text: String, cx: &mut Context<Self>) {
        let images = self
            .vault
            .get(id)
            .map(|d| d.images.clone())
            .unwrap_or_default();
        let instance = self.vault.instance().unwrap_or_default();
        self.next_text.update(cx, |v, cx| {
            v.resume_text(text, cx);
            v.task_images(instance, &images, cx)
        });
    }

    pub(super) fn queue_edit(
        &self,
        cx: &App,
    ) -> Result<Option<(String, Option<drafts::Draft>)>, &'static str> {
        let Some(Prompt::Continue(item, cwd)) = &self.queue_dialog else {
            return Ok(None);
        };
        let text = self
            .next_text
            .read(cx)
            .value()
            .ok_or("请先完成输入法选字。")?;
        if self.next_text.read(cx).importing() {
            return Err("图片正在保存，请稍后再试。");
        }
        let images = self.next_text.read(cx).image_ids();
        let value = (!text.trim().is_empty() || !images.is_empty()).then(|| {
            let mut value = self
                .vault
                .get(&item.id)
                .cloned()
                .unwrap_or_else(|| drafts::Draft {
                    cwd: Some(cwd.clone()),
                    ended: true,
                    revision: Some(item.revision),
                    ..Default::default()
                });
            value.text = text.to_owned();
            value.images = images;
            value
        });
        Ok(Some((item.id.clone(), value)))
    }
    pub(super) fn new_conversation(&self, t: &Ticket, cx: &Context<Self>) -> Stateful<Div> {
        let item = self.drag_info(t);
        let enabled =
            self.sync == SyncState::Current && self.pending.is_none() && self.tag_draft.is_none();
        let can_open = t.conversation().is_some();
        let label = "另开会话";
        let cwd = t
            .working_directory
            .clone()
            .or_else(|| t.sessions.last().map(|s| s.cwd.clone()))
            .unwrap_or_else(|| "默认工作目录".into());

        button(
            SharedString::from(format!("new-{}", item.id)),
            label,
            if can_open { None } else { Some(TEAL) },
            enabled,
        )
        .on_click(cx.listener(move |b, e: &ClickEvent, w, cx| {
            cx.stop_propagation();
            if enabled && e.click_count() == 1 {
                if b.vault.instance().is_none() || b.vault.get(&item.id).is_some_and(|d| d.in_doubt)
                {
                    b.show_drafts(cx);
                    return;
                }
                let body = b
                    .vault
                    .get(&item.id)
                    .map(|d| d.text.clone())
                    .unwrap_or_default();
                b.resume_task_input(&item.id, body, cx);
                b.queue_dialog = Some(Prompt::Continue(item.clone(), cwd.clone()));
                b.next_text.read(cx).focus(w);
                cx.notify()
            }
        }))
    }
    pub(super) fn queue_buttons(&self, t: &Ticket, detail: bool, cx: &Context<Self>) -> Div {
        let item = self.drag_info(t);
        let enabled = self.sync == SyncState::Current && self.pending.is_none();
        let Some(q) = &t.queue else {
            return self.live_actions(t, cx);
        };
        let mut line = row().gap(px(5.)).items_center().justify_end().flex_wrap();
        let action = |op, label, primary| {
            self.act_button(
                t,
                op,
                label,
                item.change(op, None, false, None),
                primary,
                cx,
            )
        };
        if t.ended() {
            if q.next {
                line = line.child(action("cancelNext", "撤回排队", false))
            }
            if t.card
                .as_ref()
                .is_some_and(|c| c.can_reconcile || c.unknown > 0)
            {
                if !detail || t.card.as_ref().is_some_and(|c| c.can_reconcile) {
                    line = line.child(self.live_actions(t, cx))
                }
                return line;
            }
            if q.next {
                return line;
            }
            let can_open = t.reopen.is_some() || q.inspecting || t.accepted();
            if let Some(open) = t.conversation()
                && can_open
            {
                if !detail {
                    return line.child(self.act_button(t, "continue", "打开会话", open, true, cx));
                }
                if q.inspecting || t.working_directory.is_none() {
                    return line;
                }
            }
            return if detail {
                line
            } else {
                line.child(self.new_conversation(t, cx))
            };
        }
        if t.lane() == 3 {
            if detail {
                for (down, label) in [(false, "上移"), (true, "下移")] {
                    let data = item.clone();
                    line = line.child(
                        button(label, label, None, enabled)
                            .on_click(cx.listener(move |b, _, _, cx| b.shift(&data, down, cx))),
                    );
                }
            }
            if !t.deferred() && t.paused != Some(true) && t.held_head().is_none() {
                line = line.child(if q.mode == "manual" {
                    action("auto", "加入排队", true)
                } else {
                    action("manual", "改为手动", false)
                });
            }
        } else {
            let drag = item.clone();
            line = line.child(
                button(
                    SharedString::from(format!("back-{}", t.id)),
                    "放回",
                    None,
                    enabled,
                )
                .on_click(cx.listener(move |b, e: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    if enabled && e.click_count() == 1 {
                        b.drop_on(&drag, None, cx)
                    }
                })),
            )
        }
        line = line.child(div().flex_1());
        if detail {
            if t.card.as_ref().is_some_and(|c| c.can_reconcile) {
                line = line.child(self.task_button(t, "check", "检查占用", true, cx))
            } else if t.paused == Some(true) && !t.needs_config(self.dispatch()) && self.dispatch()
            {
                line = line.child(self.act_button(
                    t,
                    "resume",
                    "加入排队",
                    Action::Resume {
                        ticket: t.id.clone(),
                        revision: t.revision,
                    },
                    true,
                    cx,
                ))
            }
        } else if t.lane() != 3 || t.deferred() || t.paused == Some(true) {
            line = line.child(self.live_actions(t, cx))
        }
        line.child(action("finish", "完成", t.has_reply()))
    }
    pub(super) fn dismiss_queue(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.save_edit(cx).is_err() {
            cx.notify();
            return;
        }
        self.queue_dialog = None;
        self.focus.focus(w);
        if self.flow.quick {
            self.select(None, cx)
        }
        cx.notify()
    }
    pub(super) fn queue_prompt(&self, prompt: &Prompt, cx: &Context<Self>) -> Div {
        let mut box_ = column()
            .rounded(px(14.))
            .shadow_lg()
            .bg(rgb(0xffffff))
            .p(px(22.))
            .gap(px(13.))
            .w(px(446.))
            .max_w_full();
        let mut actions = row().justify_end().gap(px(8.)).flex_wrap().child(
            button(
                "back-cancel",
                if matches!(prompt, Prompt::Continue(..)) {
                    "收起"
                } else {
                    "取消"
                },
                None,
                true,
            )
            .on_click(cx.listener(|b, _, w, cx| b.dismiss_queue(w, cx))),
        );
        let confirm = |key, label, action: Action, primary| {
            let ready = self.pending.is_none()
                && self.sync == SyncState::Current
                && self.snapshot.as_ref().is_some_and(|s| action.available(s));
            button(key, label, if primary { Some(TEAL) } else { None }, ready).on_click(
                cx.listener(move |b, e: &ClickEvent, w, cx| {
                    if ready && e.click_count() == 1 {
                        if let Action::Queue {
                            op: "continue",
                            ticket,
                            ..
                        } = &action
                        {
                            if b.save_edit(cx).is_err() || b.vault.mark(ticket, None).is_err() {
                                cx.notify();
                                return;
                            }
                        }
                        b.queue_dialog = None;
                        b.focus.focus(w);
                        b.immediate(action.clone(), cx);
                        cx.notify()
                    }
                }),
            )
        };
        let heading = |v| text(v, 18., INK).font_weight(FontWeight::BOLD);
        match prompt {
            Prompt::Return(item, anchor) => {
                box_ = box_
                    .child(heading("轮到它时，自动执行吗？"))
                    .child(text(item.title.clone(), 14., INK).truncate())
                    .child(
                        text(
                            "本轮会先收尾。选「暂不执行」后，可随时加入排队。",
                            13.,
                            MUTED,
                        )
                        .whitespace_normal(),
                    );
                actions = actions
                    .child(confirm(
                        "later",
                        "暂不执行",
                        item.change("returnManual", anchor.as_deref(), false, None),
                        false,
                    ))
                    .child(confirm(
                        "auto",
                        "按顺序自动执行",
                        item.change("returnAuto", anchor.as_deref(), false, None),
                        true,
                    ))
            }
            Prompt::Capacity(action, used, limit) => {
                let title = self
                    .tickets()
                    .iter()
                    .find(|t| Some(t.id.as_str()) == action.ticket())
                    .map(|t| t.name().to_owned())
                    .unwrap_or_default();
                let title = if let Action::Reopen { session, .. } = action {
                    format!("会话 {} · {title}", short_id(session))
                } else {
                    title
                };
                box_ = box_
                    .child(heading("会话数量已达上限"))
                    .child(text(title, 14., INK).truncate())
                    .child(text(
                        format!("当前占用 {used}/{limit}   →   打开后 {}/{limit}", used + 1),
                        16.,
                        AMBER,
                    ))
                    .child(text("仅这一次。自动派工的上限保持不变。", 13., MUTED));
                actions = actions.child(confirm("exceed", "仍然打开", action.clone(), true))
            }
            Prompt::Continue(item, cwd) => {
                box_ = box_
                    .child(heading("在原卡继续"))
                    .child(text(item.title.clone(), 14., INK).truncate())
                    .child(text("新开会话，只发送这次的要求。", 14., MUTED))
                    .child(text(cwd.clone(), 13., MUTED).whitespace_normal())
                    .child(self.next_text.clone());
                let draft = self.next_text.read(cx).value().unwrap_or_default().trim();
                if let Some(error) = self.vault.error {
                    box_ = box_
                        .child(text(error, 13., AMBER).whitespace_normal())
                        .when(self.vault.dirty(), |b| b.child(self.rescue(cx)))
                }
                if let Some(saved) = self.vault.get(&item.id) {
                    if !saved.ended
                        || saved.revision != Some(item.revision)
                        || saved.cwd.as_ref() != Some(cwd)
                    {
                        box_ = box_.child(text("原工单有变化，确认后才会加入排队。", 13., AMBER));
                    }
                    let key = item.id.clone();
                    actions = actions.child(button("drop-local", "放弃草稿", None, true).on_click(
                        cx.listener(move |b, _, _, cx| {
                            b.forget_draft(key.clone(), cx);
                            if b.vault.get(&key).is_none() {
                                b.queue_dialog = None;
                                b.show_drafts(cx)
                            }
                        }),
                    ));
                }
                let enabled = !draft.is_empty()
                    && draft.len() <= 32000
                    && self.next_text.read(cx).images_ready();
                if enabled {
                    let mut action = item.change("continue", None, false, Some(draft));
                    let images = self.next_text.read(cx).image_ids();
                    if let Action::Queue { body, .. } = &mut action
                        && !images.is_empty()
                    {
                        body["images"] = json!(images);
                    }
                    actions = actions.child(confirm("send-new", "加入排队", action, true))
                } else {
                    actions = actions.child(button("send-new", "加入排队", Some(TEAL), false))
                }
            }
        }
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .id("backdrop")
                    .bg(rgba(0x122e4066))
                    .on_click(cx.listener(|b, _, w, cx| b.dismiss_queue(w, cx))),
            )
            .child(box_.child(actions).id("queue-dialog").occlude())
    }
}
