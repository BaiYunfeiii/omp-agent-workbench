#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod compose;
mod gateway;
mod tag_input;

use gateway::{
    Action, ActionResult, ChildWorkState, Client, Decision, ExecutionLimit, Problem, Question,
    ResourceClaim, Session, Snapshot, Ticket, Verification, VerificationStatus, scope_label,
};
use gpui::{prelude::*, *};
use std::{borrow::Cow, time::Duration};
use tag_input::TagInput;

const LANES: [(&str, &str, u32, u32); 3] = [
    ("待我处理", "attention", 0xf5f0e9, 0x925410),
    ("进行中", "progress", 0xeaf0f8, 0x2c58ab),
    ("已交付", "done", 0xe6f2ee, 0x087768),
];
const INK: u32 = 0x142f3b;
const MUTED: u32 = 0x536973;
const TEAL: u32 = 0x087969;
const AMBER: u32 = 0x91480a;
const PURPLE: u32 = 0x70449c;

struct Icons;

impl AssetSource for Icons {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        let bytes: &[u8] = match path {
            "attention" => include_bytes!("../icons/attention.svg"),
            "progress" => include_bytes!("../icons/progress.svg"),
            "done" => include_bytes!("../icons/done.svg"),
            "chat" => include_bytes!("../icons/chat.svg"),
            "clock" => include_bytes!("../icons/clock.svg"),
            _ => return Ok(None),
        };
        Ok(Some(Cow::Borrowed(bytes)))
    }

    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

fn column() -> Div {
    div().flex().flex_col()
}

fn row() -> Div {
    div().flex().flex_row().items_center()
}

fn text(value: impl Into<SharedString>, size: f32, color: u32) -> Div {
    div()
        .text_size(px(size))
        .text_color(rgb(color))
        .child(value.into())
}

fn icon(name: &'static str, size: f32, color: u32) -> Svg {
    svg()
        .path(name)
        .size(px(size))
        .flex_shrink_0()
        .text_color(rgb(color))
}

fn execution_text(ticket: &Ticket) -> String {
    if ticket.execution_gate() == Some(true) {
        format!("已暂停新执行 · {}", ticket.execution())
    } else {
        ticket.execution().to_owned()
    }
}

fn waiting_text(reason: &str) -> String {
    if reason.starts_with("等") {
        reason.to_owned()
    } else {
        format!("等待 · {reason}")
    }
}

fn evidence_field(name: &'static str, value: String) -> Div {
    div()
        .flex()
        .flex_row()
        .gap(px(9.))
        .child(text(name, 12., MUTED).w(px(66.)).flex_shrink_0())
        .child(text(value, 13., INK).flex_1().min_w_0().whitespace_normal())
}

fn verification_details(ticket: &Ticket, verification: &Verification) -> Div {
    let status = ticket.verification_status();
    let (label, color) = match status {
        Some(VerificationStatus::Verified) => (VerificationStatus::Verified.label(), TEAL),
        Some(status) => (status.label(), AMBER),
        None if verification.assigned => ("已分配独立测试会话", 0x2c58ab),
        None => ("等待分配独立测试", MUTED),
    };
    let basis = &verification.basis;
    let revision = ticket
        .decision_revision
        .filter(|current| *current != basis.decision_revision)
        .map_or_else(
            || format!("v{}", basis.decision_revision),
            |current| {
                format!(
                    "测试依据 v{} · 当前决定 v{current}",
                    basis.decision_revision
                )
            },
        );
    column()
        .gap(px(5.))
        .p(px(11.))
        .rounded(px(8.))
        .bg(rgb(0xf4f7f9))
        .child(
            row()
                .gap(px(10.))
                .flex_wrap()
                .child(text("独立验证", 15., INK).font_weight(FontWeight::BOLD))
                .child(text(label, 13., color)),
        )
        .when_some(ticket.verification_reason(verification), |panel, reason| {
            panel.child(text(reason.to_owned(), 13., AMBER))
        })
        .children(
            [
                ("集成版本", basis.integration.clone()),
                ("测试环境", basis.environment.clone()),
                ("部署版本", basis.deployment.clone()),
                ("前端资源", basis.assets.clone()),
                ("测试套件", basis.suite.clone()),
                ("决定版本", revision),
            ]
            .into_iter()
            .map(|(name, value)| evidence_field(name, value)),
        )
        .when(
            status == Some(VerificationStatus::ActionableFailure)
                && !verification.failed_cases.is_empty(),
            |panel| {
                panel
                    .child(
                        text("已确认缺陷的用例", 13., AMBER)
                            .font_weight(FontWeight::SEMIBOLD)
                            .mt(px(3.)),
                    )
                    .children(verification.failed_cases.iter().map(|case| {
                        column()
                            .gap(px(3.))
                            .child(
                                text(case.id.clone(), 13., INK).font_weight(FontWeight::SEMIBOLD),
                            )
                            .when_some(
                                case.details.as_ref().filter(|detail| !detail.is_empty()),
                                |row, detail| row.child(text(detail.clone(), 13., MUTED)),
                            )
                    }))
            },
        )
}

fn decisions_details(decisions: &[Decision]) -> Div {
    column()
        .gap(px(8.))
        .p(px(11.))
        .rounded(px(8.))
        .bg(rgb(0xf4f7f9))
        .child(text("本人明确决定", 15., INK).font_weight(FontWeight::BOLD))
        .children(decisions.iter().map(|decision| {
            column()
                .gap(px(3.))
                .child(
                    text(
                        format!("{} · v{}", decision.subject, decision.revision),
                        13.,
                        INK,
                    )
                    .font_weight(FontWeight::SEMIBOLD),
                )
                .child(text(decision.quote.clone(), 14., INK))
                .child(text(
                    format!("会话 {} · 节点 {}", decision.session_id, decision.node_id),
                    12.,
                    MUTED,
                ))
        }))
}

fn child_work_details(ticket: &Ticket) -> Div {
    column()
        .gap(px(8.))
        .p(px(11.))
        .rounded(px(8.))
        .bg(rgb(0xf4f7f9))
        .child(text("子任务", 15., INK).font_weight(FontWeight::BOLD))
        .children(ticket.children.iter().map(|child| {
            let color = match child.state {
                ChildWorkState::Queued => PURPLE,
                ChildWorkState::Running | ChildWorkState::Reported => 0x2c58ab,
                ChildWorkState::Completed => TEAL,
                ChildWorkState::Stopped => MUTED,
                ChildWorkState::Unknown => AMBER,
            };
            let grant = match child.scope.as_str() {
                "implement" => Some("实施范围"),
                scope => scope_label(scope),
            };
            let revised = ticket
                .decision_revision
                .filter(|current| *current != child.decision_revision);
            column()
                .id(SharedString::from(child.id.clone()))
                .gap(px(4.))
                .p(px(8.))
                .rounded(px(6.))
                .bg(rgb(0xffffff))
                .child(
                    row()
                        .items_start()
                        .gap(px(10.))
                        .child(
                            text(child.objective.clone(), 14., INK)
                                .font_weight(FontWeight::SEMIBOLD)
                                .flex_1()
                                .min_w_0(),
                        )
                        .child(text(child.state.label(), 12., color).flex_shrink_0()),
                )
                .child(
                    row()
                        .gap(px(10.))
                        .flex_wrap()
                        .when_some(grant, |line, scope| line.child(text(scope, 12., MUTED)))
                        .child(text(
                            format!("决定 v{}", child.decision_revision),
                            12.,
                            MUTED,
                        ))
                        .when_some(
                            child
                                .project_id
                                .as_ref()
                                .filter(|id| Some(id.as_str()) != ticket.project_id.as_deref()),
                            |line, id| {
                                line.child(
                                    text(format!("项目 {id}"), 12., MUTED)
                                        .max_w_full()
                                        .whitespace_normal(),
                                )
                            },
                        )
                        .child(
                            text(format!("请求 {}", child.request_id), 12., MUTED)
                                .max_w_full()
                                .whitespace_normal(),
                        ),
                )
                .when_some(revised, |group, current| {
                    group.child(text(format!("当前决定已更新为 v{current}"), 12., AMBER))
                })
                .when_some(
                    child.result.as_ref().filter(|result| !result.is_empty()),
                    |group, result| group.child(text(result.clone(), 13., INK)),
                )
        }))
}

fn resource_details(claims: &[ResourceClaim]) -> Div {
    column()
        .gap(px(7.))
        .p(px(11.))
        .rounded(px(8.))
        .bg(rgb(0xf4f7f9))
        .child(text("本工单占用的资源", 15., INK).font_weight(FontWeight::BOLD))
        .children(claims.iter().map(|claim| {
            let kind = match claim.namespace.as_str() {
                "worktree" => "工作树",
                "integration" => "集成目标",
                "environment" => "测试环境",
                other => other,
            };
            let (state, color) = if claim.uncertain {
                ("占用待核对", AMBER)
            } else {
                ("占用中", MUTED)
            };
            column()
                .gap(px(2.))
                .child(
                    row()
                        .gap(px(9.))
                        .child(text(kind.to_owned(), 13., INK).font_weight(FontWeight::SEMIBOLD))
                        .child(text(state, 12., color)),
                )
                .child(
                    text(claim.key.clone(), 13., MUTED)
                        .w_full()
                        .whitespace_normal(),
                )
        }))
}

fn button(
    id: impl Into<ElementId>,
    label: &'static str,
    color: Option<u32>,
    enabled: bool,
) -> Stateful<Div> {
    let (bg, fg) = match (enabled, color) {
        (true, Some(color)) => (color, 0xffffff),
        (true, None) => (0xffffff, INK),
        (false, _) => (0xf0f2f4, 0x687582),
    };
    row()
        .id(id)
        .flex_shrink_0()
        .justify_center()
        .h(px(31.))
        .px(px(11.))
        .rounded(px(7.))
        .border_1()
        .border_color(rgb(if color.is_some() && enabled {
            bg
        } else {
            0xdce3e7
        }))
        .bg(rgb(bg))
        .text_color(rgb(fg))
        .text_size(px(13.))
        .when(enabled, |button| {
            button.cursor_pointer().hover(|style| style.opacity(0.87))
        })
        .child(label)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SyncState {
    Starting,
    Refreshing,
    Current,
    Unavailable(Problem),
}

struct Board {
    composer: compose::Composer,
    client: Option<Client>,
    snapshot: Option<Snapshot>,
    sync: SyncState,
    connection_epoch: u64,
    last_sync: Option<String>,
    tags: Vec<String>,
    selected: Option<String>,
    lane_scrolls: [ScrollHandle; 3],
    detail_scroll: ScrollHandle,
    focus: FocusHandle,
    poll_task: Option<Task<()>>,
    action_task: Option<Task<()>>,
    pending: Option<Action>,
    confirm_stop: bool,
    notice: Option<(String, bool)>,
    limit_error: Option<&'static str>,
    tag_input: Entity<TagInput>,
    tag_draft: Option<TagDraft>,
}

struct TagDraft {
    revision: i64,
    tags: Vec<String>,
    selected: Option<usize>,
    error: Option<&'static str>,
}

impl Board {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window);
        let (client, sync) = match Client::from_env() {
            Ok(client) => (Some(client), SyncState::Starting),
            Err(problem) => (None, SyncState::Unavailable(problem)),
        };
        let mut board = Self {
            composer: compose::Composer::new(cx),
            client,
            snapshot: None,
            sync,
            connection_epoch: 0,
            last_sync: None,
            tags: Vec::new(),
            selected: None,
            lane_scrolls: std::array::from_fn(|_| ScrollHandle::new()),
            detail_scroll: ScrollHandle::new(),
            focus,
            poll_task: None,
            action_task: None,
            pending: None,
            confirm_stop: false,
            notice: None,
            limit_error: None,
            tag_input: cx.new(TagInput::new),
            tag_draft: None,
        };
        board.poll(cx);
        board
    }

    fn poll(&mut self, cx: &Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let executor = cx.background_executor().clone();
        self.poll_task = Some(cx.spawn(async move |board, cx| {
            loop {
                let client = client.clone();
                let snapshot = executor.spawn(async move { client.snapshot() }).await;
                if board
                    .update(cx, |board, cx| board.apply_snapshot(snapshot, cx))
                    .is_err()
                {
                    break;
                }
                Timer::after(Duration::from_millis(1250)).await;
            }
        }));
    }

    fn apply_snapshot(&mut self, result: Result<Snapshot, Problem>, cx: &mut Context<Self>) {
        let previous = self.sync;
        let changed = match result {
            Ok(snapshot) => {
                self.sync = SyncState::Current;
                self.last_sync = Some(chrono::Local::now().format("%m-%d %H:%M:%S").to_string());
                if self.snapshot.as_ref() != Some(&snapshot) {
                    self.snapshot = Some(snapshot);
                    true
                } else {
                    false
                }
            }
            Err(problem) => {
                if !matches!(self.sync, SyncState::Unavailable(_)) {
                    self.connection_epoch += 1;
                    self.notice = None;
                    self.limit_error = None;
                }
                self.sync = SyncState::Unavailable(problem);
                self.confirm_stop = false;
                false
            }
        };
        if changed || self.sync != previous {
            cx.notify();
        }
    }

    fn tickets(&self) -> &[Ticket] {
        self.snapshot
            .as_ref()
            .map_or(&[], |snapshot| snapshot.tickets.as_slice())
    }

    fn select(&mut self, ticket: Option<String>, cx: &mut Context<Self>) {
        if self.selected != ticket {
            self.selected = ticket;
            self.notice = None;
            self.confirm_stop = false;
            self.tag_draft = None;
            self.detail_scroll.set_offset(Point::default());
            cx.notify();
        }
    }

    fn reset_lane_scrolls(&self) {
        for scroll in &self.lane_scrolls {
            scroll.set_offset(Point::default());
        }
    }

    fn toggle_tag(&mut self, tag: &str, cx: &mut Context<Self>) {
        if let Some(index) = self.tags.iter().position(|active| active == tag) {
            self.tags.remove(index);
        } else {
            self.tags.push(tag.to_owned());
        }
        self.reset_lane_scrolls();
        cx.notify();
    }

    fn open_tag_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sync != SyncState::Current || self.pending.is_some() {
            return;
        }
        let Some(id) = self.selected.as_deref() else {
            return;
        };
        let Some(ticket) = self.tickets().iter().find(|ticket| ticket.id == id) else {
            return;
        };
        let Some(revision) = ticket.tags_revision else {
            return;
        };
        self.tag_draft = Some(TagDraft {
            revision,
            tags: ticket.tags.clone(),
            selected: None,
            error: None,
        });
        self.tag_input.update(cx, |input, cx| {
            input.replace_all(String::new(), cx);
            input.focus(window);
        });
        self.detail_scroll.set_offset(Point::default());
        cx.notify();
    }

    fn choose_draft_tag(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = &mut self.tag_draft else {
            return;
        };
        let Some(tag) = draft.tags.get(index).cloned() else {
            return;
        };
        draft.selected = Some(index);
        draft.error = None;
        self.tag_input.update(cx, |input, cx| {
            input.replace_all(tag, cx);
            input.focus(window);
        });
        cx.notify();
    }

    fn remove_draft_tag(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = &mut self.tag_draft else {
            return;
        };
        if let Some(index) = draft.selected.take() {
            draft.tags.remove(index);
            draft.error = None;
            self.tag_input
                .update(cx, |input, cx| input.replace_all(String::new(), cx));
            cx.notify();
        }
    }

    // With Save, an empty input leaves the current draft unchanged.
    fn apply_tag_input(&mut self, allow_empty: bool, cx: &mut Context<Self>) -> bool {
        let label = self
            .tag_input
            .read(cx)
            .value()
            .map(str::trim)
            .map(str::to_owned);
        let Some(draft) = &mut self.tag_draft else {
            return false;
        };
        let error = match label.as_deref() {
            None => Some("请先完成输入"),
            Some("") if allow_empty => return true,
            Some("") => Some("请输入标签"),
            Some(label) if label.len() > 160 => Some("单个标签最多 160 字节"),
            Some(_) if draft.selected.is_none() && draft.tags.len() == 20 => {
                Some("一张工单最多 20 个标签")
            }
            Some(label)
                if draft
                    .tags
                    .iter()
                    .enumerate()
                    .any(|(index, tag)| Some(index) != draft.selected && tag == label) =>
            {
                Some("已有同名标签")
            }
            _ => None,
        };
        draft.error = error;
        if error.is_none() {
            let label = label.expect("validated label");
            if let Some(index) = draft.selected.take() {
                draft.tags[index] = label;
            } else {
                draft.tags.push(label);
            }
            self.tag_input
                .update(cx, |input, cx| input.replace_all(String::new(), cx));
        }
        cx.notify();
        error.is_none()
    }

    fn save_tags(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sync != SyncState::Current
            || self.pending.is_some()
            || !self.apply_tag_input(true, cx)
        {
            return;
        }
        let Some(draft) = &self.tag_draft else {
            return;
        };
        let Some(id) = self.selected.as_deref() else {
            return;
        };
        let Some(ticket) = self.tickets().iter().find(|ticket| ticket.id == id) else {
            return;
        };
        if ticket.tags == draft.tags && ticket.tags_revision == Some(draft.revision) {
            self.tag_draft = None;
            self.focus.focus(window);
            cx.notify();
            return;
        }
        self.focus.focus(window);
        self.run(
            Action::SetTags {
                ticket: id.to_owned(),
                tags: draft.tags.clone(),
                revision: draft.revision,
            },
            cx,
        );
    }

    fn close_tag_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tag_draft = None;
        self.focus.focus(window);
        cx.notify();
    }

    fn run(&mut self, action: Action, cx: &mut Context<Self>) {
        if self.sync != SyncState::Current
            || self.pending.is_some()
            || self.selected.as_deref() != action.ticket()
        {
            return;
        }
        if !self
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| action.available(snapshot))
        {
            if action.ticket().is_some() {
                self.notice = Some((Problem::Stale.message().into(), true));
            } else {
                self.limit_error = Some("执行上限已变化，请核对后重试");
            }
            cx.notify();
            return;
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        self.confirm_stop = false;
        self.notice = None;
        self.limit_error = None;
        self.pending = Some(action.clone());
        let epoch = self.connection_epoch;
        let executor = cx.background_executor().clone();
        self.action_task = Some(cx.spawn(async move |board, cx| {
            let request = action.clone();
            let result = executor.spawn(async move { client.act(&request) }).await;
            let _ = board.update(cx, |board, cx| {
                board.pending = None;
                if epoch != board.connection_epoch {
                    cx.notify();
                    return;
                }
                if action.ticket().is_none() {
                    board.limit_error = result.err().map(|problem| match problem {
                        Problem::Stale => "执行上限已变化，请核对后重试",
                        _ => problem.message(),
                    });
                } else if board.selected.as_deref() == action.ticket() {
                    let target_changed = matches!(action, Action::Open { .. })
                        && !board
                            .tickets()
                            .iter()
                            .any(|ticket| action.available_for(ticket));
                    let result = if target_changed && result.is_ok() {
                        Err(Problem::Stale)
                    } else {
                        result
                    };
                    if matches!(
                        (&action, &result),
                        (Action::SetTags { .. }, Ok(ActionResult::SettingsApplied))
                    ) {
                        board.tag_draft = None;
                    }
                    board.notice = Some(match result {
                        Ok(ActionResult::Attached) => {
                            ("已定位原生会话，请在 OMP 中答复".into(), false)
                        }
                        Ok(ActionResult::Unavailable { session, reason }) => {
                            let reason = reason
                                .filter(|text| !text.is_empty())
                                .unwrap_or_else(|| "原窗口暂不可定位".into());
                            (format!("无法打开会话 {session} · {reason}"), true)
                        }
                        Ok(ActionResult::StopAccepted) => ("Gateway 已记录停令".into(), false),
                        Ok(ActionResult::SettingsApplied) => match action {
                            Action::SetExecutionGate { paused: true, .. } => {
                                ("已暂停新的受管执行".into(), false)
                            }
                            Action::SetExecutionGate { paused: false, .. } => {
                                ("已允许继续原委托".into(), false)
                            }
                            Action::SetTags { .. } => ("标签已保存".into(), false),
                            _ => ("设置已保存".into(), false),
                        },
                        Err(problem) => (problem.message().into(), true),
                    });
                }
                board.sync = SyncState::Refreshing;
                board.poll(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn header(&self, cx: &Context<Self>) -> Div {
        let (color, status) = match self.sync {
            SyncState::Starting => (MUTED, "正在连接 Gateway".into()),
            SyncState::Refreshing => (MUTED, "正在同步".into()),
            SyncState::Current => (TEAL, "已同步".into()),
            SyncState::Unavailable(problem) => (
                AMBER,
                self.last_sync.as_ref().map_or_else(
                    || problem.message().to_owned(),
                    |time| format!("{} · 上次同步 {time}", problem.message()),
                ),
            ),
        };
        row()
            .h(px(56.))
            .flex_shrink_0()
            .justify_center()
            .bg(rgb(0xffffff))
            .border_b_1()
            .border_color(rgb(0xe3e8ed))
            .child(
                row()
                    .w_full()
                    .max_w(px(1392.))
                    .px(px(24.))
                    .gap(px(10.))
                    .child(
                        row()
                            .size(px(32.))
                            .justify_center()
                            .items_end()
                            .pb(px(7.))
                            .gap(px(3.))
                            .rounded(px(9.))
                            .bg(rgb(0x0a6259))
                            .children([14., 19., 10.].into_iter().map(|height| {
                                div()
                                    .w(px(4.))
                                    .h(px(height))
                                    .rounded(px(2.))
                                    .bg(rgb(0xffffff))
                            })),
                    )
                    .child(text("OMP 工作台", 17., INK).font_weight(FontWeight::BOLD))
                    .child(
                        button("settings", "设置", None, self.sync == SyncState::Current).on_click(
                            cx.listener(|board, _, window, cx| {
                                board.open_composer(true, window, cx)
                            }),
                        ),
                    )
                    .child(
                        button(
                            "create",
                            "＋ 新建任务",
                            Some(TEAL),
                            self.sync == SyncState::Current,
                        )
                        .on_click(cx.listener(|board, _, window, cx| {
                            board.open_composer(false, window, cx)
                        })),
                    )
                    .child(div().flex_1())
                    .when_some(
                        self.snapshot
                            .as_ref()
                            .and_then(|snapshot| snapshot.execution_limit.as_ref()),
                        |header, limit| header.child(self.limit_control(limit, cx).mr(px(12.))),
                    )
                    .child(div().size(px(7.)).rounded(px(4.)).bg(rgb(color)))
                    .child(text(status, 13., color)),
            )
    }

    fn limit_control(&self, slots: &ExecutionLimit, cx: &Context<Self>) -> Div {
        let enabled =
            self.sync == SyncState::Current && self.pending.is_none() && self.selected.is_none();
        let summary = format!("受管 {}/{}", slots.occupied, slots.limit);
        row()
            .gap(px(6.))
            .child(text(summary, 13., INK).whitespace_nowrap())
            .when(slots.uncertain > 0, |bar| {
                bar.child(text(format!("{} 待核对", slots.uncertain), 12., AMBER))
            })
            .when(slots.occupied > slots.limit, |bar| {
                bar.child(text("等现有执行退出", 12., PURPLE))
            })
            .when_some(self.limit_error, |bar, error| {
                bar.child(text(error, 12., AMBER))
            })
            .children(
                [
                    (
                        "limit-down",
                        "−",
                        slots.limit.checked_sub(1).filter(|limit| *limit > 0),
                    ),
                    ("limit-up", "+", slots.limit.checked_add(1)),
                ]
                .into_iter()
                .map(|(id, label, target)| {
                    let action = target.map(|limit| Action::SetExecutionLimit {
                        limit,
                        revision: slots.revision,
                    });
                    button(id, label, None, enabled && action.is_some())
                        .size(px(27.))
                        .px_0()
                        .on_click(cx.listener(move |board, event: &ClickEvent, _, cx| {
                            if enabled && event.click_count() == 1 {
                                if let Some(action) = &action {
                                    board.run(action.clone(), cx);
                                }
                            }
                        }))
                }),
            )
    }

    fn tag(&self, tag: &str, cx: &Context<Self>) -> Stateful<Div> {
        let colors = [
            (0xe3effd, 0x315894),
            (0xe2f2ec, 0x216a5a),
            (0xf0e9fb, 0x70449c),
            (0xffeed6, 0x8b460b),
        ];
        let index = tag.bytes().map(usize::from).sum::<usize>() % colors.len();
        let (bg, fg) = colors[index];
        let active = self.tags.iter().any(|selected| selected == tag);
        let value = tag.to_owned();
        let label = if active {
            format!("{tag} ×")
        } else {
            tag.to_owned()
        };
        row()
            .id(SharedString::from(tag.to_owned()))
            .min_w_0()
            .h(px(21.))
            .px(px(6.))
            .rounded(px(4.))
            .bg(rgb(bg))
            .border_1()
            .border_color(rgb(if active { fg } else { bg }))
            .cursor_pointer()
            .hover(|style| style.border_color(rgb(fg)))
            .child(text(label, 12., fg).truncate())
            .on_click(cx.listener(move |board, event: &ClickEvent, _, cx| {
                cx.stop_propagation();
                if event.click_count() == 1 {
                    board.toggle_tag(&value, cx);
                }
            }))
    }

    fn card(&self, ticket: &Ticket, cx: &Context<Self>) -> Stateful<Div> {
        let key = ticket.id.clone();
        let topics = if ticket.state == "stopped" {
            String::new()
        } else {
            ticket
                .questions()
                .map(|question| question.summary.as_str())
                .collect::<Vec<_>>()
                .join("、")
        };
        let execution_color = match ticket.state.as_str() {
            "delivered" if ticket.is_delivered() => TEAL,
            "clarify" | "failed" | "delivered" | "review" => AMBER,
            "stopped" => MUTED,
            _ if ticket.paused == Some(true) => PURPLE,
            _ => 0x2c58ab,
        };
        column()
            .id(SharedString::from(key.clone()))
            .flex_shrink_0()
            .gap(px(3.))
            .px(px(12.))
            .py(px(9.))
            .rounded(px(11.))
            .border_1()
            .border_color(rgb(0xe0e5ea))
            .bg(rgb(0xffffff))
            .shadow_sm()
            .cursor_pointer()
            .hover(|style| style.border_color(rgb(0x62a99d)))
            .on_click(cx.listener(move |board, _, _, cx| board.select(Some(key.clone()), cx)))
            .child(
                text(ticket.title.clone(), 16., INK)
                    .font_weight(FontWeight::BOLD)
                    .line_height(px(20.))
                    .truncate(),
            )
            .when(!topics.is_empty(), |card| {
                card.child(text(topics, 14., MUTED).line_height(px(17.)).truncate())
            })
            .child(
                row()
                    .gap(px(5.))
                    .child(icon("progress", 13., execution_color))
                    .child(
                        text(execution_text(ticket), 13., execution_color)
                            .line_height(px(16.))
                            .truncate(),
                    ),
            )
            .when_some(ticket.waiting_reason(), |card, waiting| {
                card.child(
                    row().gap(px(5.)).child(icon("clock", 13., PURPLE)).child(
                        text(waiting_text(waiting), 13., PURPLE)
                            .line_height(px(16.))
                            .truncate(),
                    ),
                )
            })
            .child(
                row()
                    .mt(px(2.))
                    .gap(px(5.))
                    .child(
                        row()
                            .gap(px(5.))
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .children(ticket.tags.iter().map(|tag| self.tag(tag, cx))),
                    )
                    .child(icon("chat", 13., MUTED))
                    .child(
                        text(format!("{} 会话", ticket.sessions.len()), 12., MUTED)
                            .whitespace_nowrap(),
                    ),
            )
    }

    fn lane(&self, index: usize, tickets: &[&Ticket], cx: &Context<Self>) -> Div {
        let (title, symbol, tint, ink) = LANES[index];
        let mut list = column()
            .id(("lane", index))
            .gap(px(8.))
            .flex_1()
            .min_h_0()
            .px(px(10.))
            .pb(px(10.))
            .track_scroll(&self.lane_scrolls[index])
            .overflow_y_scroll();
        if tickets.is_empty() && self.snapshot.is_some() {
            list = list.child(text("暂无工单", 13., MUTED).mt(px(16.)).text_center());
        }
        column()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .rounded(px(14.))
            .bg(rgb(tint))
            .child(
                row()
                    .h(px(46.))
                    .flex_shrink_0()
                    .px(px(14.))
                    .gap(px(8.))
                    .child(icon(symbol, 18., ink))
                    .child(text(title, 16., INK).font_weight(FontWeight::BOLD))
                    .when(self.snapshot.is_some(), |header| {
                        header.child(
                            text(tickets.len().to_string(), 13., MUTED)
                                .bg(rgb(0xffffff))
                                .rounded(px(7.))
                                .px(px(8.)),
                        )
                    }),
            )
            .child(list.children(tickets.iter().map(|ticket| self.card(ticket, cx))))
    }

    fn question(
        &self,
        ticket: &Ticket,
        session: &Session,
        question: &Question,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let action = Action::Open {
            ticket: ticket.id.clone(),
            session: session.id.clone(),
            question: question.id.clone(),
            version: question.version,
        };
        let enabled = self.sync == SyncState::Current
            && self.pending.is_none()
            && action.available_for(ticket);
        let label = if self.pending.as_ref() == Some(&action) {
            "正在定位"
        } else if !session.active {
            "会话未连接"
        } else {
            "去原生会话"
        };
        let kind = match question.kind.as_str() {
            "ask" => "原生提问",
            "approval" => "原生审批",
            "coordination" => "待你协调",
            _ => "待你回复",
        };
        row()
            .id(SharedString::from(question.id.clone()))
            .gap(px(10.))
            .p(px(9.))
            .rounded(px(7.))
            .bg(rgb(0xfff8ed))
            .child(
                column()
                    .min_w_0()
                    .flex_1()
                    .child(text(kind, 12., AMBER))
                    .child(text(question.summary.clone(), 14., INK)),
            )
            .child(
                button("go", label, Some(TEAL), enabled).on_click(cx.listener(
                    move |board, event: &ClickEvent, _, cx| {
                        if enabled && event.click_count() == 1 {
                            board.run(action.clone(), cx);
                        }
                    },
                )),
            )
    }

    fn session(&self, ticket: &Ticket, session: &Session, cx: &Context<Self>) -> Stateful<Div> {
        let activity = match (session.managed, session.active) {
            (true, true) => "受管 · 已连接",
            (true, false) => "受管 · 未连接",
            (false, true) => "手开 · 已连接",
            (false, false) => "手开 · 未连接",
        };
        column()
            .id(SharedString::from(session.id.clone()))
            .gap(px(5.))
            .p(px(12.))
            .bg(rgb(0xf6f8fb))
            .border_1()
            .border_color(rgb(0xe9eef4))
            .rounded(px(9.))
            .child(
                row()
                    .gap(px(10.))
                    .child(icon("chat", 14., TEAL))
                    .child(
                        text(session.id.clone(), 14., INK)
                            .min_w_0()
                            .flex_1()
                            .truncate(),
                    )
                    .child(text(activity, 12., MUTED).flex_shrink_0()),
            )
            .child(
                text(session.cwd.clone(), 12., MUTED)
                    .w_full()
                    .whitespace_normal()
                    .overflow_hidden(),
            )
            .when_some(
                session.execution.as_ref().filter(|value| !value.is_empty()),
                |group, progress| group.child(text(progress.clone(), 13., 0x2c58ab)),
            )
            .when_some(
                session.waiting.as_ref().filter(|value| !value.is_empty()),
                |group, waiting| group.child(text(waiting_text(waiting), 13., PURPLE)),
            )
            .children(
                session
                    .questions
                    .iter()
                    .map(|question| self.question(ticket, session, question, cx)),
            )
    }

    fn detail_body(&self, ticket: &Ticket, cx: &Context<Self>) -> Div {
        let pending = ticket
            .sessions
            .iter()
            .filter(|session| !session.questions.is_empty())
            .count();
        let execution = execution_text(ticket);
        let show_execution = ticket
            .verification_status()
            .is_none_or(|status| status.label() != execution);
        column()
            .gap(px(10.))
            .child(
                text(ticket.title.clone(), 21., INK)
                    .font_weight(FontWeight::BOLD)
                    .line_height(px(28.)),
            )
            .child(text("原始委托", 12., MUTED))
            .child(text(ticket.text.clone(), 14., INK))
            .when_some(
                ticket.instruction.as_ref().filter(|i| **i != ticket.text),
                |body, request| {
                    body.child(text("本次委托", 12., MUTED))
                        .child(text(request.clone(), 14., INK))
                },
            )
            .when_some(ticket.working_directory.as_ref(), |body, path| {
                body.child(text(format!("工作目录  {path}"), 13., TEAL).whitespace_normal())
            })
            .when_some(ticket.project_id.as_ref(), |body, project| {
                body.child(text(format!("项目 {project}"), 12., MUTED))
            })
            .when_some(self.tag_draft.as_ref(), |body, draft| {
                body.child(self.tag_editor(ticket, draft, cx))
            })
            .when(show_execution, |body| {
                body.child(text(execution, 13., 0x2c58ab))
            })
            .when_some(ticket.waiting_reason(), |body, reason| {
                body.child(text(waiting_text(reason), 13., PURPLE))
            })
            .when_some(
                ticket
                    .deployment_review
                    .as_ref()
                    .and_then(|review| review.label()),
                |body, label| body.child(text(label, 12., MUTED)),
            )
            .when_some(self.notice.as_ref(), |body, (message, problem)| {
                body.child(
                    text(message.clone(), 13., if *problem { AMBER } else { TEAL })
                        .rounded(px(7.))
                        .p(px(8.))
                        .bg(rgb(if *problem { 0xfff4e4 } else { 0xe5f3ed })),
                )
            })
            .when(pending > 0, |body| {
                let (heading, color) = if ticket.state == "stopped" {
                    ("停令前登记的待答".to_owned(), MUTED)
                } else {
                    (
                        format!(
                            "等你回复 · {pending} 个会话 · {} 项待答",
                            ticket.questions().count()
                        ),
                        AMBER,
                    )
                };
                body.child(text(heading, 15., color).font_weight(FontWeight::BOLD))
                    .children(
                        ticket
                            .sessions
                            .iter()
                            .filter(|session| !session.questions.is_empty())
                            .map(|session| self.session(ticket, session, cx)),
                    )
            })
            .when_some(ticket.verification.as_ref(), |body, verification| {
                body.child(verification_details(ticket, verification))
            })
            .when(!ticket.decisions.is_empty(), |body| {
                body.child(decisions_details(&ticket.decisions))
            })
            .when(!ticket.children.is_empty(), |body| {
                body.child(child_work_details(ticket))
            })
            .when(!ticket.resource_claims.is_empty(), |body| {
                body.child(resource_details(&ticket.resource_claims))
            })
            .when(ticket.sessions.len() > pending, |body| {
                let heading = if pending == 0 {
                    "全部会话"
                } else {
                    "其他会话"
                };
                body.child(text(heading, 15., INK).font_weight(FontWeight::BOLD))
                    .children(
                        ticket
                            .sessions
                            .iter()
                            .filter(|session| session.questions.is_empty())
                            .map(|session| self.session(ticket, session, cx)),
                    )
            })
    }

    fn tag_editor(&self, ticket: &Ticket, draft: &TagDraft, cx: &Context<Self>) -> Stateful<Div> {
        let enabled = self.sync == SyncState::Current && self.pending.is_none();
        let stale = ticket.tags_revision != Some(draft.revision);
        let edit_caption = if draft.selected.is_some() {
            "改名"
        } else {
            "添加"
        };
        column()
            .id("tag-editor")
            .gap(px(7.))
            .p(px(10.))
            .bg(rgb(0xf3f7f9))
            .rounded(px(8.))
            .child(text("标签", 14., INK).font_weight(FontWeight::BOLD))
            .when(!draft.tags.is_empty(), |editor| {
                editor.child(row().gap(px(5.)).flex_wrap().children(
                    draft.tags.iter().enumerate().map(|(index, tag)| {
                        let selected = draft.selected == Some(index);
                        row()
                            .id(("draft-tag", index))
                            .px(px(7.))
                            .max_w_full()
                            .h(px(23.))
                            .cursor_pointer()
                            .bg(rgb(if selected { 0xd2ebe4 } else { 0xffffff }))
                            .rounded(px(5.))
                            .border_1()
                            .border_color(rgb(if selected { TEAL } else { 0xe0e5ea }))
                            .child(text(tag.clone(), 12., INK).truncate())
                            .on_click(cx.listener(move |board, _, window, cx| {
                                board.choose_draft_tag(index, window, cx)
                            }))
                    }),
                ))
            })
            .child(
                row()
                    .gap(px(7.))
                    .child(div().min_w_0().flex_1().child(self.tag_input.clone()))
                    .child(
                        button("apply-tag", edit_caption, None, true).on_click(cx.listener(
                            |board, _, _, cx| {
                                board.apply_tag_input(false, cx);
                            },
                        )),
                    )
                    .when(draft.selected.is_some(), |line| {
                        line.child(
                            button("remove-tag", "删除", None, true).on_click(
                                cx.listener(|board, _, _, cx| board.remove_draft_tag(cx)),
                            ),
                        )
                    }),
            )
            .when_some(draft.error, |editor, message| {
                editor.child(text(message, 12., AMBER))
            })
            .child(
                row()
                    .gap(px(7.))
                    .justify_end()
                    .when(stale, |line| {
                        line.child(text("标签已在其他位置更新", 12., AMBER).flex_1())
                            .child(
                                button("reload-tags", "载入当前标签", None, enabled).on_click(
                                    cx.listener(|board, _, window, cx| {
                                        board.open_tag_editor(window, cx);
                                    }),
                                ),
                            )
                    })
                    .child(
                        button("cancel-tags", "取消", None, true).on_click(cx.listener(
                            |board, _, window, cx| {
                                board.close_tag_editor(window, cx);
                            },
                        )),
                    )
                    .child(
                        button("save-tags", "保存标签", Some(TEAL), enabled && !stale).on_click(
                            cx.listener(move |board, event: &ClickEvent, window, cx| {
                                if enabled && !stale && event.click_count() == 1 {
                                    board.save_tags(window, cx);
                                }
                            }),
                        ),
                    ),
            )
            .on_key_down(cx.listener(|board, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "enter" && board.tag_input.read(cx).value().is_some() {
                    board.apply_tag_input(false, cx);
                    cx.stop_propagation();
                }
            }))
    }

    fn stop_control(&self, ticket: &Ticket, cx: &Context<Self>) -> Div {
        let actionable = self.sync == SyncState::Current && self.pending.is_none();
        let bar = row()
            .gap(px(9.))
            .pt(px(8.))
            .flex_shrink_0()
            .justify_end()
            .border_t_1()
            .border_color(rgb(0xe9eef4));
        if self.confirm_stop && actionable {
            let action = Action::Stop {
                ticket: ticket.id.clone(),
            };
            bar.child(text("停令会阻止新受管启动，并尝试结束当前受管进程。", 13., AMBER).flex_1())
                .child(
                    button("cancel-stop", "取消", None, true).on_click(cx.listener(
                        |board, _, _, cx| {
                            board.confirm_stop = false;
                            cx.notify();
                        },
                    )),
                )
                .child(
                    button("confirm-stop", "确认叫停", Some(AMBER), true).on_click(cx.listener(
                        move |board, event: &ClickEvent, _, cx| {
                            if event.click_count() == 1 && board.confirm_stop {
                                board.run(action.clone(), cx);
                            }
                        },
                    )),
                )
        } else {
            let label = if matches!(self.pending, Some(Action::Stop { .. })) {
                "正在叫停"
            } else {
                "叫停工单"
            };
            bar.when(
                ticket.state == "clarify"
                    && ticket.scope.as_deref() == Some("agent")
                    && ticket.paused != Some(true),
                |bar| {
                    bar.child(
                        button("add-clarification", "补充委托", Some(TEAL), actionable).on_click(
                            cx.listener(|b, _, window, cx| b.open_composer(false, window, cx)),
                        ),
                    )
                },
            )
            .when_some(ticket.execution_gate(), |bar, paused| {
                let action = Action::SetExecutionGate {
                    ticket: ticket.id.clone(),
                    paused: !paused,
                    revision: ticket.revision,
                };
                let caption = if paused {
                    "继续原委托"
                } else {
                    "暂停新执行"
                };
                bar.child(
                    button("execution-gate", caption, None, actionable).on_click(cx.listener(
                        move |board, event: &ClickEvent, _, cx| {
                            if actionable && event.click_count() == 1 {
                                board.run(action.clone(), cx);
                            }
                        },
                    )),
                )
            })
            .child(
                button("stop", label, None, actionable).on_click(cx.listener(
                    |board, event: &ClickEvent, _, cx| {
                        if event.click_count() == 1
                            && board.sync == SyncState::Current
                            && board.pending.is_none()
                        {
                            board.confirm_stop = true;
                            cx.notify();
                        }
                    },
                )),
            )
        }
    }

    fn detail(&self, id: &str, cx: &Context<Self>) -> Div {
        let ticket = self.tickets().iter().find(|ticket| ticket.id == id);
        let mut panel = column()
            .id("detail")
            .occlude()
            .w(px(828.))
            .max_w(relative(0.94))
            .max_h(relative(0.90))
            .gap(px(10.))
            .px(px(22.))
            .py(px(16.))
            .bg(rgb(0xffffff))
            .rounded(px(16.))
            .shadow_lg();
        panel = panel.child(
            row()
                .gap(px(8.))
                .flex_shrink_0()
                .child(text(format!("工单 {id}"), 13., MUTED).truncate())
                .when_some(ticket.and_then(Ticket::scope_label), |header, scope| {
                    header.child(
                        text(scope, 12., TEAL)
                            .px(px(6.))
                            .rounded(px(4.))
                            .bg(rgb(0xe5f3ed)),
                    )
                })
                .child(div().flex_1())
                .when(
                    ticket.is_some_and(|ticket| ticket.tags_revision.is_some())
                        && self.tag_draft.is_none(),
                    |header| {
                        let enabled = self.sync == SyncState::Current && self.pending.is_none();
                        header.child(button("edit-tags", "编辑标签", None, enabled).on_click(
                            cx.listener(|board, _, window, cx| {
                                board.open_tag_editor(window, cx);
                            }),
                        ))
                    },
                )
                .child(
                    button("close", "返回看板", None, true)
                        .on_click(cx.listener(|board, _, _, cx| board.select(None, cx))),
                ),
        );
        if let Some(ticket) = ticket {
            panel = panel
                .child(
                    column()
                        .id("detail-scroll")
                        .min_h_0()
                        .pr(px(5.))
                        .track_scroll(&self.detail_scroll)
                        .overflow_y_scroll()
                        .child(self.detail_body(ticket, cx)),
                )
                .when(ticket.can_stop(), |panel| {
                    panel.child(self.stop_control(ticket, cx))
                });
        } else {
            panel = panel.child(text("正在同步工单…", 14., MUTED));
        }
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("scrim")
                    .absolute()
                    .inset_0()
                    .bg(rgba(0x152a405c))
                    .on_click(cx.listener(|board, _, _, cx| board.select(None, cx))),
            )
            .child(panel)
    }
}

impl Render for Board {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut lanes: [Vec<&Ticket>; 3] = std::array::from_fn(|_| Vec::new());
        for ticket in self
            .tickets()
            .iter()
            .filter(|ticket| ticket.matches(&self.tags))
        {
            lanes[ticket.lane()].push(ticket);
        }
        let visible = lanes.iter().map(Vec::len).sum::<usize>();
        let filters = row()
            .id("filters")
            .gap(px(6.))
            .min_w_0()
            .overflow_x_scroll()
            .when(self.snapshot.is_some(), |line| {
                line.child(text(format!("共 {visible} 件"), 13., MUTED).whitespace_nowrap())
            })
            .children(self.tags.iter().map(|tag| self.tag(tag, cx)))
            .when(!self.tags.is_empty(), |bar| {
                bar.child(
                    button("clear", "清空筛选", None, true).on_click(cx.listener(
                        |board, _, _, cx| {
                            board.tags.clear();
                            board.reset_lane_scrolls();
                            cx.notify();
                        },
                    )),
                )
            });
        column()
            .relative()
            .track_focus(&self.focus)
            .size_full()
            .overflow_hidden()
            .items_center()
            .bg(rgb(0xf8f9fb))
            .font_family("Microsoft YaHei UI")
            .text_size(px(14.))
            .line_height(px(21.))
            .on_key_down(cx.listener(|board, key: &KeyDownEvent, window, cx| {
                if board.composer.opened() {
                    board.composer_key(key, window, cx);
                    return;
                }
                if key.keystroke.key == "escape" {
                    if board.tag_draft.is_some() {
                        if board.tag_input.read(cx).value().is_some() {
                            board.close_tag_editor(window, cx);
                        }
                    } else {
                        board.select(None, cx);
                    }
                }
            }))
            .child(self.header(cx).w_full())
            .child(
                column()
                    .w_full()
                    .max_w(px(1392.))
                    .px(px(24.))
                    .py(px(12.))
                    .gap(px(8.))
                    .min_h_0()
                    .flex_1()
                    .when(self.snapshot.is_some(), |content| content.child(filters))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(16.))
                            .flex_1()
                            .min_h_0()
                            .children(
                                lanes
                                    .iter()
                                    .enumerate()
                                    .map(|(index, tickets)| self.lane(index, tickets, cx)),
                            ),
                    ),
            )
            .when_some(self.selected.as_deref(), |board, id| {
                board.child(self.detail(id, cx))
            })
            .when(self.composer.opened(), |board| {
                board.child(self.composer_view(cx))
            })
    }
}

fn main() {
    Application::new().with_assets(Icons).run(|cx: &mut App| {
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
            |window, app| app.new(|cx| Board::new(window, cx)),
        )
        .expect("Could not create the native board");
    });
}
