#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod compose;
mod diagnostics;
mod drafts;
mod library;
#[path = "../../shared/media.rs"]
mod media;
mod queue;
#[cfg(windows)]
#[path = "../../updates/mod.rs"]
mod updates;
#[cfg(windows)]
mod version;
mod workflow;
use library::{Library, Sheet};
mod gateway;
mod tag_input;

use gateway::{
    Action, ActionResult, ChildWorkState, Client, Decision, ExecutionLimit, Problem, Question,
    ResourceClaim, Session, Snapshot, Ticket, Verification, VerificationStatus, scope_label,
};
use gpui::{prelude::*, *};
use std::{borrow::Cow, time::Duration};
use tag_input::TagInput;

const LANES: [(&str, &str, u32, u32); 4] = [
    ("待我处理", "attention", 0xf5f0e9, 0x925410),
    ("进行中", "progress", 0xeaf0f8, 0x2c58ab),
    ("已结束", "done", 0xe6f2ee, 0x087768),
    ("Backlog", "clock", 0xedf1f5, 0x526875),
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

fn short_id(id: &str) -> String {
    if id.chars().count() <= 12 {
        id.into()
    } else {
        format!(
            "…{}",
            id.chars()
                .rev()
                .take(8)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<String>()
        )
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
        .child(text("你的决定", 15., INK).font_weight(FontWeight::BOLD))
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
        .child(text("占用的资源", 15., INK).font_weight(FontWeight::BOLD))
        .children(claims.iter().map(|claim| {
            let kind = match claim.namespace.as_str() {
                "worktree" => "项目目录",
                "integration" => "集成目标",
                "environment" => "测试环境",
                other => other,
            };
            let (state, color) = if claim.uncertain {
                ("占用待确认", AMBER)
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
    label: impl Into<SharedString>,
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
        .child(label.into())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SyncState {
    Starting,
    Refreshing,
    Current,
    Unavailable(Problem),
}

struct Board {
    #[cfg(windows)]
    version: version::Version,
    flow: workflow::Workflow,
    errors: Option<diagnostics::Dialog>,
    composer: compose::Composer,
    client: Option<Client>,
    snapshot: Option<Snapshot>,
    sync: SyncState,
    connection_epoch: u64,
    last_sync: Option<String>,
    clock_minute: i64,
    tags: Vec<String>,
    selected: Option<String>,
    lane_scrolls: [ScrollHandle; 4],
    queue_dialog: Option<queue::Prompt>,
    vault: drafts::Vault,
    next_text: Entity<TagInput>,
    detail_scroll: ScrollHandle,
    focus: FocusHandle,
    poll_task: Option<Task<()>>,
    action_task: Option<Task<()>>,
    pending: Option<Action>,

    library: Library,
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
        let next_text = cx.new(|cx| TagInput::editor(cx, "描述任务，可粘贴截图或拖入文件", 3));
        cx.observe(&next_text, |_: &mut Self, _, cx| cx.notify())
            .detach();
        let mut board = Self {
            next_text,
            queue_dialog: None,
            vault: Default::default(),
            #[cfg(windows)]
            version: version::Version::new(),
            flow: workflow::Workflow::new(),
            errors: None,
            composer: compose::Composer::new(cx),
            client,
            snapshot: None,
            sync,
            connection_epoch: 0,
            last_sync: None,
            clock_minute: 0,
            tags: Vec::new(),
            selected: None,
            lane_scrolls: std::array::from_fn(|_| ScrollHandle::new()),
            detail_scroll: ScrollHandle::new(),
            focus,
            poll_task: None,
            action_task: None,
            pending: None,

            library: Library::new(cx),
            notice: None,
            limit_error: None,
            tag_input: cx.new(TagInput::new),
            tag_draft: None,
        };
        board.autosave(cx);
        board.poll(cx);
        #[cfg(windows)]
        board.watch_version(window, cx);
        board
    }

    fn poll(&mut self, cx: &Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let executor = cx.background_executor().clone();
        self.library.generation += 1;
        let generation = self.library.generation;
        let view = self.library.view;
        let search = self.library.query.clone();
        let before = self.library.cursors.last().copied();
        self.poll_task = Some(cx.spawn(async move |board, cx| {
            loop {
                let client = client.clone();
                let search = search.clone();
                let watch = board
                    .read_with(cx, |b, _| b.composer.watch())
                    .ok()
                    .flatten();
                let (snapshot, launch) = executor
                    .spawn(async move {
                        let snapshot = if view == "board" {
                            client.snapshot()
                        } else {
                            client.history(view, &search, before, None)
                        };
                        let launch = if snapshot.is_ok() {
                            watch.and_then(|g| client.settings().ok().map(|v| (g, v)))
                        } else {
                            None
                        };
                        (snapshot, launch)
                    })
                    .await;
                if board
                    .update(cx, |board, cx| {
                        if board.library.generation == generation {
                            board.apply_snapshot(snapshot, cx);
                            if let Some((g, options)) = launch
                                && board.composer.refresh(g, options, cx)
                            {
                                cx.notify();
                            }
                        }
                    })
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
                if !self.change_book(snapshot.instance.as_deref(), cx) {
                    self.sync = SyncState::Unavailable(Problem::Stale);
                    return;
                }
                if let Some(hint) = snapshot.occupied_hint
                    && self.flow.last_hint != Some(hint)
                    && self.pending.is_none()
                    && self.library.sheet.is_none()
                    && !self.composer.opened()
                    && self.errors.is_none()
                    && self.tag_draft.is_none()
                    && self.flow.form.is_none()
                {
                    self.flow.last_hint = Some(hint);
                    self.select(None, cx);
                    self.tags.clear();
                    self.reset_lane_scrolls();
                    if self.library.view != "board" {
                        self.go_view("board", cx);
                        self.flow.occupied = true;
                        return;
                    }
                    self.flow.occupied = true;
                    cx.notify();
                }
                self.sync = SyncState::Current;
                self.last_sync = Some(chrono::Local::now().format("%m-%d %H:%M:%S").to_string());
                if self.snapshot.as_ref() != Some(&snapshot) {
                    if let Some(id) = &self.selected {
                        if !snapshot.tickets.iter().any(|t| t.id == *id) && self.pending.is_none() {
                            self.select(None, cx);
                            self.library.feedback =
                                Some("原工单已移出当前列表，请查看归档或回收站".into());
                        }
                    }
                    let refresh = matches!(self.flow.tab, "route" | "config" | "history")
                        && self.flow.form.is_none()
                        && self.selected.as_ref().is_some_and(|id| {
                            let next = snapshot.tickets.iter().find(|t| &t.id == id);
                            let old = self.tickets().iter().find(|t| &t.id == id);
                            next.map(|t| t.revision) != old.map(|t| t.revision)
                        });
                    self.snapshot = Some(snapshot);
                    if refresh {
                        self.show_tab(self.flow.tab, cx);
                    }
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

                false
            }
        };
        let minute = chrono::Utc::now().timestamp() / 60;
        let tick = self.clock_minute != minute;
        self.clock_minute = minute;
        if changed || self.sync != previous || tick {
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
            self.flow.clear();
            self.selected = ticket;
            self.library.sheet = None;
            self.library.from_card = false;
            self.notice = None;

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
        self.notice = None;
        self.tag_input.update(cx, |input, cx| {
            input.replace_all(String::new(), cx);
            input.focus(window);
        });
        self.detail_scroll.set_offset(Point::default());
        cx.notify();
    }

    fn choose_draft_tag(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        if let Some(d) = self.tag_draft.as_ref() {
            let Some(raw) = self.tag_input.read(cx).value() else {
                return;
            };
            let previous = d
                .selected
                .and_then(|i| d.tags.get(i))
                .map(String::as_str)
                .unwrap_or("");
            if raw != previous && !raw.trim().is_empty() && !self.apply_tag_input(false, cx) {
                return;
            }
        }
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
        if self.pending.is_some() {
            return;
        }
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
        if self.pending.is_some() {
            return false;
        }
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
        let undo = self.library.undo.as_ref() == Some(&action) && self.selected.is_none();
        if self.sync != SyncState::Current
            || self.pending.is_some()
            || (!undo && self.selected.as_deref() != action.ticket())
        {
            return;
        }
        if !undo
            && !self
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| action.available(snapshot))
        {
            if action.ticket().is_some() {
                self.notice = Some((Problem::Stale.message().into(), true));
            } else {
                self.limit_error = Some("并发上限已变，请重试");
            }
            cx.notify();
            return;
        }
        let Some(client) = self.client.clone() else {
            return;
        };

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
                if let Action::Queue{op:"continue",ticket,..}=&action{
                    if result.is_ok(){
                        let _=board.vault.set(ticket,None);
                    }else if !matches!(result,Err(Problem::Offline|Problem::Protocol)) &&
                        let Some(mut d)=board.vault.get(ticket).cloned(){
                        d.in_doubt=false;
                        let _=board.vault.set(ticket,Some(d));
                    }
                }
                if epoch != board.connection_epoch {
                    if board.flow.quick {
                        board.select(None, cx);
                        board.flow.quick = false;
                        board.library.feedback =
                            Some("操作结果未确认，请查看最新任务状态。".into());
                    } else if board.selected.is_some() {
                        board.notice = Some(("连接中断，请核对结果后再操作。".into(), true))
                    }
                    cx.notify();
                    return;
                }
                if let Ok(ActionResult::OpenError(report))=result{
                    if let Some(id)=action.ticket() && board.selected.as_deref()==Some(id){
                        let title=board.tickets().iter().find(|t|t.id==id).map(|t|t.name().to_owned()).unwrap_or_default();
                        let session=match &action{
                            Action::Reopen{session,..}|Action::Terminal{session,..}|Action::Open{session,..}=>Some(session.clone()),
                            _=>None,
                        };
                        if board.flow.quick{board.select(None,cx)}
                        board.errors=Some(diagnostics::Dialog::for_open(id.into(),title,session,report));
                    }
                    board.sync=SyncState::Refreshing;board.poll(cx);cx.notify();
                    return;
                }
                if let Ok(ActionResult::Capacity(nonce, used, limit)) = &result {
                    let mut confirmed = action.clone();
                    match &mut confirmed {
                        Action::Reopen { capacity, .. } => *capacity = nonce.clone(),
                        Action::Review { body, .. } => body["capacity"] = serde_json::json!(nonce),
                        _ => return,
                    }
                    board.queue_dialog = Some(queue::Prompt::Capacity(confirmed, *used, *limit));
                    cx.notify();
                    return;
                }
                if let Ok(ActionResult::Moved { location, revision }) = &result {
                    board.placement_notice(&action, location.clone(), *revision, cx);
                } else if undo {
                    board.library.feedback = Some("未能撤销，请刷新归档列表".into());
                    board.library.undo = None;
                } else if action.ticket().is_none() {
                    board.limit_error = result.err().map(|problem| match problem {
                        Problem::Stale => "并发上限已变，请重试",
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
                    if matches!(action, Action::Review { .. }) && result.is_ok() {
                        board.flow.done()
                    }
                    let follows_snapshot = matches!(
                        &result,
                        Ok(ActionResult::Restored
                            | ActionResult::Attached
                            | ActionResult::Terminal(true)
                            | ActionResult::Saving)
                    );
                    board.notice = Some(match result {
                        Ok(ActionResult::Moved { .. } | ActionResult::Capacity(..) | ActionResult::OpenError(_)) => {
                            unreachable!()
                        }
                        Ok(ActionResult::Terminal(true)) => {
                            ("终端已打开。关闭窗口可断开显示。".into(), false)
                        }
                        Ok(ActionResult::Terminal(false)) => {
                            ("终端已打开，请切换到原窗口。".into(), false)
                        }
                        Ok(ActionResult::ConfirmHistory(digest, path)) => {
                            if let Action::Reopen {
                                ticket,
                                session,
                                instance,
                                revision,
                                ..
                            } = &action
                            {
                                board.flow.quick = false;
                                board.flow.restore = Some((
                                    path,
                                    Action::Reopen {
                                        ticket: ticket.clone(),
                                        session: session.clone(),
                                        instance: instance.clone(),
                                        revision: *revision,
                                        confirmed_digest: Some(digest),
                                        capacity: String::new(),
                                    },
                                ));
                            }
                            ("请核对旧会话文件。".into(), false)
                        }
                        Ok(ActionResult::Restored) => {
                            board.flow.restore = None;
                            ("已打开原会话。发送新消息后继续。".into(), false)
                        }
                        Err(Problem::Stale)
                            if matches!(
                                action,
                                Action::Review {
                                    operation: "discuss",
                                    ..
                                }
                            ) =>
                        {
                            (
                                "后台没有返回打开失败的原因。请刷新后核对分派问题。".into(),
                                true,
                            )
                        }
                        Err(Problem::Stale) if matches!(action, Action::Reopen { .. }) => (
                            "后台返回 HTTP 409，未提供具体原因。请刷新后重试，并核对 Gateway 版本。".into(),
                            true,
                        ),
                        Ok(ActionResult::Saving) => ("正在保存，请等待会话退出。".into(), false),
                        Err(Problem::Stale)
                            if matches!(action, Action::Terminal { save: true, .. }) =>
                        {
                            ("会话还不能退出，请检查草稿、工具和审批。".into(), true)
                        }
                        Ok(ActionResult::Attached) => ("请在 OMP 窗口回复".into(), false),
                        Ok(ActionResult::Unavailable { session, reason }) => {
                            let reason = reason
                                .filter(|text| !text.is_empty())
                                .unwrap_or_else(|| "请切换到 OMP 窗口".into());
                            (
                                format!(
                                    "会话 {} · {}",
                                    short_id(&session),
                                    if reason.contains("手动") {
                                        "请切到原来的 OMP 窗口"
                                    } else {
                                        reason.as_str()
                                    }
                                ),
                                true,
                            )
                        }
                        Ok(ActionResult::Unconfirmed) => (
                            "仍无法确认退出，名额已保留。请检查原进程和工作目录。".into(),
                            true,
                        ),
                        Ok(ActionResult::SettingsApplied) => match action {
                            Action::Queue { op, .. } => {
                                if matches!(
                                    op,
                                    "finish"
                                        | "returnAuto"
                                        | "returnManual"
                                        | "returnWaiting"
                                        | "continue"
                                ) {
                                    board.flow.quick = true;
                                }
                                (String::new(), false)
                            }
                            Action::Review { operation, .. } => {
                                (workflow::caption(operation).into(), false)
                            }
                            Action::Resume { .. } => ("已允许继续执行".into(), false),
                            Action::SetTags { .. } => ("标签已保存".into(), false),
                            Action::Reconcile { .. } => ("已释放占用".into(), false),
                            _ => ("设置已保存".into(), false),
                        },
                        Err(Problem::Stale) if matches!(action, Action::Review { .. }) => (
                            "任务有变化，请核对当前会话和配置后重试。".into(),
                            true,
                        ),
                        Err(problem) => (problem.message().into(), true),
                    });
                    if follows_snapshot || board.notice.as_ref().is_some_and(|v| v.0.is_empty()) {
                        board.notice = None;
                    }
                }
                if board.flow.quick {
                    let feedback = board.notice.take().map(|v| v.0);
                    board.select(None, cx);
                    if feedback.is_some() {
                        board.library.feedback = feedback
                    }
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
            SyncState::Starting => (MUTED, "正在连接后台".into()),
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
                        button(
                            "settings",
                            {
                                #[cfg(windows)]
                                {
                                    self.version.label()
                                }
                                #[cfg(not(windows))]
                                {
                                    "设置"
                                }
                            },
                            None,
                            self.sync == SyncState::Current,
                        )
                        .on_click(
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
                    .when(self.vault.count() > 0 || self.vault.error.is_some(), |r| {
                        let label = if self.vault.error.is_some() {
                            "草稿未保存".to_owned()
                        } else {
                            format!("草稿 {}", self.vault.count())
                        };
                        r.child(
                            button("drafts", SharedString::from(label), None, true)
                                .text_color(rgb(AMBER))
                                .on_click(cx.listener(|b, _, _, cx| b.show_drafts(cx))),
                        )
                    })
                    .child(div().flex_1())
                    .when_some(
                        self.snapshot
                            .as_ref()
                            .and_then(|snapshot| snapshot.execution_limit.as_ref()),
                        |header, limit| {
                            header.child(
                                row()
                                    .id("limits")
                                    .gap(px(6.))
                                    .px(px(10.))
                                    .py(px(5.))
                                    .rounded(px(7.))
                                    .bg(rgb(0xeaf2f5))
                                    .cursor_pointer()
                                    .child(text(
                                        format!("并发占用 {}/{}  ▾", limit.occupied, limit.limit),
                                        13.,
                                        INK,
                                    ))
                                    .when(limit.uncertain > 0, |r| {
                                        r.child(text(
                                            format!("{} 待确认", limit.uncertain),
                                            12.,
                                            AMBER,
                                        ))
                                    })
                                    .on_click(cx.listener(|b, _, _, cx| {
                                        if b.selected.is_none() && b.pending.is_none() {
                                            b.library.sheet = Some(Sheet::Limits);
                                            cx.notify()
                                        }
                                    })),
                            )
                        },
                    )
                    .child(div().size(px(7.)).rounded(px(4.)).bg(rgb(color)))
                    .child(text(status, 13., color)),
            )
    }

    fn limit_control(&self, slots: &ExecutionLimit, cx: &Context<Self>) -> Div {
        let enabled =
            self.sync == SyncState::Current && self.pending.is_none() && self.selected.is_none();
        let summary = format!("已用 {}/{}", slots.occupied, slots.limit);
        row()
            .gap(px(6.))
            .child(text(summary, 13., INK).whitespace_nowrap())
            .when(slots.uncertain > 0, |bar| {
                bar.child(text(format!("{} 待确认", slots.uncertain), 12., AMBER))
            })
            .when(slots.occupied > slots.limit, |bar| {
                bar.child(text("正在等待空位", 12., PURPLE))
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

    fn dispatch(&self) -> bool {
        self.snapshot
            .as_ref()
            .and_then(|s| s.views.as_ref())
            .is_none_or(|v| v.dispatch)
    }

    fn card(&self, ticket: &Ticket, cx: &Context<Self>) -> Stateful<Div> {
        let show_usage = (self.flow.occupied
            || ticket.ended()
            || ticket.card.as_ref().is_some_and(|c| c.unknown > 0))
            && ticket
                .card
                .as_ref()
                .is_some_and(|c| c.running + c.unknown > 0);
        let configure = ticket.needs_config(self.dispatch());
        let pending = ticket.questions().count();
        let key = ticket.id.clone();
        let anchor = (key.clone(), ticket.queue.as_ref().map_or(0, |q| q.pos));
        let pos = anchor.1;
        let topics = ticket.card_text();
        let execution_color = match ticket.state.as_str() {
            "failed" => 0xa53024,
            _ if ticket.deferred() || ticket.lane() == 0 => AMBER,
            _ if ticket.ended() => TEAL,
            "delivered" if ticket.has_result() => TEAL,
            "clarify" | "delivered" | "review" => AMBER,
            "stopped" => MUTED,
            _ if ticket.paused == Some(true) => PURPLE,
            _ => 0x2c58ab,
        };
        column()
            .id(SharedString::from(key.clone()))
            .when(ticket.lane()==3,|card|card.drag_over::<queue::CardDrag>(move|s,drag,_,_|{
                if drag.after(pos){s.border_b_2().border_color(rgb(TEAL))}else{s.border_t_2().border_color(rgb(TEAL))}
            }).on_drop(cx.listener(move|b,item:&queue::CardDrag,_,cx|{
                cx.stop_propagation();
                b.drop_on(item,Some((&anchor.0,anchor.1)),cx)
            })))
            .flex_shrink_0()
            .gap(px(3.))
            .px(px(12.))
            .py(px(9.))
            .rounded(px(11.))
            .border_1()
            .border_color(rgb(if ticket.deferred(){0xe9ba83}else{0xe0e5ea}))
            .bg(rgb(0xffffff))
            .shadow_sm()
            .cursor_pointer()
            .hover(|style| style.border_color(rgb(0x62a99d)))
            .on_click(cx.listener(move |board, e:&ClickEvent, _, cx| {
                let drag=matches!(e,ClickEvent::Mouse(m) if (m.down.position.x-m.up.position.x).abs()>px(4.)||(m.down.position.y-m.up.position.y).abs()>px(4.));
                if !drag && board.flow.selected_text().is_none() {
                    board.select(Some(key.clone()), cx)
                }
            }))
            .child(
                row()
                    .gap(px(6.))
                    .when(!ticket.ended() && ticket.queue.is_some(),|r|r.child(self.handle(ticket,cx)))
                    .child(
                        self.selectable(
                            format!("title-{}", ticket.id),
                            ticket.name().to_owned(),
                            16.,
                            INK,
                            cx,
                        )
                        .font_weight(FontWeight::BOLD)
                        .line_height(px(20.))
                        .truncate()
                        .min_w_0()
                        .flex_1(),
                    )
                    .when(self.vault.get(&ticket.id).is_some(),|r|r.child(self.draft_link(ticket,cx)))
                    .when(ticket.card.is_some(), |r| {
                        r.child(self.copy_card(ticket, cx))
                    }),
            )
            .when(!topics.is_empty() && topics!=ticket.headline(self.dispatch()), |card| {
                card.child(
                    self.selectable(format!("caption-{}", ticket.id), topics, 14., MUTED, cx)
                        .line_height(px(19.))
                        .whitespace_normal().line_clamp(2),
                )
            })
            .child(
                row()
                    .gap(px(5.))
                    .child(icon("progress", 13., execution_color))
                    .child(
                        self.selectable(
                            format!("status-{}", ticket.id),
                            ticket.headline(self.dispatch()).to_owned(),
                            13.,
                            execution_color,
                            cx,
                        )
                        .line_height(px(16.))
                        .truncate(),
                    ),
            )
            .when_some(
                ticket
                    .sessions
                    .iter()
                    .filter_map(|s| s.waiting_since)
                    .min()
                    .filter(|at| {
                        ticket.can_stop()
                            && chrono::Utc::now().timestamp().saturating_sub(*at) >= 60
                    }),
                |card, at| card.child(text(library::wait_label(at), 12., MUTED)),
            )
            .when(
                ticket.has_failure()
                    || configure
                    || show_usage
                    || ticket.sessions.len() > 1
                    || pending>1 || ticket.queued_sessions>0
                    || !ticket.tags.is_empty(),
                |card| {
                    card.child(
                        row()
                            .mt(px(3.))
                            .gap(px(6.))
                            .child(
                                row()
                                    .gap(px(5.))
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .children(ticket.tags.iter().map(|tag| self.tag(tag, cx))),
                            )
                            .when(show_usage, |r| {
                                r.child(text(library::activity(ticket), 12., MUTED).truncate())
                            })
                            .when(ticket.queued_sessions>0, |r|r.child(text(format!("{} 排队",ticket.queued_sessions),12.,TEAL)))
                            .when(pending>0 && ticket.can_stop() && (pending>1 || ticket.sessions.len()>1),|r|r.child(text(format!("{pending} 个待答"),12.,AMBER)))
                            .when(ticket.sessions.len() > 1, |r| {
                                r.child(icon("chat", 13., MUTED)).child(
                                    text(format!("{} 个会话", ticket.sessions.len()), 12., MUTED)
                                        .whitespace_nowrap(),
                                )
                            })
                            .when(ticket.has_failure(), |r| {
                                r.child(self.error_button(ticket, cx))
                            })
                            .when(configure, |r| {
                                r.child(
                                    button(
                                        "card-settings",
                                        "配置 OMP",
                                        None,
                                        self.sync == SyncState::Current,
                                    )
                                    .h(px(25.))
                                    .px(px(8.))
                                    .on_click(cx.listener(
                                        |b, _: &ClickEvent, window, cx| {
                                            cx.stop_propagation();
                                            b.open_guide(window, cx)
                                        },
                                    )),
                                )
                            }),
                    )
                },
            )
            .when(ticket.card.is_some(), |c| {
                c.child(self.queue_buttons(ticket,false,cx))
            })
    }

    fn lane(&self, index: usize, tickets: &[&Ticket], cx: &Context<Self>) -> Div {
        let (title, symbol, tint, ink) = LANES[index];
        let mut list = column()
            .id(("lane", index))
            .when(index == 3, |v| {
                v.drag_over::<queue::CardDrag>(|s, _, _, _| s.bg(rgb(0xdcece7)))
                    .on_drop(cx.listener(|b, x: &queue::CardDrag, _, cx| b.drop_on(x, None, cx)))
            })
            .when(index == 1, |v| {
                v.on_drop(cx.listener(|b, x: &queue::CardDrag, _, cx| b.prioritize(x, cx)))
            })
            .gap(px(8.))
            .flex_1()
            .min_h_0()
            .px(px(10.))
            .pb(px(10.))
            .track_scroll(&self.lane_scrolls[index])
            .overflow_y_scroll();
        if tickets.is_empty() && self.snapshot.is_some() {
            list = list.child(text("暂无任务", 13., MUTED).mt(px(16.)).text_center());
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
        } else if !ticket.can_stop() {
            "已失效"
        } else if !session.active {
            "会话已断开"
        } else {
            match question.kind.as_str() {
                "approval" => "去审批",
                "ask" => "去填表",
                _ => "回复",
            }
        };
        let summary = match question.summary.strip_prefix("原生 OMP 工具审批 · ") {
            Some(tool) if question.kind == "approval" => format!("允许使用 {tool} 吗？"),
            _ => question.summary.clone(),
        };
        row()
            .id(SharedString::from(question.id.clone()))
            .gap(px(10.))
            .p(px(9.))
            .rounded(px(7.))
            .bg(rgb(0xfff8ed))
            .child(
                column().min_w_0().flex_1().child(
                    self.selectable(format!("question-{}", question.id), summary, 14., INK, cx)
                        .whitespace_normal(),
                ),
            )
            .when(!ticket.can_stop(), |r| r.child(text("已失效", 12., MUTED)))
            .when(
                ticket.can_stop()
                    && session.active
                    && session.questions.len() > 1
                    && ticket.saved.is_none(),
                |r| {
                    r.child(
                        button("go", label, Some(TEAL), enabled).on_click(cx.listener(
                            move |board, event: &ClickEvent, _, cx| {
                                if enabled && event.click_count() == 1 {
                                    board.run(action.clone(), cx);
                                }
                            },
                        )),
                    )
                },
            )
    }

    fn session(&self, ticket: &Ticket, session: &Session, cx: &Context<Self>) -> Stateful<Div> {
        let open = ticket.open_for(session);
        let primary_label = match open.as_ref() {
            Some(Action::Open { .. }) => match session.questions[0].kind.as_str() {
                "ask" => "去填表",
                "approval" => "去审批",
                _ => "打开会话",
            },
            _ => "打开会话",
        };
        let no_entry =
            open.is_none() && !ticket.ended() && !session.questions.is_empty() && !session.active;
        let ready =
            self.sync == SyncState::Current && self.pending.is_none() && self.tag_draft.is_none();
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
                        text(
                            if ticket.sessions.len() > 1 {
                                session
                                    .subject
                                    .as_ref()
                                    .map(|v| format!("{} · {v}", short_id(&session.id)))
                                    .unwrap_or_else(|| format!("会话 {}", short_id(&session.id)))
                            } else {
                                format!("会话 {}", short_id(&session.id))
                            },
                            14.,
                            INK,
                        )
                        .min_w_0()
                        .flex_1()
                        .truncate(),
                    )
                    .when_some(
                        session.waiting_since.filter(|_| ticket.can_stop()),
                        |r, n| r.child(text(library::wait_label(n), 12., AMBER)),
                    )
                    .when(
                        open.is_none()
                            && ticket.sessions.len() > 1
                            && session.questions.is_empty()
                            && !session.active,
                        |r| r.child(text("历史记录", 12., MUTED).flex_shrink_0()),
                    )
                    .child(self.copy_button(
                        SharedString::from(format!("copy-session-{}", session.id)),
                        "复制 ID",
                        session.id.clone(),
                        cx,
                    ))
                    .when_some(open.filter(|_| self.tag_draft.is_none()), |r, action| {
                        r.child(self.act_button(
                            ticket,
                            &format!("open-session-{}", session.id),
                            primary_label,
                            action,
                            true,
                            cx,
                        ))
                    }),
            )
            .when(no_entry, |r| {
                r.child(
                    text("暂时无法打开这段对话。请核对原会话和启动配置。", 13., AMBER)
                        .whitespace_normal(),
                )
            })
            .children(
                session
                    .questions
                    .iter()
                    .map(|question| self.question(ticket, session, question, cx)),
            )
            .when(
                self.flow.occupied
                    && session
                        .terminal
                        .as_ref()
                        .is_some_and(|terminal| terminal.can_save),
                |r| {
                    let rev = ticket.revision;
                    r.child(row().justify_end().child(
                        button("park", "保存并退出", None, ready).on_click(cx.listener(
                            move |b, _, _, cx| {
                                if ready {
                                    b.library.sheet = Some(Sheet::Save(rev));
                                    cx.notify()
                                }
                            },
                        )),
                    ))
                },
            )
            .when(
                ticket.sessions.iter().any(|s| s.cwd != session.cwd),
                |group| {
                    group.child(
                        text(session.cwd.clone(), 12., MUTED)
                            .w_full()
                            .whitespace_normal(),
                    )
                },
            )
            .when_some(
                session.execution.as_ref().filter(|v| !v.is_empty()),
                |group, v| group.child(text(v.clone(), 12., MUTED).whitespace_normal()),
            )
            .when_some(
                session.waiting.as_ref().filter(|v| !v.is_empty()),
                |group, v| group.child(text(v.clone(), 12., MUTED).whitespace_normal()),
            )
    }

    fn detail_body(&self, ticket: &Ticket, cx: &Context<Self>) -> Div {
        let pending = ticket
            .sessions
            .iter()
            .filter(|session| !session.questions.is_empty())
            .count();
        let execution = ticket.headline(self.dispatch()).to_owned();
        let show_execution = ticket
            .verification_status()
            .is_none_or(|status| status.label() != execution);
        column()
            .gap(px(10.))
            .child(
                self.selectable("title", ticket.name().to_owned(), 21., INK, cx)
                    .font_weight(FontWeight::BOLD)
                    .line_height(px(28.)),
            )
            .when(
                ticket.ended()
                    && ticket.on_board()
                    && self.tag_draft.is_none()
                    && ticket
                        .queue
                        .as_ref()
                        .is_some_and(|q| !q.next && !q.inspecting)
                    && ticket
                        .card
                        .as_ref()
                        .is_some_and(|c| !c.can_reconcile && c.unknown == 0)
                    && (ticket.conversation().is_none() || ticket.working_directory.is_some()),
                |body| {
                    body.child(
                        row()
                            .gap(px(8.))
                            .child(text("会话", 15., INK).font_weight(FontWeight::BOLD))
                            .child(div().flex_1())
                            .child(self.new_conversation(ticket, cx)),
                    )
                },
            )
            .when(
                ticket.can_add_session() && self.dispatch() && self.tag_draft.is_none(),
                |body| {
                    let enabled = self.sync == SyncState::Current && self.pending.is_none();
                    body.child(
                        row()
                            .gap(px(8.))
                            .child(text(
                                format!("{} 个会话", ticket.sessions.len()),
                                13.,
                                MUTED,
                            ))
                            .child(div().flex_1())
                            .child(button("add-session", "另开会话", None, enabled).on_click(
                                cx.listener(move |b, e: &ClickEvent, w, cx| {
                                    if enabled && e.click_count() == 1 {
                                        b.open_composer(false, w, cx);
                                    }
                                }),
                            )),
                    )
                },
            )
            .when(pending > 0, |body| {
                let (heading, color) = if ticket.state == "stopped" {
                    ("历史问题".to_owned(), MUTED)
                } else {
                    (
                        format!("{} 个问题等你处理", ticket.questions().count()),
                        AMBER,
                    )
                };
                body.when(ticket.saved.is_none(), |b| {
                    b.child(text(heading, 15., color).font_weight(FontWeight::BOLD))
                })
                .children(
                    ticket
                        .sessions
                        .iter()
                        .filter(|session| !session.questions.is_empty())
                        .map(|session| self.session(ticket, session, cx)),
                )
            })
            .when(ticket.sessions.len() > pending, |body| {
                let heading = "其他会话";
                body.when(pending > 0, |body| {
                    body.child(text(heading, 15., INK).font_weight(FontWeight::BOLD))
                })
                .children(
                    ticket
                        .sessions
                        .iter()
                        .filter(|session| session.questions.is_empty())
                        .map(|session| self.session(ticket, session, cx)),
                )
            })
            .when(ticket.can_discuss() && self.tag_draft.is_none(), |b| {
                b.child(
                    row()
                        .gap(px(10.))
                        .child(text("分派需要你补充信息", 14., INK).flex_1())
                        .child(self.discuss_button(ticket, cx)),
                )
            })
            .when(ticket.queued_sessions > 0, |body| {
                let held=ticket.held_head();
                let mut bar=row().gap(px(8.)).child(text(if held.is_some(){
                    format!("还有 {} 项未启动",ticket.queued_sessions)
                }else{format!("{} 项等待分派",ticket.queued_sessions)},13.,TEAL).flex_1());
                if let Some(head)=held
                    && ticket.paused!=Some(true)
                    && ticket.card.as_ref().is_some_and(|c|c.running==0 && c.unknown==0 && !c.can_reconcile)
                    && ticket.questions().next().is_none() && ticket.resource_claims.is_empty(){
                    let action=Action::Queue{ticket:ticket.id.clone(),revision:ticket.revision,op:"advance",
                        body:serde_json::json!({"ticketId":ticket.id,"revision":ticket.revision,"action":"advance","head":head})};
                    bar=bar.child(self.act_button(ticket,"advance","让下一项排队",action,false,cx));
                }
                body.child(bar)
            })
            .when(ticket.delivery.is_some(), |body| {
                body.child(self.delivery_body(ticket, cx))
            })
            .when_some(self.tag_draft.as_ref(), |body, draft| {
                body.child(self.tag_editor(ticket, draft, cx))
            })
            .when_some(ticket.card.as_ref(), |body, c| {
                let status = if show_execution
                    && (ticket.saved.is_some()
                        || pending == 0
                        || ticket.state == "stopped"
                        || c.can_reconcile
                        || c.unknown > 0)
                {
                    execution.clone()
                } else {
                    String::new()
                };
                let activity = if (self.flow.occupied || c.unknown > 0) && c.running + c.unknown > 0
                {
                    format!("    {}", library::activity(ticket))
                } else {
                    String::new()
                };
                body.when(!status.is_empty() || !activity.is_empty(), |body| {
                    body.child(text(
                        format!("{status}{activity}").trim().to_owned(),
                        13.,
                        if ticket.lane() == 0 { AMBER } else { TEAL },
                    ))
                })
            })
            .when(ticket.name() != ticket.text, |body| {
                body.child(text("最初的要求", 12., MUTED)).child(
                    self.selectable("original", ticket.text.clone(), 14., INK, cx)
                        .whitespace_normal(),
                )
            })
            .when_some(
                ticket.instruction.as_ref().filter(|i| **i != ticket.text),
                |body, request| {
                    body.child(text("本次要求", 12., MUTED))
                        .child(self.selectable("instruction", request.clone(), 14., INK, cx))
                },
            )
            .when_some(
                ticket.working_directory.as_ref().or_else(|| {
                    ticket
                        .sessions
                        .first()
                        .filter(|f| ticket.sessions.iter().all(|s| s.cwd == f.cwd))
                        .map(|s| &s.cwd)
                }),
                |body, path| {
                    body.child(text(format!("工作目录  {path}"), 13., TEAL).whitespace_normal())
                },
            )
            .when_some(ticket.project_id.as_ref(), |body, project| {
                body.child(text(format!("项目 {project}"), 12., MUTED))
            })
            .when(ticket.card.is_none(), |body| {
                body.child(text(execution.clone(), 13., TEAL))
            })
            .when(
                (ticket.state == "clarify" && pending == 0)
                    || (ticket.has_result() && ticket.delivery.is_none()),
                |body| {
                    body.when_some(
                        ticket
                            .execution
                            .as_ref()
                            .filter(|s| !s.is_empty() && **s != execution && **s != ticket.text),
                        |body, summary| {
                            body.child(text(summary.clone(), 14., INK).whitespace_normal())
                        },
                    )
                },
            )
            .when(
                matches!(ticket.state.as_str(), "review" | "unknown") && !ticket.has_failure(),
                |body| {
                    body.when_some(ticket.waiting_reason(), |body, reason| {
                        body.child(text(reason.to_owned(), 13., MUTED).whitespace_normal())
                    })
                },
            )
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
    }

    fn tag_editor(&self, ticket: &Ticket, draft: &TagDraft, cx: &Context<Self>) -> Stateful<Div> {
        let enabled = self.sync == SyncState::Current && self.pending.is_none();
        let stale = ticket.tags_revision != Some(draft.revision);
        let edit_caption = if draft.selected.is_some() {
            "应用"
        } else {
            "＋"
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
                    .child(div().min_w_0().flex_1().child(if self.pending.is_some() {
                        text("正在保存标签…", 13., MUTED).into_any_element()
                    } else {
                        self.tag_input.clone().into_any_element()
                    }))
                    .child(
                        button(
                            "apply-tag",
                            edit_caption,
                            None,
                            self.pending.is_none()
                                && self
                                    .tag_input
                                    .read(cx)
                                    .value()
                                    .is_some_and(|v| !v.trim().is_empty()),
                        )
                        .on_click(cx.listener(|board, _, _, cx| {
                            board.apply_tag_input(false, cx);
                        })),
                    )
                    .when(draft.selected.is_some(), |line| {
                        line.child(
                            button("remove-tag", "移除标签", None, self.pending.is_none())
                                .on_click(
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
                                button("reload-tags", "放弃草稿并载入最新", None, enabled)
                                    .on_click(cx.listener(|board, _, window, cx| {
                                        board.show_tab("task", cx);
                                        board.open_tag_editor(window, cx);
                                    })),
                            )
                    })
                    .child(
                        button("cancel-tags", "放弃修改", None, self.pending.is_none()).on_click(
                            cx.listener(|board, _, window, cx| {
                                board.request_close(false, window, cx);
                            }),
                        ),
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

    fn detail(&self, id: &str, cx: &Context<Self>) -> Div {
        let ticket = self.tickets().iter().find(|ticket| ticket.id == id);
        let mut panel = column()
            .id("detail")
            .occlude()
            .w(px(716.))
            .h_full()
            .max_w(relative(0.97))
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
                .child(text(format!("任务 {}", short_id(id)), 13., MUTED).truncate())
                .when_some(
                    if let SyncState::Unavailable(problem) = self.sync {
                        Some(problem.message())
                    } else {
                        None
                    },
                    |h, msg| h.child(text(msg, 13., AMBER)),
                )
                .when_some(ticket.and_then(Ticket::scope_label), |header, scope| {
                    header.child(
                        text(scope, 12., TEAL)
                            .px(px(6.))
                            .rounded(px(4.))
                            .bg(rgb(0xe5f3ed)),
                    )
                })
                .child(div().flex_1())
                .when_some(
                    ticket.filter(|t| {
                        self.tag_draft.is_none() && (t.has_failure() || t.error_summary.is_some())
                    }),
                    |header, t| header.child(self.error_button(t, cx)),
                )
                .when(
                    ticket
                        .is_some_and(|ticket| ticket.on_board() && ticket.tags_revision.is_some())
                        && self.tag_draft.is_none(),
                    |header| {
                        let enabled = self.sync == SyncState::Current && self.pending.is_none();
                        header.child(button("edit-tags", "编辑标签", None, enabled).on_click(
                            cx.listener(|board, _, window, cx| {
                                board.show_tab("task", cx);
                                board.open_tag_editor(window, cx);
                            }),
                        ))
                    },
                )
                .when_some(
                    ticket.filter(|t| t.card.is_some() && self.tag_draft.is_none()),
                    |header, t| header.child(self.copy_card(t, cx)),
                )
                .child(
                    button(
                        "close",
                        if self.library.view == "board" {
                            "返回看板"
                        } else {
                            "返回列表"
                        },
                        None,
                        true,
                    )
                    .on_click(cx.listener(|board, _, w, cx| board.request_close(true, w, cx))),
                ),
        );
        if let Some(ticket) = ticket {
            if self.tag_draft.is_none() && self.library.sheet.is_none() {
                panel = panel.child(self.inspector_tabs(ticket, cx));
            }
            if self.flow.tab != "task"
                && let Some((msg, bad)) = &self.notice
            {
                panel = panel.child(text(msg.clone(), 13., if *bad { AMBER } else { TEAL }));
            }
            panel = panel.child(
                column()
                    .id("detail-scroll")
                    .min_h_0()
                    .flex_1()
                    .pr(px(5.))
                    .track_scroll(&self.detail_scroll)
                    .overflow_y_scroll()
                    .child(if self.flow.tab == "task" {
                        self.detail_body(ticket, cx)
                    } else {
                        self.inspect_body(ticket, cx)
                    }),
            );
            if let Some(sheet) = self.library.sheet.filter(|s| *s != Sheet::Limits) {
                panel = panel.child(self.sheet(sheet, cx));
            } else if self.tag_draft.is_none() {
                panel = panel.child(self.work_bar(ticket, cx));
            }
        } else {
            panel = panel.child(text("正在同步工单…", 14., MUTED));
        }
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_end()
            .child(
                div()
                    .id("scrim")
                    .absolute()
                    .inset_0()
                    .bg(rgba(0x152a405c))
                    .on_click(cx.listener(|board, _, w, cx| board.request_close(true, w, cx))),
            )
            .child(panel)
    }
}

impl Render for Board {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut lanes: [Vec<&Ticket>; 4] = std::array::from_fn(|_| Vec::new());
        for ticket in self.tickets().iter().filter(|ticket| {
            ticket.matches(&self.tags)
                && (!self.flow.occupied
                    || ticket
                        .card
                        .as_ref()
                        .is_some_and(|c| c.running + c.unknown > 0))
        }) {
            lanes[ticket.lane()].push(ticket);
        }
        lanes[3].sort_by_key(|t| t.queue.as_ref().map_or(0, |q| q.pos));
        let visible = lanes.iter().map(Vec::len).sum::<usize>();
        let filters = row()
            .id("filters")
            .child(self.views_bar(cx))
            .gap(px(6.))
            .min_w_0()
            .overflow_x_scroll()
            .when(
                self.snapshot.is_some() && self.library.view == "board" && !self.tags.is_empty(),
                |line| {
                    line.child(
                        text(format!("同时包含以下标签 · {visible} 件"), 13., MUTED)
                            .whitespace_nowrap(),
                    )
                },
            )
            .when(self.library.view == "board", |bar| {
                bar.children(self.tags.iter().map(|tag| self.tag(tag, cx)))
            })
            .when(self.library.view == "board" && self.tags.len() > 1, |bar| {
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
            .capture_any_mouse_down(cx.listener(|b, _, _, cx| {
                if b.flow.selection.take().is_some() {
                    cx.notify()
                }
            }))
            .on_key_down(cx.listener(|board, key: &KeyDownEvent, window, cx| {
                if (key.keystroke.modifiers.control || key.keystroke.modifiers.platform)
                    && key.keystroke.key == "c"
                    && let Some(value) = board.flow.selected_text()
                {
                    cx.write_to_clipboard(ClipboardItem::new_string(value.to_owned()));
                    cx.stop_propagation();
                    return;
                }
                if board.vault.list {
                    if key.keystroke.key == "escape" {
                        board.vault.list = false;
                        cx.notify()
                    }
                    cx.stop_propagation();
                    return;
                }
                if board.queue_dialog.is_some() {
                    if key.keystroke.key == "escape" {
                        board.dismiss_queue(window, cx)
                    }
                    cx.stop_propagation();
                    return;
                }
                if board.errors.is_some() {
                    if key.keystroke.key == "escape" {
                        board.errors = None;
                        board.focus.focus(window);
                        cx.notify()
                    }
                    cx.stop_propagation();
                    return;
                }
                if board.composer.opened() {
                    board.composer_key(key, window, cx);
                    return;
                }
                if key.keystroke.key == "escape" {
                    if board.flow.restore.take().is_some() {
                        board.notice = None;
                        cx.notify()
                    } else if board.flow.form.take().is_some() {
                        board.focus.focus(window);
                        cx.notify()
                    } else if board.library.sheet.is_some() {
                        board.close_sheet(window, cx)
                    } else if board.tag_draft.is_some() {
                        if board.tag_input.read(cx).value().is_some() {
                            board.request_close(false, window, cx)
                        }
                    } else {
                        board.select(None, cx)
                    }
                } else if key.keystroke.key == "enter"
                    && board.library.sheet.is_none()
                    && board.library.view != "board"
                {
                    board.run_search(cx)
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
                    .child(filters)
                    .when(self.library.feedback.is_some(), |c| {
                        c.child(self.banner(cx))
                    })
                    .child(if self.library.view != "board" {
                        self.history_list(cx)
                    } else {
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(16.))
                            .flex_1()
                            .min_h_0()
                            .children(
                                [3, 1, 0, 2]
                                    .into_iter()
                                    .map(|i| self.lane(i, &lanes[i], cx)),
                            )
                    }),
            )
            .when_some(
                self.selected.as_deref().filter(|_| {
                    self.errors.is_none() && !self.composer.opened() && !self.flow.quick
                }),
                |board, id| board.child(self.detail(id, cx)),
            )
            .when_some(
                self.library.sheet.filter(|s| *s == Sheet::Limits),
                |board, sheet| board.child(self.sheet(sheet, cx)),
            )
            .when_some(self.errors.as_ref(), |board, d| {
                board.child(d.render(self.selected.is_some(), cx))
            })
            .when(self.composer.opened(), |board| {
                board.child(self.composer_view(cx))
            })
            .when_some(self.queue_dialog.as_ref(), |b, d| {
                b.child(self.queue_prompt(d, cx))
            })
            .when(self.vault.list, |b| b.child(self.draft_dialog(cx)))
    }
}

fn main() {
    #[cfg(windows)]
    if updates::install_dir().is_some_and(|p| p.join(".workbench-installing").exists())
        && std::env::var_os(updates::UPDATE_ENV).is_none()
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONWARNING, MB_OK, MessageBoxW};
        let title = "OMP 工作台\0".encode_utf16().collect::<Vec<_>>();
        let text = "发现尚未完成的升级。请先核对原安装和备份，再从托盘入口启动。\0"
            .encode_utf16()
            .collect::<Vec<_>>();
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                text.as_ptr(),
                title.as_ptr(),
                MB_ICONWARNING | MB_OK,
            );
        }
        return;
    }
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
