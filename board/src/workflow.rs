//! State-specific shortcuts and the single task inspector.
use super::*;
use serde_json::{Value, json};
use std::collections::HashMap;
use uuid::Uuid;

#[derive(Default)]
pub(super) struct Workflow {
    pub tab: &'static str,
    pub restore: Option<(String, Action)>,
    pub form: Option<(&'static str, u64)>,
    drafts: HashMap<String, Entity<TagInput>>,
    nonce: Option<Uuid>,
    info: Option<Result<Value, Problem>>,
    round: usize,
    technical: bool,
    include: bool,
    pub occupied: bool,
    pub last_hint: Option<i64>,
    pub quick: bool,
    pub selection: Option<Selection>,
}
pub(super) struct Selection {
    key: String,
    content: String,
    start: usize,
    end: usize,
}
impl Workflow {
    #[cfg(windows)]
    pub fn unsent(&self, cx: &App) -> bool {
        self.drafts.iter().any(|(k, v)| {
            k.contains("/revise/") && v.read(cx).value().is_none_or(|s| !s.trim().is_empty())
        })
    }
    pub fn new() -> Self {
        Self {
            tab: "task",
            ..Default::default()
        }
    }
    pub fn clear(&mut self) {
        self.tab = "task";
        self.restore = None;
        self.form = None;
        self.technical = false;
        self.include = false;
        self.info = None;
        self.nonce = None;
        self.round = 0;
        self.selection = None;
        self.quick = false;
    }
    fn info(&self) -> Option<&Value> {
        self.info.as_ref()?.as_ref().ok()
    }
    pub fn selected_text(&self) -> Option<&str> {
        let s = self.selection.as_ref()?;
        if s.start == s.end {
            return None;
        }
        s.content.get(s.start.min(s.end)..s.end.max(s.start))
    }
    pub fn done(&mut self, id: &str, operation: &str) {
        self.form = None;
        if matches!(
            operation,
            "revise" | "reviseExit" | "accept" | "acceptExit" | "abandon"
        ) {
            self.drafts
                .retain(|k, _| !k.starts_with(&format!("{id}/revise/")));
        }
        self.tab = "task";
        self.info = None;
    }
}
pub(super) fn caption(op: &str) -> &'static str {
    match op {
        "accept" | "acceptExit" => "已验收",
        "revise" | "reviseExit" => "修改意见已提交，原成果已保留",
        "defer" => "已安排空闲后退出",
        "leave" => "已请求结束会话，保留成果",
        "cancelExit" => "已撤回退出请求",
        "abandon" => "已停止，成果未计为验收",
        "withdraw" => "已撤回排队的会话，当前会话不受影响。",
        "interrupt" => "正在中断本次会话，请核对改动",
        "retry" => "已在原卡重新排队",
        "recheck" => "进程已退出，请核对改动。",
        _ => "已处理",
    }
}
fn time(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_default()
}
fn val<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
fn decision(v: &str) -> &str {
    match v {
        "dispatch" => "交给 Worker 处理",
        "research" => "调研",
        "implement" => "实施并验证",
        "clarify" => "先问你",
        "failed" => "分派失败",
        "superseded" => "依据已更新，本轮未采用",
        "unknown" => "状态未确认",
        "stopped" => "已停止",
        "" => "等待返回",
        _ => v,
    }
}
fn draft_key(t: &Ticket, kind: &str, flow: &Workflow) -> String {
    let id = if kind == "expected" {
        flow.info()
            .and_then(|info| info["rounds"].get(flow.round))
            .and_then(|round| round["id"].as_i64())
            .unwrap_or(0)
    } else {
        t.delivery.as_ref().map_or(0, |d| d.id)
    };
    format!("{}/{}/{}", t.id, kind, id)
}
fn target(t: &Ticket) -> Option<&Session> {
    t.reviewing_session()
}
fn review_action(
    t: &Ticket,
    op: &'static str,
    input: Option<&str>,
    config: Option<&str>,
) -> Action {
    Action::Review {
        ticket: t.id.clone(),
        revision: t.revision,
        operation: op,
        body: json!({"ticketId":t.id,"eventId":Uuid::new_v4().to_string(),"action":op,"revision":t.revision,
        "delivery":t.delivery.as_ref().map(|d|d.id),"text":input,"instance":target(t).map(|s|&s.instance),"config":config}),
    }
}
fn round_note(r: &Value, expected: &str, include: bool) -> String {
    let mut msg = format!(
        "OMP 工作台 · 分派记录\n来源 {}\n建议 {}\n决定 {}\n独立验证配置 {}\n本人决定版本 {}",
        val(r, "scope"),
        val(r, "proposal"),
        val(r, "outcome"),
        r["hasVerifier"],
        r["decisionRevision"]
    );
    if include {
        msg += &format!(
            "\n任务要求 {}\nRouter 理由 {}",
            val(r, "request"),
            val(r, "reason")
        )
    }
    if !expected.is_empty() {
        msg += &format!("\n我的预期 {expected}")
    }
    msg
}
impl Board {
    pub(super) fn selectable(
        &self,
        id: impl Into<String>,
        v: impl Into<String>,
        size: f32,
        color: u32,
        cx: &Context<Self>,
    ) -> Div {
        let id = id.into();
        let content = v.into();
        let mut styled = StyledText::new(content.clone());
        if let Some(s) = &self.flow.selection
            && s.key == id
            && s.content == content
            && s.start != s.end
        {
            let r = s.start.min(s.end)..s.start.max(s.end);
            styled = styled.with_highlights([(
                r,
                HighlightStyle {
                    background_color: Some(rgb(0xbde6f6).into()),
                    ..Default::default()
                },
            )]);
        }
        let layout = styled.layout().clone();
        let drag_layout = layout.clone();
        let drag_id = id.clone();
        div()
            .text_size(px(size))
            .text_color(rgb(color))
            .cursor(CursorStyle::IBeam)
            .child(styled)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |b, e: &MouseDownEvent, w, cx| {
                    let at = layout
                        .index_for_position(e.position)
                        .unwrap_or_else(|i| i)
                        .min(content.len());
                    b.focus.focus(w);
                    let (start, end) = if e.click_count > 1 {
                        (0, content.len())
                    } else {
                        (at, at)
                    };
                    b.flow.selection = Some(Selection {
                        key: id.clone(),
                        content: content.clone(),
                        start,
                        end,
                    });
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |b, e: &MouseMoveEvent, _, cx| {
                if e.pressed_button == Some(MouseButton::Left)
                    && let Some(s) = &mut b.flow.selection
                    && s.key == drag_id
                {
                    s.end = drag_layout
                        .index_for_position(e.position)
                        .unwrap_or_else(|i| i)
                        .min(s.content.len());
                    cx.notify()
                }
            }))
    }
    pub(super) fn copy_button(
        &self,
        id: impl Into<ElementId>,
        label: &'static str,
        value: String,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        button(id, label, None, true)
            .h(px(26.))
            .px(px(8.))
            .on_click(cx.listener(move |b, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
                if b.selected.is_some() {
                    b.notice = Some(("已复制".into(), false))
                } else {
                    b.library.feedback = Some("已复制卡片文字".into())
                }
                cx.notify();
            }))
    }
    pub(super) fn copy_card(&self, t: &Ticket, cx: &Context<Self>) -> Stateful<Div> {
        let mut lines = vec![t.title.clone(), t.headline(self.dispatch()).to_string()];
        let request = t.instruction.as_ref().unwrap_or(&t.text);
        if request != &t.title {
            lines.push(request.clone())
        }
        for q in t.questions() {
            lines.push(q.summary.clone())
        }
        if let Some(v) = t.delivery.as_ref().and_then(|d| d.summary.as_ref()) {
            lines.push(v.clone())
        }
        self.copy_button(
            SharedString::from(format!("copy-{}", t.id)),
            "复制",
            lines.join("\n"),
            cx,
        )
    }
    pub(super) fn immediate(&mut self, a: Action, cx: &mut Context<Self>) {
        if self.pending.is_some() || self.sync != SyncState::Current {
            return;
        }
        let card = self.selected.is_none();
        if card {
            self.select(a.ticket().map(String::from), cx);
            self.library.feedback = None;
            self.flow.quick = true
        }
        self.run(a, cx);
        if card && self.pending.is_none() {
            self.select(None, cx)
        }
    }
    fn act_button(
        &self,
        t: &Ticket,
        op: &str,
        label: &'static str,
        action: Action,
        primary: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let enabled =
            self.sync == SyncState::Current && self.pending.is_none() && action.available_for(t);
        let label = if self.pending.as_ref() == Some(&action) {
            match action {
                Action::Review {
                    operation: "discuss",
                    ..
                }
                | Action::Reopen { .. }
                | Action::Terminal { .. }
                | Action::Open { .. } => "正在打开…",
                Action::Review {
                    operation: "accept" | "acceptExit",
                    ..
                } => "正在完成…",
                _ => label,
            }
        } else {
            label
        };
        button(
            SharedString::from(format!("{}-{op}", t.id)),
            label,
            primary.then_some(TEAL),
            enabled,
        )
        .on_click(cx.listener(move |b, e: &ClickEvent, _, cx| {
            cx.stop_propagation();
            if enabled && e.click_count() == 1 {
                b.immediate(action.clone(), cx)
            }
        }))
    }
    pub(super) fn discuss_button(&self, t: &Ticket, cx: &Context<Self>) -> Stateful<Div> {
        self.command(t, "discuss", "打开会话", true, cx)
    }
    fn command(
        &self,
        t: &Ticket,
        op: &'static str,
        label: &'static str,
        primary: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        self.act_button(t, op, label, review_action(t, op, None, None), primary, cx)
    }
    pub(super) fn task_button(
        &self,
        t: &Ticket,
        mode: &'static str,
        label: &'static str,
        primary: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let id = t.id.clone();
        let rev = t.revision;
        let enabled = self.pending.is_none()
            && (self.sync == SyncState::Current
                || matches!(mode, "task" | "route" | "tools" | "history"));
        button(
            SharedString::from(format!("show-{id}-{mode}")),
            label,
            primary.then_some(TEAL),
            enabled,
        )
        .on_click(cx.listener(move |b, e: &ClickEvent, w, cx| {
            cx.stop_propagation();
            if !enabled || e.click_count() != 1 {
                return;
            }
            b.select(Some(id.clone()), cx);
            if mode == "check" {
                b.open_check(rev, w, cx);
                return;
            }
            if mode == "cancel" {
                b.library.sheet = Some(Sheet::Trash(rev, true));
                cx.notify();
                return;
            }
            b.show_tab(
                if mode == "route-refresh" {
                    "route"
                } else {
                    mode
                },
                cx,
            );
        }))
    }
    pub(super) fn show_tab(&mut self, mode: &'static str, cx: &mut Context<Self>) {
        self.flow.tab = mode;
        self.flow.restore = None;
        self.flow.round = 0;
        self.flow.form = None;
        self.flow.technical = false;
        self.flow.include = false;
        self.flow.selection = None;
        self.confirm_stop = None;
        self.notice = None;
        self.detail_scroll.set_offset(Point::default());
        self.flow.nonce = None;
        cx.notify();
        if !matches!(mode, "route" | "history" | "config") {
            return;
        }
        let (Some(id), Some(client)) = (self.selected.clone(), self.client.clone()) else {
            return;
        };
        let nonce = Uuid::new_v4();
        self.flow.nonce = Some(nonce);
        self.flow.info = None;
        let executor = cx.background_executor().clone();
        cx.spawn(async move |b, cx| {
            let info = executor.spawn(async move { client.inspect(&id) }).await;
            let _ = b.update(cx, |b, cx| {
                if b.flow.nonce == Some(nonce) {
                    b.flow.info = Some(info);
                    cx.notify()
                }
            });
        })
        .detach();
    }
    pub(super) fn quick_actions(&self, t: &Ticket, cx: &Context<Self>) -> Div {
        let mut bar = row().flex_wrap().gap(px(6.)).justify_end();
        let Some(c) = &t.card else { return bar };
        if c.can_reconcile {
            return bar.child(self.task_button(t, "check", "检查占用", true, cx));
        }
        if c.unknown > 0 {
            return bar.child(self.task_button(t, "task", "核对进程", true, cx));
        }
        if t.state == "delivered" && t.on_board() && t.paused == Some(true) {
            return bar.child(self.act_button(
                t,
                "continue",
                "继续任务",
                Action::Resume {
                    ticket: t.id.clone(),
                    revision: t.revision,
                },
                true,
                cx,
            ));
        }
        if t.queued_sessions > 0 && t.state == "delivered" {
            return bar.child(self.task_button(t, "route", "分派记录", false, cx));
        }
        if t.pending_review() || t.accepted() {
            if let Some(open) = t.conversation() {
                bar = bar.child(self.act_button(
                    t,
                    "conversation",
                    "打开会话",
                    open,
                    !t.pending_review(),
                    cx,
                ));
                if let Some(op) = t.completion() {
                    bar = bar.child(self.command(t, op, "完成", true, cx));
                }
                return bar;
            }
            if t.accepted() && c.blocked.is_none() {
                return bar.child(self.move_button(t, "archive", "归档", cx));
            }
        }
        if t.pending_review() {
            bar = bar.child(self.task_button(t, "task", "查看成果", false, cx));
            if let Some(op) = t.completion() {
                bar = bar.child(self.command(t, op, "完成", true, cx))
            }
            return bar;
        }
        if c.blocked.is_none() {
            return bar.child(self.move_button(t, "archive", "归档", cx));
        }
        if t.state == "stopped" {
            return bar;
        }
        if c.can_cancel {
            bar = bar.child(self.task_button(t, "cancel", "取消任务", false, cx))
        }
        if t.saved.as_ref().is_some_and(|s| s.status == "saved") {
            return if let Some(a) = t.conversation() {
                bar.child(self.act_button(t, "conversation", "打开会话", a, true, cx))
            } else if c.running == 0 {
                bar.child(self.task_button(t, "task", "查看恢复条件", true, cx))
            } else {
                bar
            };
        }
        if t.saved.is_some() {
            return bar;
        }
        if t.questions().count() == 1
            && let Some((s, q)) = t
                .sessions
                .iter()
                .find_map(|s| s.questions.first().map(|q| (s, q)))
            && s.active
        {
            let a = Action::Open {
                ticket: t.id.clone(),
                session: s.id.clone(),
                question: q.id.clone(),
                version: q.version,
            };
            return bar.child(self.act_button(
                t,
                "answer",
                match q.kind.as_str() {
                    "approval" => "去审批",
                    "ask" => "去填表",
                    _ => "打开会话",
                },
                a,
                true,
                cx,
            ));
        }
        if t.questions().next().is_some() {
            return bar.child(self.task_button(t, "task", "查看问题", true, cx));
        }
        if t.state == "clarify" && t.paused != Some(true) {
            if t.can_discuss() {
                return bar.child(self.discuss_button(t, cx));
            }
            if t.working_directory.is_some() {
                return bar.child(self.task_button(t, "config", "检查配置", true, cx));
            }
            return bar.child(self.task_button(t, "route", "分派记录", false, cx));
        }
        if c.first_start && c.resume_blocked.is_none() && self.dispatch() {
            return bar.child(self.act_button(
                t,
                "start",
                "开始任务",
                Action::Resume {
                    ticket: t.id.clone(),
                    revision: t.revision,
                },
                true,
                cx,
            ));
        }
        if t.state == "routing" {
            return bar.child(self.task_button(t, "route", "分派记录", false, cx));
        }
        if t.sessions.iter().filter(|s| s.terminal.is_some()).count() == 1
            && let Some(s) = t.sessions.iter().find(|s| s.terminal.is_some())
        {
            return bar.child(self.act_button(
                t,
                "terminal",
                "打开会话",
                library::terminal_action(t, s, false),
                false,
                cx,
            ));
        }
        bar
    }

    fn form_button(
        &self,
        t: &Ticket,
        mode: &'static str,
        label: &'static str,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let draft = draft_key(t, mode, &self.flow);
        let rev = t.revision;
        let enabled = self.pending.is_none() && self.sync == SyncState::Current;
        button(
            SharedString::from(format!("edit-{mode}")),
            label,
            None,
            enabled,
        )
        .when(matches!(mode, "interrupt" | "abandon"), |b| {
            b.text_color(rgb(0xa53024))
        })
        .on_click(cx.listener(move |b, e: &ClickEvent, w, cx| {
            if !enabled || e.click_count() != 1 {
                return;
            }
            b.flow.form = Some((mode, rev));
            b.flow.include = false;
            if matches!(mode, "revise" | "expected") {
                let editor = b
                    .flow
                    .drafts
                    .entry(draft.clone())
                    .or_insert_with(|| {
                        cx.new(|cx| {
                            TagInput::editor(
                                cx,
                                if mode == "revise" {
                                    "写下需要修改或补充的内容"
                                } else {
                                    "希望这次怎样分派？"
                                },
                                3,
                            )
                        })
                    })
                    .clone();
                editor.read(cx).focus(w);
            }
            cx.notify();
        }))
    }
    fn form_view(&self, t: &Ticket, mode: &'static str, rev: u64, cx: &Context<Self>) -> Div {
        let expected = mode == "expected";
        let enabled = self.sync == SyncState::Current
            && self.pending.is_none()
            && (expected || rev == t.revision);
        let (msg, label) = match mode {
            "revise" if t.scope.as_deref() == Some("manual") => {
                ("修改意见留在原卡。请在手动会话继续。", "提交修改意见")
            }
            "revise" => ("修改后仍需你验收。原卡保留已提交的成果。", "提交修改意见"),
            "interrupt" => (
                "只中断本次受管会话。文件可能不完整，退出后请检查改动。",
                "确认中断",
            ),
            "abandon" if t.scope.as_deref() == Some("manual") => (
                "结束跟进，成果未验收。手动打开的终端仍由你管理。",
                "确认结束跟进",
            ),
            "abandon" => ("停止后保留已有成果，不计为完成。", "确认停止"),
            "retry" => (
                "只重新分派当前任务。若配置已变，将使用上方列出的当前配置和权限。",
                "确认重新分派",
            ),
            _ => ("只复制对照信息，不改变分派规则。", "复制对照记录"),
        };
        let mut form = column()
            .p(px(11.))
            .gap(px(7.))
            .flex_shrink_0()
            .rounded(px(8.))
            .bg(rgb(0xf4f7f9))
            .child(
                text(
                    if enabled || self.pending.is_some() {
                        msg
                    } else {
                        "任务已变化，请取消后重新检查。"
                    },
                    13.,
                    MUTED,
                )
                .whitespace_normal(),
            );
        let input = self
            .flow
            .drafts
            .get(&draft_key(t, mode, &self.flow))
            .cloned();
        if let Some(editor) = &input {
            form = form.child(editor.clone())
        }
        let include = self.flow.include;
        let mut actions = row().gap(px(8.)).flex_wrap().justify_end();
        if expected {
            if let Some(round) = self
                .flow
                .info()
                .and_then(|info| info["rounds"].get(self.flow.round))
            {
                form = form.child(text(
                    format!(
                        "对应分派时间　{}",
                        time(round["started"].as_i64().unwrap_or(0))
                    ),
                    12.,
                    MUTED,
                ));
            }
            actions = actions.child(
                button(
                    "include-text",
                    if include {
                        "✓ 附上要求和理由"
                    } else {
                        "附上要求和理由"
                    },
                    None,
                    true,
                )
                .on_click(cx.listener(|b, _, _, cx| {
                    b.flow.include = !b.flow.include;
                    cx.notify()
                })),
            );
        }
        let round = self
            .flow
            .info()
            .and_then(|v| v["rounds"].get(self.flow.round))
            .cloned();
        let config = self
            .flow
            .info()
            .and_then(|v| v["config"].as_str())
            .map(str::to_owned);
        let ticket = t.clone();
        let op = if mode == "revise" && target(t).is_some() {
            "reviseExit"
        } else {
            mode
        };
        form.child(
            actions
                .child(
                    button("cancel-review", "取消", None, true).on_click(cx.listener(
                        |b, _, w, cx| {
                            b.flow.form = None;
                            b.focus.focus(w);
                            cx.notify()
                        },
                    )),
                )
                .child(
                    button(
                        "send-review",
                        label,
                        Some(if matches!(mode, "interrupt" | "abandon") {
                            0xa53024
                        } else {
                            TEAL
                        }),
                        enabled,
                    )
                    .on_click(cx.listener(move |b, e: &ClickEvent, w, cx| {
                        if !enabled || e.click_count() != 1 {
                            return;
                        }
                        let v = input
                            .as_ref()
                            .and_then(|i| i.read(cx).value())
                            .unwrap_or("")
                            .trim();
                        if input.is_some() && (v.is_empty() || v.len() > 4000) {
                            b.notice = Some(("请填写内容，最多 4000 字节。".into(), true));
                            cx.notify();
                            return;
                        }
                        if expected {
                            if let Some(r) = &round {
                                cx.write_to_clipboard(ClipboardItem::new_string(round_note(
                                    r, v, include,
                                )));
                                b.notice = Some(("已复制对照记录".into(), false));
                                b.flow.form = None;
                                b.focus.focus(w);
                                cx.notify();
                            }
                        } else {
                            b.run(
                                review_action(
                                    &ticket,
                                    op,
                                    input.as_ref().map(|_| v),
                                    config.as_deref(),
                                ),
                                cx,
                            )
                        }
                    })),
                ),
        )
    }

    pub(super) fn delivery_body(&self, t: &Ticket, cx: &Context<Self>) -> Div {
        let mut body = column().gap(px(8.)).flex_shrink_0();
        let Some(d) = &t.delivery else { return body };
        let summary = d
            .summary
            .as_deref()
            .filter(|v| !v.is_empty())
            .unwrap_or(if d.verified {
                "独立验证已通过，详见下方验证记录。"
            } else {
                "旧版未记录成果摘要，请核对原会话。"
            });
        let title = if d.submitted.is_none() {
            "旧版交付记录"
        } else if t.pending_review() {
            "本次成果"
        } else if t.accepted() {
            "已验收的成果"
        } else {
            "上一次成果"
        };
        let mut top = row()
            .gap(px(10.))
            .child(text(title, 15., INK).font_weight(FontWeight::BOLD))
            .child(div().flex_1());
        if let Some(timestamp) = d.submitted {
            top = top.child(text(time(timestamp * 1000), 12., MUTED))
        }
        body = body
            .child(top.child(self.copy_button(
                "copy-delivery",
                "复制成果",
                summary.to_string(),
                cx,
            )))
            .child(
                self.selectable("delivery", summary.to_string(), 15., INK, cx)
                    .p(px(14.))
                    .bg(rgb(0xeaf6f3))
                    .rounded(px(8.))
                    .whitespace_normal(),
            );
        if let Some(answer) = &d.feedback {
            body = body.child(text("你的修改意见", 13., TEAL)).child(
                self.selectable("feedback", answer.clone(), 14., INK, cx)
                    .whitespace_normal(),
            );
        }
        if t.accepted() {
            body = body.child(
                text(
                    if t.conversation().is_some() {
                        "查看历史不会重开任务，发出新消息后继续处理。"
                    } else {
                        "未确认可恢复的原会话，请核对会话文件和启动配置。"
                    },
                    13.,
                    MUTED,
                )
                .whitespace_normal(),
            );
        }
        if t.pending_review() {
            let running = t.card.as_ref().is_some_and(|c| c.running > 0);
            let label = if t.card.as_ref().is_some_and(|c| c.unknown > 0) {
                "进程状态未知，名额仍保留。请核对原会话。"
            } else if d.needs_check {
                "进程异常退出，请先检查改动。"
            } else if let Some(sample) = target(t).and_then(|s| s.tools.as_ref()) {
                match (sample.request.as_deref(), sample.activity.as_deref()) {
                    (Some("interrupt"), _) => "正在中断本次会话，结果会保留。",
                    (Some("leave"), _) => "正在等待会话安全退出。",
                    (_, Some("idle")) => "在原会话继续讨论，或点「完成」验收。",
                    (_, Some("draft")) => "终端还有草稿，请接入终端处理。",
                    (_, Some("approval")) => "还有审批或原生交互，请接入终端。",
                    (_, Some("job" | "tool")) => "仍有后台工作或工具运行。",
                    (_, Some(_)) => "会话仍在运行，等待安全退出。",
                    _ => "扩展没有上报当前状态。可接入对应终端，空闲时输入 /exit。",
                }
            } else if running {
                "仍有受管进程未退出。请核对原终端。"
            } else if t.scope.as_deref() == Some("manual") {
                "手动打开的终端由你管理，不占工作台名额。"
            } else {
                if t.reopen.is_some() {
                    "打开原会话可继续讨论。"
                } else {
                    "会话已退出，未确认可恢复的原会话。"
                }
            };
            body = body
                .child(text(label, 13., if running { AMBER } else { MUTED }).whitespace_normal());
            if running && let Some(sample) = target(t).and_then(|s| s.tools.as_ref()) {
                let mut controls = row().gap(px(7.)).flex_wrap();
                if sample.activity.as_deref() == Some("idle")
                    && sample.request.as_deref() != Some("leave")
                {
                    controls = controls.child(self.command(t, "leave", "只结束会话", false, cx))
                }
                if sample.request.as_deref() == Some("leave")
                    || (sample.request.as_deref() == Some("defer")
                        && sample.activity.as_deref() != Some("idle"))
                {
                    controls =
                        controls.child(self.command(t, "cancelExit", "取消自动退出", false, cx))
                } else if sample.activity.is_some()
                    && sample.request.is_none()
                    && sample.activity.as_deref() != Some("idle")
                {
                    controls = controls.child(self.command(t, "defer", "空闲后退出", false, cx))
                }
                if sample.request.as_deref() != Some("interrupt")
                    && sample.activity.as_deref() != Some("idle")
                {
                    controls = controls.child(self.form_button(t, "interrupt", "中断会话…", cx))
                }
                body = body.child(controls)
            }
        }
        body
    }
    pub(super) fn work_bar(&self, t: &Ticket, cx: &Context<Self>) -> Div {
        if let Some((path, a)) = &self.flow.restore {
            let action = a.clone();
            let ready = action.available_for(t)
                && self.pending.is_none()
                && self.sync == SyncState::Current;
            return column()
                .gap(px(8.))
                .flex_shrink_0()
                .child(
                    text(
                        "旧版没有保存文件校验信息。确认这是原会话后再打开。",
                        14.,
                        AMBER,
                    )
                    .whitespace_normal(),
                )
                .child(text(path.clone(), 13., MUTED).whitespace_normal())
                .child(
                    row()
                        .gap(px(8.))
                        .justify_end()
                        .child(button("back", "取消", None, true).on_click(cx.listener(
                            |b, _, _, cx| {
                                b.flow.restore = None;
                                b.notice = None;
                                cx.notify();
                            },
                        )))
                        .child(
                            button("confirm-history", "确认并打开", Some(TEAL), ready).on_click(
                                cx.listener(move |b, e: &ClickEvent, _, cx| {
                                    if ready && e.click_count() == 1 {
                                        b.flow.restore = None;
                                        b.run(action.clone(), cx);
                                    }
                                }),
                            ),
                        ),
                );
        }
        if let Some((op, rev)) = self.flow.form {
            return self.form_view(t, op, rev, cx);
        }
        let mut bar = row().gap(px(8.)).flex_shrink_0().flex_wrap().justify_end();
        let Some(c) = &t.card else { return bar };
        if !t.on_board() {
            if c.location == "archived" && c.blocked.is_none() {
                bar = bar.child(self.move_button(t, "trash", "移入回收站", cx))
            }
            return bar.child(self.restore_action(t, cx));
        }
        if c.can_reconcile {
            return bar.child(self.task_button(t, "check", "检查占用", true, cx));
        }
        if c.unknown > 0 {
            return bar
                .child(text("尚未确认退出，名额已保留。", 13., AMBER))
                .child(self.command(t, "recheck", "重新检查进程", true, cx));
        }
        if t.pending_review() {
            let manual = t.scope.as_deref() == Some("manual");
            bar = bar
                .child(self.form_button(
                    t,
                    "abandon",
                    if manual {
                        "结束跟进"
                    } else {
                        "停止任务"
                    },
                    cx,
                ))
                .child(div().flex_1());
            if self.flow.tab != "task" {
                return bar.child(self.task_button(t, "task", "查看成果", true, cx));
            }
            if t.queued_sessions > 0 {
                return bar.child(self.task_button(t, "route", "分派记录", false, cx));
            }
            if let Some(a) = t.conversation() {
                bar = bar.child(self.act_button(t, "conversation", "打开会话", a, false, cx));
                if let Some(op) = t.completion() {
                    bar = bar.child(self.command(t, op, "完成", true, cx))
                } else if let Some(reason) = t.delivery.as_ref().and_then(|d| d.blocked.as_ref()) {
                    bar = bar.child(text(reason.clone(), 13., AMBER))
                }
                return bar;
            }
            let active = c.running > 0;
            let idle = target(t).and_then(|s| s.tools.as_ref()).is_some_and(|s| {
                s.activity.as_deref() == Some("idle")
                    && !matches!(s.request.as_deref(), Some("interrupt" | "leave"))
            });
            if (!active || idle)
                && !t.delivery.as_ref().is_some_and(|d| d.needs_check)
                && t.questions().next().is_none()
            {
                let blocked = t.delivery.as_ref().and_then(|d| d.blocked.as_deref());
                bar = bar.child(self.form_button(t, "revise", "要求修改", cx));
                if let Some(why) = blocked {
                    return bar.child(text(why.to_string(), 13., AMBER));
                }
                if !t.is_delivered() {
                    return bar.child(text("请先核对验证和子任务", 13., AMBER));
                }
                bar = bar.child(if active {
                    self.command(t, "acceptExit", "完成", true, cx)
                } else {
                    self.command(t, "accept", "完成", true, cx)
                })
            }
            return bar;
        }
        if t.accepted()
            && let Some(a) = t.conversation()
        {
            bar = bar.child(self.act_button(t, "conversation", "打开会话", a, true, cx));
        }
        if c.blocked.is_none() {
            return bar
                .child(self.move_button(t, "trash", "移入回收站", cx))
                .child(self.move_button(t, "archive", "归档", cx));
        }
        if self.flow.tab != "task" {
            if self.flow.tab == "config"
                && self
                    .flow
                    .info()
                    .is_some_and(|v| v["canRetry"] == true && v["revision"] == t.revision)
            {
                bar = bar.child(self.form_button(t, "retry", "重新分派…", cx))
            }
            bar = bar.child(self.task_button(t, "task", "返回任务", false, cx));
            if t.questions().next().is_some() {
                return bar.child(self.quick_actions(t, cx));
            }
            return bar;
        }
        if t.can_stop() {
            return self.stop_control(t, cx);
        }
        bar
    }

    pub(super) fn restore_action(&self, t: &Ticket, cx: &Context<Self>) -> Stateful<Div> {
        self.move_button(
            t,
            "restore",
            if t.card.as_ref().and_then(|c| c.trash_origin.as_deref()) == Some("archived") {
                "还原到已归档"
            } else {
                "恢复到看板"
            },
            cx,
        )
    }
    pub(super) fn inspector_tabs(&self, t: &Ticket, cx: &Context<Self>) -> Div {
        let mut tabs = row().flex_wrap().gap(px(7.)).flex_shrink_0();
        for (key, label, visible) in [
            ("task", "任务详情", true),
            ("route", "分派记录", t.scope.as_deref() != Some("manual")),
            ("tools", "Worker 工具", !t.sessions.is_empty()),
            (
                "config",
                "检查配置",
                t.working_directory.is_some()
                    && matches!(t.state.as_str(), "queued" | "review" | "clarify" | "failed"),
            ),
            ("history", "成果记录", t.delivery.is_some()),
        ] {
            if visible {
                tabs = tabs.child(self.task_button(t, key, label, self.flow.tab == key, cx))
            }
        }
        tabs
    }

    pub(super) fn inspect_body(&self, t: &Ticket, cx: &Context<Self>) -> Div {
        let mut body = column()
            .gap(px(12.))
            .pb(px(10.))
            .child(text(t.title.clone(), 18., INK).font_weight(FontWeight::BOLD));
        if self.flow.tab == "tools" {
            for s in t.sessions.iter().rev() {
                let mut card = column()
                    .gap(px(7.))
                    .p(px(13.))
                    .rounded(px(9.))
                    .bg(rgb(0xf4f7fa))
                    .child(
                        text(
                            format!(
                                "会话 {} · {}",
                                short_id(&s.id),
                                if s.active { "在线" } else { "已断开" }
                            ),
                            14.,
                            INK,
                        )
                        .font_weight(FontWeight::BOLD),
                    );
                if let Some(info) = &s.tools {
                    let source = match info.source.as_str() {
                        "boardWorker" => "看板主 Worker · boardWorker",
                        "fallback" => "历史会话 · 使用了旧版 worker",
                        "developmentWorker" => "实施 Worker · developmentWorker",
                        _ if info.role == "child" => "子任务 · worker",
                        _ => "外部任务 · worker",
                    };
                    let limits = if info.limited {
                        "指定了工具清单或禁用参数"
                    } else {
                        "未限定工具清单"
                    };
                    let approval = match info.approval.as_str() {
                        "always-ask" => "逐次审批",
                        "auto-approve" => "启动参数指定免审",
                        "configured" => "启动命令指定",
                        _ => "沿用本机",
                    };
                    let mut summary = format!("{source}\n{limits} · 审批{approval}");
                    card = card
                        .child(text(source, 14., if info.limited { AMBER } else { TEAL }))
                        .child(text(format!("{limits} · 审批{approval}"), 13., MUTED));
                    if let Some(names) = &info.tools {
                        for (tool, desc) in [
                            ("read", "读取文件"),
                            ("glob", "查找文件"),
                            ("grep", "搜索内容"),
                            ("bash", "执行命令"),
                        ] {
                            let enabled = names.iter().any(|n| n == tool);
                            let label = if enabled { "已加载" } else { "未加载" };
                            summary += &format!("\n{tool}  {label}");
                            card = card.child(
                                row()
                                    .gap(px(12.))
                                    .child(text(tool, 14., INK).w(px(65.)).font_family("Consolas"))
                                    .child(text(desc, 14., INK).flex_1())
                                    .child(text(label, 13., if enabled { TEAL } else { AMBER })),
                            );
                        }
                        if let Some(at) = info.sampled {
                            card = card.child(text(
                                format!("最近上报 {} · 实际操作仍需符合权限", time(at * 1000)),
                                12.,
                                MUTED,
                            ))
                        }
                    } else {
                        card =
                            card.child(text("本次会话未上报工具，无法确定实际可用性。", 13., MUTED))
                    }
                    if info.limited || info.source == "fallback" {
                        card = card.child(
                            text(
                                "可在设置里检查主 Worker 配置。切换配置只影响后续启动。",
                                13.,
                                AMBER,
                            )
                            .whitespace_normal(),
                        );
                    }
                    card = card.child(self.copy_button(
                        SharedString::from(format!("tool-{}", s.id)),
                        "复制工具信息",
                        summary,
                        cx,
                    ))
                } else {
                    card = card.child(text("没有该会话的工具记录。", 13., MUTED))
                }
                body = body.child(card.flex_shrink_0());
            }
            return body;
        }
        let Some(info) = self.flow.info() else {
            return body.child(text(
                if self.flow.info.is_some() {
                    "读取失败，点击上方页签重试。"
                } else {
                    "正在读取…"
                },
                14.,
                MUTED,
            ));
        };
        if self.flow.tab == "config" {
            let changed = info["config"] != info["previous"];
            let enabled = info["config"].is_string();
            let can = info["canRetry"] == true;
            let status = if !enabled {
                "当前未启用自动执行"
            } else if changed {
                "启动配置已变化"
            } else {
                "当前配置与原卡一致"
            };
            let settings = &info["settings"];
            let tools = if settings[1] == true {
                "已限定"
            } else if !enabled {
                "未知"
            } else {
                "未指定清单"
            };
            let approval = match settings[2].as_str() {
                Some("inherit") => "沿用本机，可能免审",
                Some("always-ask") => "逐次审批",
                Some("auto-approve") => "启动参数指定免审",
                _ => "见启动配置",
            };
            let yes = |v: &Value| if v == true { "已配置" } else { "未配置" };
            return body.child(text(status,16.,if changed{AMBER}else{TEAL}).font_weight(FontWeight::BOLD))
             .child(self.selectable("cwd",format!("工作目录  {}",t.working_directory.as_deref().unwrap_or("无")),14.,INK,cx))
             .child(text(format!("看板主 Worker　{}\n独立验证程序　{}\n工具　{tools}\n审批　{approval}",yes(&info["worker"]),yes(&info["verifier"])),14.,INK).whitespace_normal())
             .child(text(if !enabled{"请先在设置里配置 OMP，再重新启动托盘。"}else if !can{"原卡已启动过执行，或目录、会话及占用需核实。请先检查原配置，不要重复派工。"}else if changed{"重新分派时会采用当前配置。请先确认工作目录、程序、工具和审批设置。"}else{"重新分派会再次调用 Router。若已知缺少配置，请先补齐。"},14.,MUTED).whitespace_normal())
             .child(self.task_button(t,"config","重新检查配置",false,cx));
        }
        if self.flow.tab == "history" {
            for d in info["history"].as_array().into_iter().flatten() {
                let label = match val(d, "decision") {
                    "revise" | "" if d["continued"] == true && d["feedback"].is_null() => {
                        "已继续处理"
                    }
                    "accept" => "已验收",
                    "abandon" => "已停止",
                    "revise" => "已要求修改",
                    _ => "未验收",
                };
                body = body.child(text(
                    format!(
                        "{}　{}",
                        d["submitted"]
                            .as_i64()
                            .map(|v| time(v * 1000))
                            .unwrap_or("旧版".into()),
                        label
                    ),
                    14.,
                    TEAL,
                ));
                body = body.child(
                    self.selectable(
                        format!("delivery-{}", d["id"]),
                        val(d, "summary").to_owned(),
                        14.,
                        INK,
                        cx,
                    )
                    .whitespace_normal(),
                );
                if !val(d, "feedback").is_empty() {
                    body = body.child(
                        self.selectable(
                            format!("fb-{}", d["id"]),
                            format!("修改意见　{}", val(d, "feedback")),
                            13.,
                            AMBER,
                            cx,
                        )
                        .whitespace_normal(),
                    )
                }
            }
            return body;
        }
        if let Some(routes) = info["routing"].as_array().filter(|r| !r.is_empty()) {
            body = body.child(text("为什么归到这张卡", 15., INK).font_weight(FontWeight::SEMIBOLD));
            for item in routes.iter().take(20) {
                let status = match val(item, "state") {
                    "queued" => "排队中",
                    "recorded" => "仅记录",
                    "cancelled" => "已取消",
                    "current" => "本次",
                    _ => "之前",
                };
                let summary = val(item, "request")
                    .lines()
                    .next()
                    .unwrap_or("")
                    .chars()
                    .take(72)
                    .collect::<String>();
                body = body.child(
                    column()
                        .gap(px(4.))
                        .child(
                            row()
                                .gap(px(6.))
                                .child(
                                    text(format!("{status} · {}", val(item, "reason")), 13., TEAL)
                                        .whitespace_normal()
                                        .flex_1(),
                                )
                                .when(val(item, "state") == "queued" && t.on_board(), |r| {
                                    let seq = item["id"].as_i64().unwrap_or_default();
                                    let mut action = review_action(t, "withdraw", None, None);
                                    if let Action::Review { body, .. } = &mut action {
                                        body["routeId"] = json!(seq);
                                    }
                                    r.child(self.act_button(
                                        t,
                                        &format!("withdraw-{seq}"),
                                        "撤回排队",
                                        action,
                                        false,
                                        cx,
                                    ))
                                }),
                        )
                        .when(!summary.is_empty(), |c| {
                            c.child(text(summary, 13., MUTED).truncate())
                        }),
                );
            }
        }
        let Some(rounds) = info["rounds"].as_array().filter(|list| !list.is_empty()) else {
            return body.child(
                text(
                    "没有分派记录。任务可能尚未分派，或旧版没有保存过程。",
                    14.,
                    MUTED,
                )
                .whitespace_normal(),
            );
        };
        let i = self.flow.round.min(rounds.len() - 1);
        let r = &rounds[i];
        let when = r["started"].as_i64().unwrap_or_default();
        let duration = r["finished"]
            .as_i64()
            .map(|n| format!(" · 耗时 {:.1} 秒", (n - when).max(0) as f64 / 1000.))
            .unwrap_or_default();
        let n = rounds.len();
        let mut bar = row().gap(px(8.)).child(
            text(
                format!(
                    "{}　{}{duration}",
                    if i == 0 {
                        "最近一次"
                    } else {
                        "较早记录"
                    },
                    time(when)
                ),
                13.,
                MUTED,
            )
            .flex_1(),
        );
        for (label, j) in [("上一次", i + 1), ("下一次", i.wrapping_sub(1))] {
            if j < n {
                bar = bar.child(button(label, label, None, true).on_click(cx.listener(
                    move |b, _, _, cx| {
                        b.flow.round = j;
                        b.flow.form = None;
                        b.flow.include = false;
                        b.flow.selection = None;
                        b.flow.technical = false;
                        b.detail_scroll.set_offset(Point::default());
                        cx.notify()
                    },
                )))
            }
        }
        let request = [val(r, "request"), val(r, "continuation")]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n续办说明　");
        let suggestion = val(r, "proposal");
        let outcome = val(r, "outcome");
        let reason = val(r, "reason");
        let actual = val(r, "explanation");
        let title = if suggestion.is_empty() {
            if outcome.is_empty() {
                "Router 正在判断".into()
            } else {
                "没有有效的 Router 建议".into()
            }
        } else {
            format!("Router 建议{}", decision(suggestion))
        };
        body = body
            .child(bar)
            .child(
                row()
                    .child(
                        text("发给 Router 的要求", 15., INK)
                            .font_weight(FontWeight::BOLD)
                            .flex_1(),
                    )
                    .child(self.copy_button("copy-input", "复制要求", request.clone(), cx)),
            )
            .child(
                self.selectable("input", request, 14., INK, cx)
                    .whitespace_normal(),
            )
            .child(
                row()
                    .child(text(title, 15., INK).font_weight(FontWeight::BOLD).flex_1())
                    .when(!reason.is_empty(), |row| {
                        row.child(self.copy_button(
                            "copy-reason",
                            "复制理由",
                            reason.to_owned(),
                            cx,
                        ))
                    }),
            )
            .when(!reason.is_empty(), |c| {
                c.child(
                    self.selectable("reason", reason.to_owned(), 14., INK, cx)
                        .whitespace_normal(),
                )
            });
        let mut details = format!("工作台决定　{}", decision(outcome));
        if !actual.is_empty() && actual != reason {
            details += &format!("\n{actual}")
        }
        details += if r["workerStarted"] == true {
            "\n已启动 Worker"
        } else {
            "\n本轮尚未启动 Worker"
        };
        body = body.child(
            self.selectable(
                "outcome",
                details,
                15.,
                if suggestion == outcome { TEAL } else { AMBER },
                cx,
            )
            .p(px(12.))
            .rounded(px(8.))
            .bg(rgb(if suggestion == outcome {
                0xe9f6f1
            } else {
                0xfff5e7
            }))
            .whitespace_normal(),
        );
        let tech = self.flow.technical;
        body = body.child(
            row()
                .gap(px(8.))
                .flex_wrap()
                .child(
                    button(
                        "raw",
                        if tech {
                            "收起技术细节"
                        } else {
                            "展开技术细节"
                        },
                        None,
                        true,
                    )
                    .on_click(cx.listener(|b, _, _, cx| {
                        b.flow.technical = !b.flow.technical;
                        cx.notify()
                    })),
                )
                .child(self.copy_button("safe", "复制排查信息", round_note(r, "", false), cx))
                .child(self.form_button(t, "expected", "对照预期", cx))
                .when(outcome.is_empty(), |c| {
                    c.child(self.task_button(t, "route-refresh", "刷新", false, cx))
                }),
        );
        if tech {
            let raw = format!(
                "scope={}   decisionRevision={}   引用 {} 条 · 有效决定 {} 条\n允许操作 {}\n建议 {} → 实际 {}\n主 Worker {} · 独立验证 {}\n{}",
                val(r, "scope"),
                r["decisionRevision"],
                r["references"],
                r["decisions"],
                r["allowed"],
                suggestion,
                outcome,
                r["hasBoardWorker"],
                r["hasVerifier"],
                if r["native"] != true {
                    "自定义 Router，未注入原生分派指令。"
                } else if val(r, "scope") == "agent" {
                    "按本人原话判断工作步骤。一般工作含文档写作用 dispatch。明确要求修改代码并验证用 implement，不能仅凭引文或历史推断许可。缺少必要决定时用 clarify，reason 直接写给本人的问题。"
                } else {
                    "原生 OMP 单次分派，禁用工具。"
                }
            );
            body = body.child(
                self.selectable("raw", raw, 13., MUTED, cx)
                    .whitespace_normal(),
            );
        }
        body
    }
}

#[cfg(test)]
mod tests {
    use super::{Selection, Ticket, Workflow, draft_key, round_note};
    use serde_json::json;

    fn card() -> Ticket {
        serde_json::from_value(json!({
            "id":"a", "revision":4,"title":"title","text":"prompt","tags":[],
            "state":"delivered","scope":"agent","sessions":[],
            "delivery":{"id":5,"submitted":77,"summary":"result","needsCheck":false,"verified":false,"basis":0},
            "card":{"location":"board","running":1,"unknown":0,"canCancel":false,"canReconcile":false}
        })).unwrap()
    }

    #[test]
    fn exit_does_not_accept() {
        let mut t = card();
        assert_eq!(t.lane(), 0);
        t.card.as_mut().unwrap().running = 0;
        assert_eq!(t.lane(), 0);
        assert_eq!(t.headline(true), "待验收");
        t.delivery.as_mut().unwrap().decision = Some("accept".into());
        assert_eq!(t.lane(), 2);
        assert_eq!(t.headline(true), "已验收");
    }
    #[test]
    fn viewing_keeps_acceptance_until_a_new_turn() {
        let mut t = card();
        t.card.as_mut().unwrap().running = 0;
        assert_eq!(t.completion(), Some("accept"));
        t.delivery.as_mut().unwrap().decision = Some("accept".into());
        t.card.as_mut().unwrap().running = 1;
        assert_eq!(t.lane(), 2);
        assert_eq!(t.completion(), None);
        t.state = "working".into();
        assert!(!t.accepted());
        assert_eq!(t.lane(), 1);
    }
    #[test]
    fn expectation_is_per_round_and_opt_in() {
        let t = card();
        let mut f = Workflow::new();
        let r = json!({"id":8,"proposal":"implement","outcome":"clarify","request":"PRIVATE_TASK","reason":"PRIVATE_REASON"});
        f.info = Some(Ok(json!({"rounds":[r,{"id":6}]})));
        let key = draft_key(&t, "expected", &f);
        f.round = 1;
        assert_ne!(key, draft_key(&t, "expected", &f));
        assert!(!round_note(&r, "expected", false).contains("PRIVATE"));
        assert!(round_note(&r, "expected", true).contains("PRIVATE_REASON"));
    }
    #[test]
    fn selected_multibyte_text_in_either_direction() {
        let mut f = Workflow::new();
        f.selection = Some(Selection {
            key: "a".into(),
            content: "x看板y".into(),
            start: 7,
            end: 1,
        });
        assert_eq!(f.selected_text(), Some("看板"));
        f.clear();
        assert_eq!(f.selected_text(), None)
    }
}
