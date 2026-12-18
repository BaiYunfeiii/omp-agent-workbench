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
    manual: bool,
    idle: Entity<TagInput>,
    draft_dir: Option<String>,
    folder_picked: bool,
    once: Option<String>,
    request: Entity<TagInput>,
    search: Entity<TagInput>,
    session: Option<Candidate>,
    saved_draft: Option<(String, Option<Candidate>, Option<String>)>,
    choices: Option<Vec<Candidate>>,
    next: Option<String>,
    busy: bool,
    loading: bool,
    error: Option<String>,
    retry: Option<Submission>,
    target: Option<String>,
    generation: u64,
    cursor: usize,
    list_scroll: ScrollHandle,
    last_search: String,
    discard: bool,
    guide: bool,
    copied: bool,
}

impl Composer {
    pub(super) fn new(cx: &mut Context<Board>) -> Self {
        let request = cx.new(|cx| TagInput::editor(cx, "想让 OMP 做什么？", 4));
        let idle = cx.new(|cx| TagInput::editor(cx, "分钟", 1));
        cx.observe(&idle, |_: &mut Board, _, cx| cx.notify())
            .detach();
        let search = cx.new(|cx| TagInput::editor(cx, "搜索标题、目录或输入完整会话 ID", 1));
        cx.observe(&request, |_: &mut Board, _, cx| cx.notify())
            .detach();
        cx.observe(&search, |board: &mut Board, search, cx| {
            let draft = &mut board.composer;
            let query = search.read(cx).value().unwrap_or_default();
            if draft.last_search != query {
                draft.cursor = 0;
                draft.last_search = query.to_owned();
                draft.cursor = draft
                    .selection(cx)
                    .iter()
                    .position(|i| i.blocked.is_none())
                    .unwrap_or(0);
                draft.list_scroll.set_offset(Point::default());
            }
            cx.notify();
        })
        .detach();
        Self {
            request,
            manual: false,
            idle,
            search,
            panel: None,
            settings: None,
            draft_dir: None,
            folder_picked: false,
            once: None,
            session: None,
            saved_draft: None,
            choices: None,
            next: None,
            busy: false,
            loading: false,
            error: None,
            retry: None,
            target: None,
            generation: 0,
            cursor: 0,
            last_search: String::new(),
            discard: false,
            guide: false,
            copied: false,
            list_scroll: ScrollHandle::new(),
        }
    }

    fn restore(&mut self, cx: &mut Context<Board>) {
        self.target = None;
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

    // A tray configuration switch restarts only the gateway. Preserve the editor
    // and one-time folder. A previously sent request keeps its exact original bytes.
    pub(super) fn watch(&self) -> Option<u64> {
        (self.opened()
            && !self.busy
            && !self.loading
            && self.settings.is_some()
            && self.retry.is_none())
        .then_some(self.generation)
    }
    pub(super) fn refresh(&mut self, generation: u64, options: Settings) -> bool {
        if self.watch() != Some(generation) {
            return false;
        }
        let current = self.settings.as_ref().unwrap();
        if current.instance != options.instance {
            return false;
        }
        if current.worker == options.worker
            && current.config == options.config
            && current.launch_file == options.launch_file
        {
            if current.remembered == options.remembered {
                return false;
            }
            self.settings.as_mut().unwrap().remembered = options.remembered;
            self.error = None;
            return true;
        }
        if !self.folder_picked {
            self.draft_dir = options.cwd.clone();
        }
        self.choices = None;
        self.settings = Some(options);
        self.guide = false;
        self.generation += 1;
        self.error = (self.panel == Some(Panel::Task)).then(|| {
            if self.session.is_some() || self.target.is_some() {
                "配置已切换，请核对原任务和会话。"
            } else {
                "配置已切换，请核对工作目录后提交。"
            }
            .into()
        });
        true
    }
    fn valid(&self, cx: &App) -> bool {
        if self.busy || self.settings.is_none() || self.choices.is_some() {
            return false;
        }
        if let Some(request) = &self.retry {
            return request.preview.is_none() && request.clarify.is_none();
        }
        let pref = self.settings.as_ref().unwrap();
        if pref.worker.as_ref().is_some_and(|w| w.0 == "fallback")
            || (!pref.dispatch && (self.session.is_some() || self.target.is_some()))
        {
            return false;
        }
        self.cwd().is_some()
            && self
                .request
                .read(cx)
                .value()
                .is_some_and(|s| !s.trim().is_empty() && s.len() <= 30000)
    }

    #[cfg(windows)]
    pub(super) fn has_draft(&self, cx: &App) -> bool {
        self.busy
            || self.folder_picked && self.panel == Some(Panel::Settings)
            || self
                .request
                .read(cx)
                .value()
                .is_none_or(|v| !v.trim().is_empty())
            || self
                .saved_draft
                .as_ref()
                .is_some_and(|d| !d.0.trim().is_empty())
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
    pub(super) fn open_guide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_composer(true, window, cx);
        self.composer.guide = true;
    }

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
        let target = self
            .selected
            .as_deref()
            .and_then(|id| self.tickets().iter().find(|t| t.id == id))
            .filter(|t| !settings && t.can_add_session())
            .and_then(|t| Some((t.id.clone(), t.working_directory.clone()?)));
        if !settings && self.selected.is_some() && target.is_none() {
            return;
        }
        let draft = &mut self.composer;
        if let Some((id, cwd)) = target {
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
            draft.target = Some(id);
            draft.once = Some(cwd);
        }
        draft.panel = Some(if settings {
            Panel::Settings
        } else {
            Panel::Task
        });
        draft.settings = None;
        draft.guide = false;
        draft.copied = false;
        draft.discard = false;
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
                        draft.idle.update(cx, |v, cx| {
                            v.replace_all(options.idle_minutes.to_string(), cx)
                        });
                        if !settings && let Some(request) = &retry {
                            draft.manual = request.manual;
                        }
                        draft.folder_picked = false;
                        if !settings {
                            if let Some(request) = &retry {
                                let target =
                                    request.route.as_ref().and_then(|r| r.ticket_id.clone());
                                if draft.target.is_some() && draft.target != target {
                                    draft.error = Some("请先到「新建任务」检查上次提交。".into());
                                    cx.notify();
                                    return;
                                }
                                if draft.saved_draft.is_none()
                                    && (draft
                                        .request
                                        .read(cx)
                                        .value()
                                        .is_some_and(|v| !v.is_empty())
                                        || draft.session.is_some()
                                        || draft.once.is_some())
                                {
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
                                }
                                draft.request.update(cx, |edit, cx| {
                                    edit.replace_all(request.text.clone(), cx)
                                });
                                draft.target = target;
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
        if draft.target.is_some()
            && draft.panel == Some(Panel::Task)
            && draft.retry.is_none()
            && !draft.discard
            && draft
                .request
                .read(cx)
                .value()
                .is_none_or(|v| !v.trim().is_empty())
        {
            draft.discard = true;
            cx.notify();
            return;
        }
        draft.discard = false;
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
            // A pending request is already saved under its original event ID.
            // Do not turn that same request into an unrelated draft on reopen.
            if draft.retry.take().is_some() {
                draft
                    .request
                    .update(cx, |input, cx| input.replace_all(String::new(), cx));
                draft.session = None;
                draft.once = None;
            }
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
        if draft.discard {
            if key.key == "escape" {
                draft.discard = false;
                cx.notify()
            }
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
        if self.composer.busy || self.sync != SyncState::Current {
            return;
        }
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("选择工作目录".into()),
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
                                draft.folder_picked = true;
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

    fn save_idle(&mut self, minutes: u32, cx: &mut Context<Self>) {
        let (Some(client), Some(settings)) = (self.client.clone(), self.composer.settings.clone())
        else {
            return;
        };
        if self.composer.busy {
            return;
        }
        self.composer.busy = true;
        self.composer.error = None;
        let generation = self.composer.generation;
        let executor = cx.background_executor().clone();
        cx.spawn(async move |b, cx| {
            let result = executor
                .spawn(async move { client.save_idle(&settings, minutes) })
                .await;
            let _ = b.update(cx, |b, cx| {
                let d = &mut b.composer;
                if d.generation != generation {
                    return;
                }
                d.busy = false;
                match result {
                    Ok(v) => {
                        d.settings = Some(v);
                    }
                    Err(e) => d.error = Some(e.message().into()),
                }
                cx.notify()
            });
        })
        .detach();
        cx.notify()
    }
    fn save_directory(&mut self, cx: &mut Context<Self>) {
        let draft = &mut self.composer;
        if draft.busy || self.sync != SyncState::Current || !draft.folder_picked {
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
                        draft.error = Some("请选一个允许使用的目录。".into())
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
        if self.sync != SyncState::Current || draft.loading || draft.busy || draft.retry.is_some() {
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
                let visible = draft.selection(cx);
                if !more
                    || !visible
                        .get(draft.cursor)
                        .is_some_and(|v| v.blocked.is_none())
                {
                    draft.cursor = visible
                        .iter()
                        .position(|item| item.blocked.is_none())
                        .unwrap_or(0);
                    draft.list_scroll.scroll_to_item(draft.cursor);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn choose_ticket(&mut self, join: bool, cx: &mut Context<Self>) {
        if self.composer.busy || self.sync != SyncState::Current {
            return;
        }
        let Some(request) = self.composer.retry.as_mut() else {
            return;
        };
        let Some(route) = request.route.as_mut() else {
            return;
        };
        let Some(rec) = request.preview.take() else {
            return;
        };
        route.choice = Some(gateway::RouteChoice {
            offer_id: rec.offer_id,
            join,
        });
        self.submit_task(cx);
    }

    fn edit_offer(&mut self, cx: &mut Context<Self>) {
        if self.composer.busy {
            return;
        }
        let Some(request) = self.composer.retry.as_ref().filter(|r| r.preview.is_some()) else {
            return;
        };
        if let Some(path) = pending_path(request)
            && let Err(e) = fs::remove_file(path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            self.composer.error = Some("无法更新本机草稿，请稍后再试。".into());
        } else {
            if !request.one_time {
                self.composer.once = None;
            }
            self.composer.retry = None;
            self.composer.error = None;
        }
        cx.notify();
    }

    fn submit_task(&mut self, cx: &mut Context<Self>) {
        let draft = &mut self.composer;
        if self.sync != SyncState::Current || draft.discard || !draft.valid(cx) {
            return;
        }
        let (Some(client), Some(settings)) = (self.client.clone(), draft.settings.as_ref()) else {
            return;
        };
        let retry = draft.retry.is_some();
        let input = draft.retry.clone().unwrap_or_else(|| Submission {
            manual: draft.manual && draft.target.is_none(),
            event_id: uuid::Uuid::new_v4().to_string(),
            instance: settings.instance.clone(),
            revision: settings.revision,
            config: settings.config.clone(),
            text: draft.request.read(cx).value().unwrap().to_string(),
            cwd: draft.cwd().unwrap().into(),
            one_time: draft.once.is_some() && draft.session.is_none(),
            // Old pending submissions retain their original fields on retry.
            clarify: None,
            session: draft.session.clone(),
            route: Some(gateway::Routing {
                ticket_id: draft.target.clone(),
                choice: None,
            }),
            preview: None,
        });
        draft.error = None;
        draft.busy = true;
        let executor = cx.background_executor().clone();
        cx.spawn(async move |board, cx| {
            let (result, unknown, request, current) = executor
                .spawn(async move {
                    if (!retry || input.route.as_ref().is_some_and(|r| r.choice.is_some()))
                        && remember(&input).is_err()
                    {
                        return (
                            Err(Problem::Configuration("提交记录未保存，请重新打开任务。")),
                            false,
                            input,
                            None,
                        );
                    }
                    let response = client.submit(&input);
                    let unknown = matches!(response, Err(Problem::Offline | Problem::Protocol));
                    if !unknown
                        && !matches!(&response, Ok(gateway::SubmitResult::Choose { .. }))
                        && let Some(path) = pending_path(&input)
                    {
                        let _ = fs::remove_file(path);
                    }
                    let current = if retry {
                        response.as_ref().ok().and_then(|result| {
                            let gateway::SubmitResult::Accepted(receipt) = result else {
                                return None;
                            };
                            client
                                .history("board", "", None, Some(&receipt.ticket_id))
                                .ok()?
                                .tickets
                                .pop()
                        })
                    } else {
                        None
                    };
                    (response, unknown, input, current)
                })
                .await;
            let _ = board.update(cx, |board, cx| {
                let draft = &mut board.composer;
                draft.busy = false;
                match result {
                    Ok(gateway::SubmitResult::Choose { recommendation }) => {
                        let mut request = request;
                        request.preview = Some(recommendation);
                        if remember(&request).is_err() {
                            draft.error =
                                Some("推荐未保存在本机。重新打开后请检查上次提交。".into());
                        }
                        draft.retry = Some(request);
                    }
                    Ok(gateway::SubmitResult::Accepted(receipt)) => {
                        if draft.target.is_none() {
                            draft.manual = false
                        }
                        draft.panel = None;
                        draft.session = None;
                        draft.retry = None;
                        draft.once = None;
                        draft
                            .request
                            .update(cx, |edit, cx| edit.replace_all(String::new(), cx));
                        draft.restore(cx);
                        let location = current
                            .as_ref()
                            .and_then(|t| t.card.as_ref())
                            .map(|c| c.location.as_str())
                            .unwrap_or("board");
                        let target = match location {
                            "archived" => "archived",
                            "trash" => "trash",
                            _ => "board",
                        };
                        board.go_view(target, cx);
                        if target != "board" {
                            board.library.query = receipt.ticket_id.clone();
                            board
                                .library
                                .search
                                .update(cx, |i, cx| i.replace_all(receipt.ticket_id.clone(), cx));
                            board.poll(cx);
                        } else {
                            board.tags.clear()
                        }
                        board.select(Some(receipt.ticket_id), cx);
                        let message = if receipt.state == "attached" {
                            "已加入原卡。".into()
                        } else if retry {
                            if current.is_some() {
                                format!("已确认提交 · {}", library::label(target))
                            } else {
                                "已收到原任务，请查看最新状态".into()
                            }
                        } else if receipt.state == "paused" {
                            "任务已保存".into()
                        } else {
                            "任务已提交".into()
                        };
                        board.notice = Some((message, false));
                    }
                    Err(error) => {
                        draft.retry = unknown.then_some(request);
                        draft.error = Some(
                            match error {
                                Problem::Stale => "工单或配置已变化，原文已保留，请核对后再提交。",
                                Problem::Permission => "此目录不在允许的范围内。",
                                Problem::Rejected => "请检查任务内容、目录和会话。",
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

    #[cfg(windows)]
    fn config_button(
        &self,
        msg: u32,
        label: &'static str,
        primary: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let enabled = !self.composer.busy && self.sync == SyncState::Current;
        button(label,label,primary.then_some(TEAL),enabled).when(enabled,|v|
            v.on_click(cx.listener(move |b,e:&ClickEvent,_,cx|{
                if e.click_count()!=1 {return}
                if version::tray().is_none_or(|h|unsafe{windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(h as _,msg,0,0)}==0){
                    b.composer.error=Some("请从托盘打开看板再切换配置。".into());
                    cx.notify();
                }
            })))
    }
    pub(super) fn composer_view(&self, cx: &Context<Self>) -> Div {
        let draft = &self.composer;
        let settings = draft.panel != Some(Panel::Task);
        let enabled = self.sync == SyncState::Current && !draft.busy;
        let title = if settings && draft.guide {
            "配置 OMP"
        } else if settings {
            "工作台设置"
        } else if draft.retry.as_ref().is_some_and(|r| r.clarify.is_some()) {
            "核对旧版答复"
        } else if draft.target.is_some() {
            "另开会话"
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
                        button(
                            "dismiss-compose",
                            if draft.choices.is_some() || draft.panel == Some(Panel::FirstRun) {
                                "返回"
                            } else if draft.discard {
                                "返回"
                            } else {
                                "关闭"
                            },
                            None,
                            !draft.busy,
                        )
                        .on_click(cx.listener(|b, _, _, cx| {
                            if b.composer.discard {
                                b.composer.discard = false;
                                cx.notify()
                            } else {
                                b.dismiss(cx)
                            }
                        })),
                    ),
            );
        if draft.discard {
            panel = panel
                .child(text("内容尚未提交，确定放弃吗？", 14., AMBER))
                .child(
                    row()
                        .gap(px(9.))
                        .child(
                            button("keep-supplement", "继续填写", Some(TEAL), true).on_click(
                                cx.listener(|b, _, _, cx| {
                                    b.composer.discard = false;
                                    cx.notify()
                                }),
                            ),
                        )
                        .child(
                            button("discard-supplement", "放弃", None, true)
                                .on_click(cx.listener(|b, _, _, cx| b.dismiss(cx))),
                        ),
                );
        } else if let Some(pref) = &draft.settings {
            let missing = pref.worker.as_ref().is_some_and(|w| w.0 == "missing");
            let limited = pref
                .worker
                .as_ref()
                .is_some_and(|w| w.1 || w.0 == "fallback");
            #[cfg(windows)]
            let tray_active = version::tray().is_some();
            if settings && draft.guide {
                panel = panel
                    .child(
                        text(
                            if pref.dispatch {
                                "现在已开启自动执行。重新配置前，请先等任务结束。"
                            } else {
                                "任务可以先保存。配置完成后，在原卡点「加入排队」。"
                            },
                            14.,
                            INK,
                        )
                        .whitespace_normal(),
                    )
                    .child(text("1. 在解压目录打开 PowerShell。", 14., INK))
                    .child(
                        row()
                            .gap(px(8.))
                            .child(text("2. 粘贴命令，按提示选择可信目录。", 14., INK))
                            .child(div().flex_1())
                            .child(
                                button(
                                    "copy-setup",
                                    if draft.copied {
                                        "已复制"
                                    } else {
                                        "复制配置命令"
                                    },
                                    Some(TEAL),
                                    true,
                                )
                                .on_click(cx.listener(
                                    |b, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            include_str!("prepare-omp.ps1").to_string(),
                                        ));
                                        b.composer.copied = true;
                                        cx.notify();
                                    },
                                )),
                            ),
                    )
                    .child(text("3. 记下新配置的文件路径。", 14., INK).whitespace_normal())
                    .child(
                        text(
                            "沿用本机 OMP 审批设置，可能免审。请先核对配置。",
                            13.,
                            AMBER,
                        )
                        .whitespace_normal(),
                    )
                    .child(row().justify_end().child(
                        button("guide-settings", "返回目录设置", None, true).on_click(cx.listener(
                            |b, _, _, cx| {
                                b.composer.guide = false;
                                cx.notify();
                            },
                        )),
                    ));
                #[cfg(windows)]
                if tray_active {
                    panel = panel.child(
                        row()
                            .gap(px(8.))
                            .when(missing, |r| {
                                r.child(self.config_button(
                                    updates::REPAIR_MSG,
                                    "修复主 Worker",
                                    true,
                                    cx,
                                ))
                            })
                            .child(self.config_button(
                                updates::CHOOSE_MSG,
                                "选择并记住",
                                !missing,
                                cx,
                            )),
                    );
                } else {
                    panel = panel.child(text(
                        "退出旧版后，在同一窗口运行 .\\omp-workbench.exe。",
                        13.,
                        MUTED,
                    ));
                }
            } else if settings {
                panel = panel
                    .child(
                        row()
                            .child(text("默认工作目录", 14., INK).font_weight(FontWeight::SEMIBOLD))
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
                    .child(text("新任务使用此目录，已有会话沿用原目录。", 13., MUTED))
                    .child(
                        text(
                            if missing {
                                "缺少主 Worker。修复前只能保存任务。"
                            } else if limited {
                                "主 Worker 限定了工具，可能无法读取文件或运行命令。"
                            } else if pref.sessions {
                                "OMP 已配置，任务会自动开始。"
                            } else if pref.dispatch {
                                "自动执行已开启，暂不能选择已有会话。"
                            } else {
                                "自动执行未开启。请先配置 OMP。"
                            },
                            13.,
                            if pref.dispatch && !limited {
                                TEAL
                            } else {
                                AMBER
                            },
                        )
                        .whitespace_normal(),
                    );
                #[cfg(windows)]
                if tray_active {
                    if let Some(path) = pref.launch_file.as_ref() {
                        let copy = path.clone();
                        panel = panel.child(
                            row()
                                .gap(px(6.))
                                .child(text(
                                    if pref.remembered {
                                        "已记住"
                                    } else {
                                        "启动配置"
                                    },
                                    13.,
                                    MUTED,
                                ))
                                .child(
                                    text(
                                        PathBuf::from(path)
                                            .file_name()
                                            .unwrap_or_default()
                                            .to_string_lossy()
                                            .to_string(),
                                        13.,
                                        INK,
                                    )
                                    .flex_1()
                                    .min_w_0()
                                    .truncate(),
                                )
                                .child(
                                    button("copy-config-path", "复制路径", None, true).on_click(
                                        cx.listener(move |b, _, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                copy.clone(),
                                            ));
                                            b.composer.error = Some("已复制启动配置路径。".into());
                                            cx.notify()
                                        }),
                                    ),
                                ),
                        );
                    }
                }
                panel = panel.child({
                    let controls = row().gap(px(8.));
                    #[cfg(windows)]
                    let controls = controls.when(tray_active, |r| {
                        r.when(missing, |r| {
                            r.child(self.config_button(
                                updates::REPAIR_MSG,
                                "修复主 Worker",
                                true,
                                cx,
                            ))
                        })
                        .when(
                            !missing && !pref.remembered && pref.launch_file.is_some(),
                            |r| {
                                r.child(self.config_button(
                                    updates::REMEMBER_MSG,
                                    "记住当前",
                                    false,
                                    cx,
                                ))
                            },
                        )
                        .child(self.config_button(
                            updates::CHOOSE_MSG,
                            "选择并记住",
                            false,
                            cx,
                        ))
                    });
                    controls
                        .child(button("launch-guide", "查看配置步骤", None, true).on_click(
                            cx.listener(|b, _, _, cx| {
                                b.composer.guide = true;
                                cx.notify();
                            }),
                        ))
                        .child(div().flex_1())
                        .child(
                            button(
                                "save-directory",
                                if draft.panel == Some(Panel::FirstRun) {
                                    "保存并返回"
                                } else {
                                    "保存"
                                },
                                Some(TEAL),
                                enabled && draft.draft_dir.is_some() && draft.folder_picked,
                            )
                            .on_click(cx.listener(|b, _, _, cx| b.save_directory(cx))),
                        )
                });
                if draft.panel == Some(Panel::Settings) {
                    let minutes = draft
                        .idle
                        .read(cx)
                        .value()
                        .unwrap_or_default()
                        .trim()
                        .parse::<u32>()
                        .ok()
                        .filter(|v| *v <= 1440);
                    let ready = enabled && minutes.is_some_and(|m| m != pref.idle_minutes);
                    panel = panel.child(
                        column()
                            .gap(px(5.))
                            .flex_shrink_0()
                            .child(
                                row()
                                    .gap(px(8.))
                                    .child(text("待答会话空闲", 14., INK))
                                    .child(div().w(px(81.)).child(draft.idle.clone()))
                                    .child(text("分钟后休眠", 14., INK))
                                    .child(button("save-idle", "应用", None, ready).on_click(
                                        cx.listener(move |b, _, _, cx| {
                                            if ready {
                                                b.save_idle(minutes.unwrap(), cx)
                                            }
                                        }),
                                    )),
                            )
                            .child(
                                text(
                                    if minutes.is_none() {
                                        "请输入 0 到 1440 的整数。"
                                    } else {
                                        "仅在无人查看、可以安全保存时退出。填 0 关闭自动休眠。"
                                    },
                                    13.,
                                    if minutes.is_none() { AMBER } else { MUTED },
                                )
                                .whitespace_normal(),
                            ),
                    )
                }
                #[cfg(windows)]
                if draft.panel == Some(Panel::Settings) {
                    panel = panel
                        .overflow_y_scroll()
                        .child(self.version_settings(cx).flex_shrink_0());
                }
            } else if let Some((request, reply)) = draft
                .retry
                .as_ref()
                .and_then(|r| r.clarify.as_ref().map(|c| (r, c)))
            {
                // Old reply files are never a free-standing task. Keep the text
                // recoverable even after the user returns to the original card.
                let ticket = reply.ticket_id.clone();
                panel = panel
                    .child(text(
                        "这条答复可能已送达。请在原卡核对，不会自动重发。",
                        14.,
                        MUTED,
                    ))
                    .child(
                        column()
                            .id("legacy-text")
                            .min_h_0()
                            .overflow_y_scroll()
                            .child(text(request.text.clone(), 14., INK).whitespace_normal()),
                    )
                    .child(
                        row()
                            .gap(px(8.))
                            .child(self.copy_button(
                                "copy-old",
                                "复制答复",
                                request.text.clone(),
                                cx,
                            ))
                            .child(div().flex_1())
                            .child(
                                button("back-to-original", "回到原卡", Some(TEAL), enabled)
                                    .on_click(cx.listener(move |b, e: &ClickEvent, _, cx| {
                                        if !enabled || e.click_count() != 1 {
                                            return;
                                        }
                                        let Some(path) =
                                            b.composer.retry.as_ref().and_then(pending_path)
                                        else {
                                            return;
                                        };
                                        if fs::rename(&path, path.with_extension("old-reply"))
                                            .is_err()
                                        {
                                            b.composer.error =
                                                Some("无法保留这条答复，请检查待核对目录。".into());
                                            cx.notify();
                                            return;
                                        }
                                        b.dismiss(cx);
                                        if b.tickets().iter().any(|t| t.id == ticket) {
                                            b.select(Some(ticket.clone()), cx);
                                        } else {
                                            b.library.feedback =
                                                Some(format!("请查找原工单 {}", short_id(&ticket)));
                                            cx.notify();
                                        }
                                    })),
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
                body = body.child(text("任务内容", 14., INK).font_weight(FontWeight::SEMIBOLD));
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
                if let Some(ticket) = &draft.target {
                    let label = self
                        .tickets()
                        .iter()
                        .find(|t| &t.id == ticket)
                        .map(|t| t.title.as_str())
                        .unwrap_or("原工单");
                    body = body
                        .child(
                            text(format!("加入 {}　{}", short_id(ticket), label), 14., TEAL)
                                .truncate(),
                        )
                        .child(directory_text(draft.cwd()));
                } else if !draft.retry.as_ref().is_some_and(|r| r.preview.is_some()) {
                    let session_line = current.map_or_else(
                        || "新会话".to_string(),
                        |s| {
                            format!(
                                "{} · …{}",
                                s.title.as_deref().unwrap_or("未命名会话"),
                                suffix(&s.session_id)
                            )
                        },
                    );
                    body = body
                        .child(text("会话", 13., MUTED))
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
                                    bar.child(
                                        button("clear-session", "改用新会话", None, true).on_click(
                                            cx.listener(|b, _, _, cx| {
                                                cx.stop_propagation();
                                                b.composer.session = None;
                                                b.composer.error = None;
                                                cx.notify();
                                            }),
                                        ),
                                    )
                                })
                                .child(text(
                                    if pref.sessions {
                                        if current.is_some() {
                                            "更换  ▾"
                                        } else {
                                            "选择  ▾"
                                        }
                                    } else {
                                        if pref.dispatch {
                                            "会话查询未开启 · 查看配置"
                                        } else {
                                            "查看配置"
                                        }
                                    },
                                    13.,
                                    if pref.sessions { TEAL } else { MUTED },
                                ))
                                .when(enabled && !pref.sessions && !locked, |bar| {
                                    bar.cursor_pointer().on_click(cx.listener(|b, _, _, cx| {
                                        b.composer.panel = Some(Panel::FirstRun);
                                        b.composer.guide = true;
                                        cx.notify()
                                    }))
                                })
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
                                    .map(|s| format!("继续任务 {}", short_id(s)))
                                    .unwrap_or_else(|| "用此会话新建任务".into()),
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
                                        "会话目录"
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
                                                "临时更换"
                                            } else {
                                                "选择默认目录"
                                            },
                                            None,
                                            enabled,
                                        )
                                        .on_click(
                                            cx.listener(move |b, _, _, cx| {
                                                if !enabled {
                                                    return;
                                                }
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
                if !pending && (missing || limited) {
                    let reason = if missing {
                        "启动配置缺少主 Worker。"
                    } else {
                        "工具受限，可能无法读取文件或运行命令。"
                    };
                    let alert = row()
                        .gap(px(8.))
                        .child(text(reason, 13., AMBER).flex_1().whitespace_normal());
                    #[cfg(windows)]
                    let alert = alert
                        .when(tray_active, |r| {
                            if missing {
                                r.child(self.config_button(
                                    updates::REPAIR_MSG,
                                    "修复主 Worker",
                                    true,
                                    cx,
                                ))
                            } else {
                                r.child(self.config_button(
                                    updates::CHOOSE_MSG,
                                    "选择并记住",
                                    false,
                                    cx,
                                ))
                            }
                        })
                        .when(!tray_active, |r| {
                            r.child(text("请从托盘打开设置。", 13., MUTED))
                        });
                    panel = panel.child(alert.flex_shrink_0());
                }
                if let Some(rec) = draft.retry.as_ref().and_then(|req| req.preview.as_ref()) {
                    let project = draft
                        .cwd()
                        .and_then(|p| std::path::Path::new(p).file_name())
                        .and_then(|s| s.to_str())
                        .unwrap_or("当前项目");
                    let info = format!(
                        "{} · {} · {} 个会话{}",
                        project,
                        short_id(&rec.ticket_id),
                        rec.sessions,
                        if rec.completed { " · 已完成" } else { "" }
                    );
                    let valid = enabled && !draft.loading;
                    let entry = column()
                        .p(px(12.))
                        .gap(px(5.))
                        .rounded(px(9.))
                        .bg(rgb(0xeaf6f3))
                        .child(text("Router 推荐", 13., TEAL).font_weight(FontWeight::SEMIBOLD))
                        .child(
                            text(rec.title.clone(), 16., INK)
                                .font_weight(FontWeight::SEMIBOLD)
                                .whitespace_normal(),
                        )
                        .child(text(info, 13., MUTED).truncate())
                        .child(text(rec.reason.clone(), 13., MUTED).whitespace_normal());
                    panel = panel.child(body.child(entry)).child(
                        row()
                            .flex_shrink_0()
                            .flex_wrap()
                            .gap(px(8.))
                            .child(button("edit-request", "返回修改", None, valid).on_click(
                                cx.listener(move |b, e: &ClickEvent, _, cx| {
                                    if valid && e.click_count() == 1 {
                                        b.edit_offer(cx);
                                    }
                                }),
                            ))
                            .child(div().flex_1())
                            .child(
                                button(
                                    "join-ticket",
                                    if rec.completed {
                                        "加入并继续"
                                    } else {
                                        "加入原卡"
                                    },
                                    Some(TEAL),
                                    valid,
                                )
                                .on_click(cx.listener(
                                    move |b, e: &ClickEvent, _, cx| {
                                        if valid && e.click_count() == 1 {
                                            b.choose_ticket(true, cx);
                                        }
                                    },
                                )),
                            )
                            .child(button("new-ticket", "新建工单", None, valid).on_click(
                                cx.listener(move |b, e: &ClickEvent, _, cx| {
                                    if valid && e.click_count() == 1 {
                                        b.choose_ticket(false, cx);
                                    }
                                }),
                            )),
                    );
                } else {
                    let status = if pending {
                        "如果上次没送达，将重新提交。"
                    } else if !pref.dispatch {
                        "任务会保存，暂不执行。"
                    } else {
                        "Ctrl + Enter 提交"
                    };
                    panel = panel
                        .child(body)
                        .when(pref.dispatch && draft.target.is_none() && !pending, |p| {
                            p.child(
                                row()
                                    .gap(px(10.))
                                    .child(
                                        button(
                                            "manual-start",
                                            if draft.manual {
                                                "□ 按顺序自动执行"
                                            } else {
                                                "☑ 按顺序自动执行"
                                            },
                                            None,
                                            enabled,
                                        )
                                        .on_click(
                                            cx.listener(move |b, _, _, cx| {
                                                if enabled {
                                                    b.composer.manual = !b.composer.manual;
                                                    cx.notify()
                                                }
                                            }),
                                        ),
                                    )
                                    .when(draft.manual, |r| {
                                        r.child(text("新卡先放入 Backlog", 13., MUTED))
                                    }),
                            )
                        })
                        .child(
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
                                            "检查并补发"
                                        } else if draft.target.is_some() {
                                            "加入原卡"
                                        } else if !pref.dispatch {
                                            "保存任务"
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
            }
        } else if draft.loading {
            panel = panel.child(text("正在读取工作目录…", 14., MUTED));
        }
        if self.sync != SyncState::Current {
            panel = panel.child(text("等待后台重新连接", 13., AMBER));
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
                    "继续原任务".into()
                } else {
                    "新建任务".into()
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
                        "没有匹配项。可尝试输入完整会话 ID。"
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
            .child(text("已有会话 · 仅搜索已加载的列表", 13., MUTED))
            .child(draft.search.clone())
            .child(list)
            .child(
                row()
                    .gap(px(10.))
                    .child(div().flex_1())
                    .child(
                        button(
                            "refresh-picker",
                            if uuid::Uuid::parse_str(draft.last_search.trim()).is_ok() {
                                "查找完整 ID"
                            } else {
                                "刷新列表"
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
                            button(
                                "next-page",
                                "加载更多",
                                None,
                                !draft.loading && self.sync == SyncState::Current,
                            )
                            .on_click(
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
    // Allow wrapping at path separators without changing the submitted path.
    let mut display = String::new();
    let mut width = 0;
    for ch in path.unwrap_or("尚未设置").chars() {
        display.push(ch);
        width += if ch.is_ascii() { 1 } else { 2 };
        if matches!(ch, '/' | '\\') || width >= 55 {
            display.push('\u{200b}');
            width = 0;
        }
    }
    text(display, 13., INK).w_full().whitespace_normal()
}
