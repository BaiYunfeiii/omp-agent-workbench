//! Settings and the single board intake form. All RPC runs off the UI thread.
use super::*;
use crate::gateway::{Candidate, Settings, Submission};
use std::{fs, io::Write, path::PathBuf};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Panel {
    Task,
    Settings,
    FirstRun,
}

pub(super) struct Composer {
    panel: Option<Panel>,
    settings: Option<Settings>,
    draft_dir: Option<String>,
    once: Option<String>,
    request: Entity<TagInput>,
    search: Entity<TagInput>,
    session: Option<Candidate>,
    reply: Option<gateway::Clarification>,
    saved_draft: Option<(String, Option<Candidate>, Option<String>)>,
    choices: Option<Vec<Candidate>>,
    next: Option<String>,
    busy: bool,
    loading: bool,
    error: Option<String>,
    retry: Option<Submission>,
    generation: u64,
    cursor: usize,
    list_scroll: ScrollHandle,
    last_search: String,
}

impl Composer {
    pub(super) fn new(cx: &mut Context<Board>) -> Self {
        let request = cx.new(|cx| TagInput::editor(cx, "说说你想要的结果，或者接下来的工作…", 4));
        let search = cx.new(|cx| TagInput::editor(cx, "搜索标题、目录、会话 ID", 1));
        cx.observe(&request, |_: &mut Board, _, cx| cx.notify())
            .detach();
        cx.observe(&search, |board: &mut Board, search, cx| {
            let draft = &mut board.composer;
            let query = search.read(cx).value().unwrap_or_default();
            if draft.last_search != query {
                draft.cursor = 0;
                draft.last_search = query.to_owned();
            }
            cx.notify();
        })
        .detach();
        Self {
            request,
            search,
            panel: None,
            settings: None,
            draft_dir: None,
            once: None,
            session: None,
            reply: None,
            saved_draft: None,
            choices: None,
            next: None,
            busy: false,
            loading: false,
            error: None,
            retry: None,
            generation: 0,
            cursor: 0,
            last_search: String::new(),
            list_scroll: ScrollHandle::new(),
        }
    }

    fn restore(&mut self, cx: &mut Context<Board>) {
        self.reply = None;
        if let Some((body, session, once)) = self.saved_draft.take() {
            self.request
                .update(cx, |input, cx| input.replace_all(body, cx));
            self.session = session;
            self.once = once;
        }
    }
    fn cwd(&self) -> Option<&str> {
        self.session
            .as_ref()
            .map(|s| s.cwd.as_str())
            .or(self.once.as_deref())
            .or_else(|| self.settings.as_ref()?.cwd.as_deref())
    }

    fn selection(&self, cx: &App) -> Vec<Candidate> {
        let query = self
            .search
            .read(cx)
            .value()
            .unwrap_or_default()
            .trim()
            .to_lowercase();
        self.choices
            .iter()
            .flatten()
            .filter(|c| {
                query.is_empty()
                    || [&c.session_id, &c.cwd, c.title.as_ref().unwrap_or(&c.cwd)]
                        .iter()
                        .any(|s| s.to_lowercase().contains(&query))
            })
            .cloned()
            .collect()
    }

    fn valid(&self, cx: &App) -> bool {
        if self.busy || self.settings.is_none() || self.choices.is_some() {
            return false;
        }
        if self.retry.is_some() {
            return true;
        }
        self.cwd().is_some()
            && self
                .request
                .read(cx)
                .value()
                .is_some_and(|s| !s.trim().is_empty() && s.len() <= 30000)
    }

    pub(super) fn opened(&self) -> bool {
        self.panel.is_some()
    }
}

// Keep only unacknowledged requests. A client restart must not turn a retry into a new event.
// Each database has a random stable instance ID. Never send a pending item to a different DB.
fn pending_root(instance: &str) -> Option<PathBuf> {
    if instance.len() != 32 || !instance.bytes().all(|ch| ch.is_ascii_hexdigit()) {
        return None;
    }
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .map(|root| {
            root.join("OMP-Agent-Workbench")
                .join("pending")
                .join(instance)
        })
}
fn pending_path(request: &Submission) -> Option<PathBuf> {
    let id = uuid::Uuid::parse_str(&request.event_id).ok()?;
    Some(pending_root(&request.instance)?.join(format!("{id}.json")))
}
fn pending(instance: &str) -> Result<Option<Submission>, Problem> {
    let error = Problem::Configuration("未能读取本机待核对记录");
    let root = pending_root(instance).ok_or(error)?;
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(error),
    };
    for entry in entries {
        let path = entry.map_err(|_| error)?.path();
        if path.extension().is_none_or(|s| s != "json") {
            continue;
        }
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return Err(error),
        };
        let request: Submission = serde_json::from_slice(&bytes)
            .map_err(|_| Problem::Configuration("待核对记录损坏，请检查本机 pending 目录"))?;
        if pending_path(&request).as_ref() != Some(&path) {
            return Err(Problem::Protocol);
        }
        return Ok(Some(request));
    }
    Ok(None)
}
fn remember(request: &Submission) -> std::io::Result<()> {
    let path =
        pending_path(request).ok_or_else(|| std::io::Error::other("missing pending directory"))?;
    fs::create_dir_all(path.parent().unwrap())?;
    let tmp = path.with_extension("tmp");
    let mut f = fs::File::create_new(&tmp)?;
    f.write_all(&serde_json::to_vec(request)?)?;
    f.sync_all()?;
    drop(f);
    fs::rename(tmp, path)
}

impl Board {
    pub(super) fn open_composer(
        &mut self,
        settings: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.client.clone() else {
            return;
        };
        if self.composer.opened() || self.sync != SyncState::Current || self.pending.is_some() {
            return;
        }
        let reply = self
            .selected
            .as_ref()
            .and_then(|id| self.tickets().iter().find(|t| &t.id == id))
            .filter(|t| !settings && t.state == "clarify" && t.scope.as_deref() == Some("agent"))
            .and_then(|t| {
                Some((
                    gateway::Clarification {
                        ticket_id: t.id.clone(),
                        ticket_revision: t.revision,
                    },
                    t.working_directory.clone()?,
                ))
            });
        if self.selected.is_some() && reply.is_none() {
            return;
        }
        let draft = &mut self.composer;
        if let Some((follow, cwd)) = reply {
            draft.saved_draft = Some((
                draft
                    .request
                    .read(cx)
                    .value()
                    .unwrap_or_default()
                    .to_owned(),
                draft.session.take(),
                draft.once.take(),
            ));
            draft
                .request
                .update(cx, |input, cx| input.replace_all(String::new(), cx));
            draft.reply = Some(follow);
            draft.once = Some(cwd);
        }
        draft.panel = Some(if settings {
            Panel::Settings
        } else {
            Panel::Task
        });
        draft.settings = None;
        draft.error = None;
        draft.loading = true;
        draft.generation += 1;
        let generation = draft.generation;
        if !settings {
            draft.request.read(cx).focus(window);
        }
        let executor = cx.background_executor().clone();
        cx.spawn(async move |board, cx| {
            let reply = executor
                .spawn(async move {
                    let options = client.settings()?;
                    let retry = if settings {
                        None
                    } else {
                        pending(&options.instance)?
                    };
                    Ok::<_, Problem>((options, retry))
                })
                .await;
            let _ = board.update(cx, |board, cx| {
                let draft = &mut board.composer;
                if draft.generation != generation {
                    return;
                }
                draft.loading = false;
                match reply {
                    Ok((options, retry)) => {
                        draft.draft_dir = options.cwd.clone();
                        if !settings {
                            if let Some(request) = &retry {
                                draft.request.update(cx, |edit, cx| {
                                    edit.replace_all(request.text.clone(), cx)
                                });
                                draft.reply = request.clarify.clone();
                                draft.session = request.session.clone();
                                draft.once = Some(request.cwd.clone());
                            }
                            draft.retry = retry;
                        }
                        draft.settings = Some(options);
                    }
                    Err(error) => draft.error = Some(error.message().into()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn dismiss(&mut self, cx: &mut Context<Self>) {
        let draft = &mut self.composer;
        if draft.busy {
            return;
        }
        draft.generation += 1;
        draft.loading = false;
        draft.error = None;
        if draft.choices.take().is_some() {
            draft
                .search
                .update(cx, |edit, cx| edit.replace_all(String::new(), cx));
        } else if draft.panel == Some(Panel::FirstRun) {
            draft.panel = Some(Panel::Task)
        } else {
            draft.panel = None;
            draft.restore(cx);
        }
        cx.notify();
    }

    pub(super) fn composer_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = &event.keystroke;
        let draft = &mut self.composer;
        if draft.busy
            || draft.request.read(cx).value().is_none()
            || draft.search.read(cx).value().is_none()
        {
            return;
        }
        if key.key == "escape" {
            self.dismiss(cx);
        } else if draft.panel == Some(Panel::Task) && draft.choices.is_some() {
            let items = draft.selection(cx);
            match key.key.as_str() {
                "up" | "down" => {
                    let next = if key.key == "down" {
                        (draft.cursor + 1..items.len()).find(|i| items[*i].blocked.is_none())
                    } else {
                        (0..draft.cursor.min(items.len()))
                            .rev()
                            .find(|i| items[*i].blocked.is_none())
                    };
                    if let Some(index) = next {
                        draft.cursor = index;
                        draft.list_scroll.scroll_to_item(index);
                    }
                }
                "enter" => {
                    if let Some(item) = items.get(draft.cursor).filter(|c| c.blocked.is_none()) {
                        draft.session = Some(item.clone());
                        self.dismiss(cx);
                    } else if items.is_empty()
                        && uuid::Uuid::parse_str(draft.last_search.trim()).is_ok()
                    {
                        self.list_sessions(false, window, cx);
                    }
                }
                _ => return,
            }
        } else if key.key == "enter" && key.modifiers.control && draft.panel == Some(Panel::Task) {
            self.submit_task(cx);
        } else {
            return;
        }
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }

    fn choose_folder(&mut self, temporary: bool, cx: &mut Context<Self>) {
        if self.composer.busy {
            return;
        }
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("选择 Agent 工作目录".into()),
        });
        let generation = self.composer.generation;
        self.composer.busy = true;
        cx.spawn(async move |board, cx| {
            let result = receiver.await;
            let _ = board.update(cx, |board, cx| {
                let draft = &mut board.composer;
                if draft.generation != generation {
                    return;
                }
                draft.busy = false;
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.first().and_then(|p| p.to_str()) {
                            if temporary {
                                draft.once = Some(path.into());
                            } else {
                                draft.draft_dir = Some(path.into());
                            }
                            draft.error = None;
                        }
                    }
                    Ok(Ok(None)) => {}
                    _ => draft.error = Some("无法打开文件夹选择器".into()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn save_directory(&mut self, cx: &mut Context<Self>) {
        let draft = &mut self.composer;
        if draft.busy || self.sync != SyncState::Current {
            return;
        }
        let (Some(client), Some(settings), Some(path)) = (
            self.client.clone(),
            draft.settings.clone(),
            draft.draft_dir.clone(),
        ) else {
            return;
        };
        draft.busy = true;
        let executor = cx.background_executor().clone();
        cx.spawn(async move |board, cx| {
            let result = executor
                .spawn(async move { client.save_directory(&settings, &path) })
                .await;
            let _ = board.update(cx, |board, cx| {
                let draft = &mut board.composer;
                draft.busy = false;
                match result {
                    Ok(saved) => {
                        draft.settings = Some(saved);
                        board.dismiss(cx);
                    }
                    Err(Problem::Stale) => {
                        draft.error = Some("设置已更新，请关闭后重新打开".into())
                    }
                    Err(Problem::Permission | Problem::Rejected) => {
                        draft.error = Some("请选可访问的目录。派工开启时须在可信项目内。".into())
                    }
                    Err(e) => draft.error = Some(e.message().into()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn list_sessions(&mut self, more: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let draft = &mut self.composer;
        if draft.loading || draft.busy || draft.retry.is_some() {
            return;
        }
        draft.error = None;
        draft.loading = true;
        if !more {
            draft.choices = Some(vec![]);
            draft.next = None;
            draft.cursor = 0;
            draft.list_scroll.set_offset(Point::default());
        }
        draft.search.read(cx).focus(window);
        let cursor = draft.next.clone();
        let exact = (!more)
            .then(|| {
                uuid::Uuid::parse_str(draft.last_search.trim())
                    .ok()
                    .map(|id| id.to_string())
            })
            .flatten();
        let generation = draft.generation;
        let executor = cx.background_executor().clone();
        cx.spawn(async move |board, cx| {
            let reply = executor
                .spawn(async move { client.sessions(cursor, exact) })
                .await;
            let _ = board.update(cx, |board, cx| {
                let draft = &mut board.composer;
                if draft.generation != generation {
                    return;
                }
                draft.loading = false;
                match reply {
                    Ok(page) => {
                        draft.next = page.next_cursor;
                        let choices = draft.choices.get_or_insert_with(Vec::new);
                        for item in page.sessions {
                            if let Some(existing) =
                                choices.iter_mut().find(|s| s.session_id == item.session_id)
                            {
                                if *existing != item {
                                    existing.blocked = Some("会话身份有变化，请刷新".into())
                                }
                            } else {
                                choices.push(item)
                            }
                        }
                    }
                    Err(_) => draft.error = Some("会话查询失败，请检查 OMP 启动配置后重试".into()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn submit_task(&mut self, cx: &mut Context<Self>) {
        let draft = &mut self.composer;
        if self.sync != SyncState::Current || !draft.valid(cx) {
            return;
        }
        let (Some(client), Some(settings)) = (self.client.clone(), draft.settings.as_ref()) else {
            return;
        };
        let retry = draft.retry.is_some();
        let input = draft.retry.clone().unwrap_or_else(|| Submission {
            event_id: uuid::Uuid::new_v4().to_string(),
            instance: settings.instance.clone(),
            revision: settings.revision,
            config: settings.config.clone(),
            text: draft.request.read(cx).value().unwrap().to_string(),
            cwd: draft.cwd().unwrap().into(),
            one_time: draft.once.is_some() && draft.session.is_none() && draft.reply.is_none(),
            clarify: draft.reply.clone(),
            session: draft.session.clone(),
        });
        draft.error = None;
        draft.busy = true;
        let executor = cx.background_executor().clone();
        cx.spawn(async move |board, cx| {
            let (result, unknown, request) = executor
                .spawn(async move {
                    if !retry && remember(&input).is_err() {
                        return (
                            Err(Problem::Configuration(
                                "另有待核对的提交或本地记录不可写，请重新打开",
                            )),
                            false,
                            input,
                        );
                    }
                    let response = client.submit(&input);
                    let unknown = matches!(response, Err(Problem::Offline | Problem::Protocol));
                    if !unknown && let Some(path) = pending_path(&input) {
                        let _ = fs::remove_file(path);
                    }
                    (response, unknown, input)
                })
                .await;
            let _ = board.update(cx, |board, cx| {
                let draft = &mut board.composer;
                draft.busy = false;
                match result {
                    Ok(receipt) => {
                        draft.panel = None;
                        draft.session = None;
                        draft.retry = None;
                        draft.once = None;
                        draft
                            .request
                            .update(cx, |edit, cx| edit.replace_all(String::new(), cx));
                        draft.restore(cx);
                        board.select(Some(receipt.ticket_id), cx);
                        board.notice = Some((
                            if receipt.state == "paused" {
                                "已受理 · 未开启派工，已暂缓"
                            } else {
                                "已受理，等待执行"
                            }
                            .into(),
                            false,
                        ));
                    }
                    Err(error) => {
                        draft.retry = unknown.then_some(request);
                        draft.error = Some(
                            match error {
                                Problem::Stale => "目录、任务或会话已变化，请重新打开并核对",
                                Problem::Permission => "无权在所选目录启动，请核对可信配置",
                                Problem::Rejected => "未受理，请检查正文、目录和会话",
                                _ => error.message(),
                            }
                            .into(),
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn composer_view(&self, cx: &Context<Self>) -> Div {
        let draft = &self.composer;
        let settings = draft.panel != Some(Panel::Task);
        let enabled = self.sync == SyncState::Current && !draft.busy;
        let title = if settings {
            "工作台设置"
        } else if draft.reply.is_some() {
            "补充原委托"
        } else {
            "新建任务"
        };
        let mut panel = column()
            .id("compose-panel")
            .occlude()
            .w(px(634.))
            .max_h(relative(0.94))
            .gap(px(11.))
            .px(px(23.))
            .py(px(19.))
            .bg(rgb(0xffffff))
            .rounded(px(15.))
            .shadow_lg()
            .child(
                row()
                    .child(text(title, 20., INK).font_weight(FontWeight::BOLD))
                    .child(div().flex_1())
                    .child(
                        button("dismiss-compose", "关闭", None, !draft.busy)
                            .on_click(cx.listener(|b, _, _, cx| b.dismiss(cx))),
                    ),
            );
        if let Some(pref) = &draft.settings {
            if settings {
                panel = panel
                    .child(
                        row()
                            .child(
                                text("Agent 默认工作目录", 14., INK)
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(div().flex_1())
                            .child(
                                button("choose-directory", "选择文件夹", None, enabled).on_click(
                                    cx.listener(|b, _, _, cx| b.choose_folder(false, cx)),
                                ),
                            ),
                    )
                    .child(
                        column()
                            .id("directory-scroll")
                            .max_h(px(108.))
                            .overflow_y_scroll()
                            .bg(rgb(0xf3f6f8))
                            .p(px(10.))
                            .rounded(px(8.))
                            .child(directory_text(draft.draft_dir.as_deref())),
                    )
                    .child(text(
                        "多个仓库可共用一个上级目录。只影响之后提交的新任务，已有会话沿用原目录。",
                        13.,
                        MUTED,
                    ))
                    .child(text(
                        if pref.dispatch {
                            "自动派工已开启，请选择启动配置允许的目录。"
                        } else {
                            "当前仅收件。保存目录不会开启自动派工。"
                        },
                        13.,
                        if pref.dispatch { TEAL } else { AMBER },
                    ))
                    .child(
                        row().justify_end().child(
                            button(
                                "save-directory",
                                "保存",
                                Some(TEAL),
                                enabled && draft.draft_dir.is_some(),
                            )
                            .on_click(cx.listener(|b, _, _, cx| b.save_directory(cx))),
                        ),
                    );
            } else if draft.choices.is_some() {
                panel = panel.child(self.session_picker(cx));
            } else {
                let current = draft.session.as_ref();
                let pending = draft.retry.is_some();
                let locked = draft.busy || pending;
                let mut body = column()
                    .gap(px(8.))
                    .min_h_0()
                    .id("form-body")
                    .overflow_y_scroll();
                body = body
                    .child(text("想让 Agent 做什么？", 14., INK).font_weight(FontWeight::SEMIBOLD));
                if locked {
                    body = body.child(
                        text(
                            draft
                                .request
                                .read(cx)
                                .value()
                                .unwrap_or_default()
                                .to_string(),
                            14.,
                            INK,
                        )
                        .whitespace_normal(),
                    );
                } else {
                    body = body.child(draft.request.clone())
                }
                if let Some(reply) = &draft.reply {
                    body = body
                        .child(text(format!("沿用工单 {}", reply.ticket_id), 13., TEAL))
                        .child(directory_text(draft.cwd()));
                } else {
                    let session_line = current.map_or_else(
                        || "新开会话".to_string(),
                        |s| {
                            format!(
                                "{} · …{}",
                                s.title.as_deref().unwrap_or("未命名会话"),
                                suffix(&s.session_id)
                            )
                        },
                    );
                    body = body
                        .child(text("已有会话（选填）", 13., MUTED))
                        .child(
                            row()
                                .gap(px(6.))
                                .id("open-sessions")
                                .rounded(px(7.))
                                .px(px(10.))
                                .h(px(36.))
                                .border_1()
                                .border_color(rgb(0xc7d6da))
                                .child(text(session_line, 14., INK).min_w_0().truncate().flex_1())
                                .when(current.is_some() && !locked, |bar| {
                                    bar.child(button("clear-session", "清除", None, true).on_click(
                                        cx.listener(|b, _, _, cx| {
                                            cx.stop_propagation();
                                            b.composer.session = None;
                                            b.composer.error = None;
                                            cx.notify();
                                        }),
                                    ))
                                })
                                .child(text(
                                    if pref.sessions {
                                        "选择  ▾"
                                    } else {
                                        "未配置 OMP"
                                    },
                                    13.,
                                    if pref.sessions { TEAL } else { MUTED },
                                ))
                                .when(enabled && pref.sessions && !locked, |bar| {
                                    bar.cursor_pointer().on_click(cx.listener(
                                        |b, _, window, cx| b.list_sessions(false, window, cx),
                                    ))
                                }),
                        )
                        .when_some(current, |content, item| {
                            content.child(text(
                                item.ticket_id
                                    .as_ref()
                                    .map(|s| format!("沿用工单 {s}"))
                                    .unwrap_or_else(|| "接续原会话，自动新建工单".into()),
                                12.,
                                TEAL,
                            ))
                        })
                        .child(
                            row()
                                .gap(px(8.))
                                .mt(px(3.))
                                .child(text(
                                    if current.is_some() {
                                        "原会话目录"
                                    } else if draft.once.is_some() {
                                        "本次工作目录"
                                    } else {
                                        "默认工作目录"
                                    },
                                    13.,
                                    MUTED,
                                ))
                                .child(div().flex_1())
                                .when(current.is_none() && !locked, |bar| {
                                    bar.child(
                                        button(
                                            "once",
                                            if draft.cwd().is_some() {
                                                "仅本次更换"
                                            } else {
                                                "去设置"
                                            },
                                            None,
                                            enabled,
                                        )
                                        .on_click(
                                            cx.listener(|b, _, _, cx| {
                                                if b.composer.cwd().is_none() {
                                                    b.composer.panel = Some(Panel::FirstRun);
                                                    cx.notify();
                                                } else {
                                                    b.choose_folder(true, cx);
                                                }
                                            }),
                                        ),
                                    )
                                })
                                .when(
                                    current.is_none() && draft.once.is_some() && !locked,
                                    |bar| {
                                        bar.child(
                                            button("reset-once", "恢复默认", None, true).on_click(
                                                cx.listener(|b, _, _, cx| {
                                                    b.composer.once = None;
                                                    cx.notify();
                                                }),
                                            ),
                                        )
                                    },
                                ),
                        )
                        .child(directory_text(draft.cwd()));
                }
                let status = if pending {
                    "上次结果不明，按原编号核对。若未送达将完成投递。"
                } else if !pref.dispatch {
                    "仅收件 · 提交后暂缓，开启派工后须手动继续"
                } else {
                    "Ctrl + Enter 提交"
                };
                panel = panel.child(body).child(
                    row()
                        .gap(px(8.))
                        .child(
                            text(
                                status,
                                12.,
                                if !pref.dispatch || pending {
                                    AMBER
                                } else {
                                    MUTED
                                },
                            )
                            .flex_1()
                            .whitespace_normal(),
                        )
                        .child(
                            button(
                                "submit-task",
                                if draft.busy {
                                    "处理中…"
                                } else if pending {
                                    "核对本次提交"
                                } else {
                                    "提交任务"
                                },
                                Some(TEAL),
                                enabled && draft.valid(cx),
                            )
                            .on_click(cx.listener(
                                |b, e: &ClickEvent, _, cx| {
                                    if e.click_count() == 1 {
                                        b.submit_task(cx)
                                    }
                                },
                            )),
                        ),
                );
            }
        } else if draft.loading {
            panel = panel.child(text("正在读取工作目录…", 14., MUTED));
        }
        if self.sync != SyncState::Current {
            panel = panel.child(text("等待工作台重新连接", 13., AMBER));
        }
        if let Some(message) = draft.error.as_ref() {
            panel = panel.child(text(message.clone(), 13., AMBER));
        }
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("compose-backdrop")
                    .occlude()
                    .absolute()
                    .inset_0()
                    .bg(rgba(0x152a405c)),
            )
            .child(panel)
    }

    fn session_picker(&self, cx: &Context<Self>) -> Div {
        let draft = &self.composer;
        let items = draft.selection(cx);
        let mut list = column()
            .id("session-list")
            .track_scroll(&draft.list_scroll)
            .max_h(px(245.))
            .overflow_y_scroll()
            .gap(px(3.));
        for (i, item) in items.iter().enumerate() {
            let selected = item.clone();
            let available = item.blocked.is_none();
            let description = item.blocked.clone().unwrap_or_else(|| {
                if item.ticket_id.is_some() {
                    "沿用原单".into()
                } else {
                    "新建工单".into()
                }
            });
            let time = chrono::DateTime::parse_from_rfc3339(&item.updated_at)
                .map(|d| {
                    d.with_timezone(&chrono::Local)
                        .format("%m-%d %H:%M")
                        .to_string()
                })
                .unwrap_or_default();
            list = list.child(
                row()
                    .id(("session", i))
                    .p(px(7.))
                    .rounded(px(7.))
                    .flex_shrink_0()
                    .gap(px(8.))
                    .bg(rgb(if i == draft.cursor {
                        0xe4f3ee
                    } else {
                        0xf6f8fa
                    }))
                    .child(
                        column()
                            .min_w_0()
                            .flex_1()
                            .child(
                                text(
                                    item.title.clone().unwrap_or_else(|| "未命名会话".into()),
                                    14.,
                                    INK,
                                )
                                .truncate(),
                            )
                            .child(
                                text(
                                    format!(
                                        "…{} · {}",
                                        suffix(&item.session_id),
                                        path_tail(&item.cwd)
                                    ),
                                    12.,
                                    MUTED,
                                )
                                .truncate(),
                            ),
                    )
                    .child(
                        column()
                            .items_end()
                            .child(text(description, 12., if available { TEAL } else { AMBER }))
                            .child(text(time, 12., MUTED)),
                    )
                    .when(available, |line| {
                        line.cursor_pointer()
                            .hover(|s| s.bg(rgb(0xe4f3ee)))
                            .on_click(cx.listener(move |b, _, _, cx| {
                                b.composer.session = Some(selected.clone());
                                b.dismiss(cx);
                            }))
                    }),
            );
        }
        if items.is_empty() {
            list = list.child(
                text(
                    if draft.loading {
                        "正在查询 OMP…"
                    } else {
                        "没有匹配的可见会话"
                    },
                    13.,
                    MUTED,
                )
                .p(px(10.)),
            );
        }
        column()
            .gap(px(10.))
            .min_h_0()
            .child(text("已有会话 · 仅显示可信工作目录内的会话", 13., MUTED))
            .child(draft.search.clone())
            .child(list)
            .child(
                row()
                    .gap(px(10.))
                    .child(
                        button("cancel-picker", "返回", None, true)
                            .on_click(cx.listener(|b, _, _, cx| b.dismiss(cx))),
                    )
                    .child(div().flex_1())
                    .child(
                        button(
                            "refresh-picker",
                            if uuid::Uuid::parse_str(draft.last_search.trim()).is_ok() {
                                "查找完整 ID"
                            } else {
                                "刷新"
                            },
                            None,
                            !draft.loading,
                        )
                        .on_click(
                            cx.listener(|b, _, window, cx| b.list_sessions(false, window, cx)),
                        ),
                    )
                    .when(draft.next.is_some(), |bar| {
                        bar.child(
                            button("next-page", "加载更多", None, !draft.loading).on_click(
                                cx.listener(|b, _, window, cx| b.list_sessions(true, window, cx)),
                            ),
                        )
                    }),
            )
    }
}
fn suffix(id: &str) -> &str {
    id.get(id.len().saturating_sub(6)..).unwrap_or(id)
}

fn path_tail(path: &str) -> String {
    let n = path.chars().count();
    if n <= 36 {
        path.to_owned()
    } else {
        format!("…{}", path.chars().skip(n - 36).collect::<String>())
    }
}

fn directory_text(path: Option<&str>) -> Div {
    // Break long path components visually. Never change the path used for launch.
    let mut display = String::new();
    let mut units = 0;
    for ch in path.unwrap_or("尚未设置").chars() {
        units += if ch.is_ascii() { 1 } else { 2 };
        if units > 68 {
            display.push('\n');
            units = if ch.is_ascii() { 1 } else { 2 };
        }
        display.push(ch);
    }
    text(display, 13., INK).w_full().whitespace_normal()
}
