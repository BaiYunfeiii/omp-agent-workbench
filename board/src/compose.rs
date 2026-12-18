//! Settings and the single board intake form. All RPC runs off the UI thread.
use super::drafts::Draft;
use super::*;
use crate::gateway::{Candidate, Settings, Submission};
use std::{fs, path::PathBuf};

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
    newer: Option<Settings>,
    once: Option<String>,
    pub(super) request: Entity<TagInput>,
    search: Entity<TagInput>,
    session: Option<Candidate>,
    base_revision: Option<u64>,
    reconfirm: bool,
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
        let request = cx.new(|cx| TagInput::editor(cx, "描述任务，可粘贴截图或拖入文件", 4));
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
            newer: None,
            once: None,
            session: None,
            base_revision: None,
            reconfirm: false,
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
        self.once = None;
        self.session = None;
        self.retry = None;
        self.manual = false;
        self.base_revision = None;
        self.reconfirm = false;
        self.request
            .update(cx, |v, cx| v.replace_all(String::new(), cx));
    }
    pub(super) fn current(
        &self,
        cx: &App,
    ) -> Result<Option<(String, Option<Draft>)>, &'static str> {
        if !matches!(self.panel, Some(Panel::Task | Panel::FirstRun))
            || self.retry.is_some()
            || self.settings.is_none()
        {
            return Ok(None);
        }
        let text = self
            .request
            .read(cx)
            .value()
            .ok_or("请先完成输入法选字。")?;
        let editor = self.request.read(cx);
        if editor.importing() {
            return Err("图片正在保存，请稍后再试。");
        }
        let images = editor.image_ids();
        let values = (!text.trim().is_empty()
            || !images.is_empty()
            || self.session.is_some()
            || self.manual
            || (self.once.is_some() && self.target.is_none()))
        .then(|| Draft {
            images,
            text: text.into(),
            cwd: self.cwd().map(str::to_owned),
            manual: self.manual,
            session: self.session.clone(),
            config: self.settings.as_ref().map(|s| s.config_stamp.clone()),
            revision: self.base_revision,
            ..Draft::default()
        });
        Ok(Some((self.target.clone().unwrap_or_default(), values)))
    }
    pub(super) fn reset_editor(&mut self, cx: &mut Context<Board>) {
        self.generation += 1;
        self.panel = None;
        self.loading = false;
        self.choices = None;
        self.restore(cx);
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
    pub(super) fn refresh(
        &mut self,
        generation: u64,
        options: Settings,
        cx: &mut Context<Board>,
    ) -> bool {
        if self.watch() != Some(generation) {
            return false;
        }
        let current = self.settings.as_ref().unwrap();
        if current.instance != options.instance {
            return false;
        }
        let changed =
            current.revision != options.revision || current.config_stamp != options.config_stamp;
        if changed && self.dirty_preferences(cx) {
            self.newer = Some(options);
            return true;
        }
        if !changed
            && current.worker == options.worker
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
        if self.panel == Some(Panel::Task)
            && self.session.is_none()
            && self.once.is_none()
            && self
                .request
                .read(cx)
                .value()
                .is_some_and(|text| !text.trim().is_empty())
            && current.cwd != options.cwd
        {
            self.once = current.cwd.clone();
        }
        if self.panel == Some(Panel::Task) && changed {
            self.reconfirm = true;
        }
        if self.panel != Some(Panel::Task) {
            self.idle.update(cx, |v, cx| {
                v.replace_all(options.idle_minutes.to_string(), cx)
            });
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
            // The Gateway checks the receipt before reading local image files.
            // Even a missing picture must not trap a submitted draft here.
            return request.preview.is_none() && request.clarify.is_none();
        }
        if !self.request.read(cx).images_ready() {
            return false;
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

    fn minutes(&self, cx: &App) -> Option<u32> {
        let raw = self.idle.read(cx).value()?.trim();
        if !raw.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        raw.parse::<u32>().ok().filter(|v| *v <= 1440)
    }
    fn dirty_preferences(&self, cx: &App) -> bool {
        self.panel.is_some_and(|p| p != Panel::Task)
            && self.settings.as_ref().is_some_and(|s| {
                (self.folder_picked && self.draft_dir != s.cwd)
                    || (self.panel == Some(Panel::Settings)
                        && self.minutes(cx) != Some(s.idle_minutes))
            })
    }
    #[cfg(windows)]
    pub(super) fn has_draft(&self, cx: &App) -> bool {
        self.busy || self.dirty_preferences(cx)
    }
    pub(super) fn close_problem(&mut self, msg: &str) {
        if self.opened() {
            self.error = Some(msg.into())
        }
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
fn pending(instance: &str, key: &str) -> Result<Option<Submission>, Problem> {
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
        if key.is_empty()
            || request.route.as_ref().and_then(|r| r.ticket_id.as_deref()) == Some(key)
        {
            return Ok(Some(request));
        }
    }
    Ok(None)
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
        let target_revision = target.as_ref().and_then(|(id, _)| {
            self.tickets()
                .iter()
                .find(|t| &t.id == id)
                .map(|t| t.revision)
        });
        let key = target
            .as_ref()
            .map(|(id, _)| id.clone())
            .unwrap_or_default();
        if !settings
            && self.vault.instance().is_none()
            && self.snapshot.as_ref().is_some_and(|s| s.instance.is_some())
        {
            self.show_drafts(cx);
            return;
        }
        if !settings
            && self
                .vault
                .get(&key)
                .is_some_and(|d| d.in_doubt && d.pending.is_none())
        {
            self.show_drafts(cx);
            return;
        }
        let draft = &mut self.composer;
        if !settings {
            draft.restore(cx);
        }
        if let Some((id, cwd)) = target {
            draft.base_revision = target_revision;
            draft.target = Some(id);
            draft.once = Some(cwd);
        }
        draft.panel = Some(if settings {
            Panel::Settings
        } else {
            Panel::Task
        });
        draft.settings = None;
        draft.newer = None;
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
            let requested_key = key.clone();
            let reply = executor
                .spawn(async move {
                    let options = client.settings()?;
                    let retry = if settings {
                        None
                    } else {
                        pending(&options.instance, &requested_key)?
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
                        draft.folder_picked = false;
                        if !settings {
                            if board.vault.instance().is_none()
                                && board.vault.load(&options.instance).is_err()
                            {
                                draft.error =
                                    Some("无法载入本机草稿，请核对原 Windows 账户。".into());
                                cx.notify();
                                return;
                            }
                            if board.vault.instance() != Some(&options.instance) {
                                draft.error = Some("当前工作库与草稿不一致。请刷新看板。".into());
                                return;
                            }
                            let saved = board.vault.get(&key).cloned();
                            // Prior versions kept unacknowledged submissions in pending.
                            // A legacy request must not displace a separate unsent draft.
                            let retry =
                                saved.as_ref().and_then(|d| d.pending.clone()).or_else(|| {
                                    retry.filter(|r| {
                                        saved.is_none()
                                            && board
                                                .vault
                                                .get(
                                                    r.route
                                                        .as_ref()
                                                        .and_then(|x| x.ticket_id.as_deref())
                                                        .unwrap_or(""),
                                                )
                                                .is_none()
                                    })
                                });
                            let images = retry
                                .as_ref()
                                .map(|d| d.images.clone())
                                .or_else(|| saved.as_ref().map(|d| d.images.clone()))
                                .unwrap_or_default();
                            if let Some(request) = &retry {
                                draft.target =
                                    request.route.as_ref().and_then(|r| r.ticket_id.clone());
                                draft.manual = request.manual;
                                draft
                                    .request
                                    .update(cx, |v, cx| v.replace_all(request.text.clone(), cx));
                                draft.session = request.session.clone();
                                draft.once = Some(request.cwd.clone());
                            } else if let Some(old) = saved {
                                draft.reconfirm = old.revision != target_revision
                                    || old
                                        .config
                                        .as_deref()
                                        .is_some_and(|s| s != options.config_stamp)
                                    || (old.cwd.is_some()
                                        && old.cwd
                                            != draft.once.clone().or_else(|| options.cwd.clone()))
                                    || old.ended;
                                draft.manual = old.manual;
                                draft.session = old.session;
                                if old.cwd.is_some() && (old.cwd != options.cwd || !key.is_empty())
                                {
                                    draft.once = old.cwd;
                                }
                                draft
                                    .request
                                    .update(cx, |v, cx| v.resume_text(old.text, cx));
                            }
                            draft
                                .request
                                .update(cx, |v, cx| v.task_images(&options.instance, &images, cx));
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
        if draft.panel == Some(Panel::Task)
            && draft.choices.is_none()
            && self.save_edit(cx).is_err()
        {
            self.composer.error = self
                .vault
                .error
                .map(str::to_owned)
                .or(Some("请先完成输入再收起。".into()));
            cx.notify();
            return;
        }
        let draft = &mut self.composer;
        if draft.dirty_preferences(cx) && !draft.discard && !draft.guide {
            draft.discard = true;
            cx.notify();
            return;
        }
        if draft.guide && draft.dirty_preferences(cx) {
            draft.guide = false;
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
            draft.draft_dir = draft.settings.as_ref().and_then(|s| s.cwd.clone());
            draft.folder_picked = false;
            draft.newer = None;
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

    fn save_preferences(&mut self, cx: &mut Context<Self>) {
        let draft = &mut self.composer;
        if draft.busy || self.sync != SyncState::Current || !draft.dirty_preferences(cx) {
            return;
        }
        let (Some(client), Some(settings)) = (self.client.clone(), draft.settings.clone()) else {
            return;
        };
        let folder = draft.folder_picked && draft.draft_dir != settings.cwd;
        let path = if folder {
            draft.draft_dir.clone()
        } else {
            None
        };
        let minutes = if draft.panel == Some(Panel::Settings) {
            let Some(n) = draft.minutes(cx) else {
                draft.error = Some("请输入 0 到 1440 的整数。".into());
                cx.notify();
                return;
            };
            (n != settings.idle_minutes).then_some(n)
        } else {
            None
        };
        if let Some(latest) = draft.newer.take() {
            if !folder {
                draft.draft_dir = latest.cwd.clone();
            }
            if minutes.is_none() {
                draft.idle.update(cx, |v, cx| {
                    v.replace_all(latest.idle_minutes.to_string(), cx)
                })
            }
            draft.settings = Some(latest);
            draft.error = Some("已载入最新设置并保留你的修改，核对后再保存。".into());
            cx.notify();
            return;
        }
        draft.busy = true;
        draft.error = None;
        let generation = draft.generation;
        let executor = cx.background_executor().clone();
        cx.spawn(async move |board, cx| {
            let (result, current) = executor
                .spawn(async move {
                    let result = client.save_settings(&settings, path.as_deref(), minutes);
                    let current = if matches!(
                        result,
                        Err(Problem::Offline | Problem::Stale | Problem::Protocol)
                    ) {
                        client.settings().ok()
                    } else {
                        None
                    };
                    (result, current)
                })
                .await;
            let _ = board.update(cx, |b, cx| {
                let d = &mut b.composer;
                if d.generation != generation {
                    return;
                }
                d.busy = false;
                match result {
                    Ok(s) => {
                        d.settings = Some(s);
                        d.folder_picked = false;
                        d.discard = false;
                        b.dismiss(cx);
                    }
                    Err(e) => {
                        d.newer = current.filter(|v| {
                            d.settings
                                .as_ref()
                                .is_some_and(|s| v.instance == s.instance)
                        });
                        d.error = Some(
                            match e {
                                Problem::Stale => "设置或启动配置已变化，请核对最新值。",
                                Problem::Permission | Problem::Rejected => {
                                    "请检查目录是否存在且在允许范围内。两项设置均未保存。"
                                }
                                Problem::Offline | Problem::Protocol => {
                                    "保存结果未确认，请先核对最新值。"
                                }
                                _ => e.message(),
                            }
                            .into(),
                        )
                    }
                }
                cx.notify()
            });
        })
        .detach();
        cx.notify()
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
            let key = self.composer.target.clone().unwrap_or_default();
            if let Some(mut d) = self.vault.get(&key).cloned() {
                d.pending = None;
                d.in_doubt = false;
                if let Err(e) = self.vault.set(&key, Some(d)) {
                    self.composer.error = Some(e.into());
                    cx.notify();
                    return;
                }
            }
            self.composer.retry = None;
            self.composer.error = None;
        }
        cx.notify();
    }

    fn submit_task(&mut self, cx: &mut Context<Self>) {
        let target = self.composer.target.clone();
        let current = target
            .as_ref()
            .and_then(|id| self.tickets().iter().find(|t| &t.id == id))
            .cloned();
        let draft = &mut self.composer;
        if target.is_some() && draft.retry.is_none() {
            if !current.as_ref().is_some_and(|t| {
                t.can_add_session() && t.working_directory.as_deref() == draft.cwd()
            }) {
                draft.error = Some("原卡或目录已变化。请收起后从原卡核对，草稿已保留。".into());
                cx.notify();
                return;
            }
            let revision = current.map(|t| t.revision);
            if revision != draft.base_revision {
                draft.reconfirm = true;
                draft.base_revision = revision;
            }
        }
        if self.sync != SyncState::Current || draft.discard || !draft.valid(cx) {
            return;
        }
        let (Some(client), Some(settings)) = (self.client.clone(), draft.settings.as_ref()) else {
            return;
        };
        if draft.reconfirm {
            draft.reconfirm = false;
            draft.error = Some("请核对当前工单、会话和目录。再点提交将使用当前配置。".into());
            cx.notify();
            return;
        }
        let retry = draft.retry.is_some();
        let input = draft.retry.clone().unwrap_or_else(|| Submission {
            images: draft.request.read(cx).image_ids(),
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
        let key = draft.target.clone().unwrap_or_default();
        if self.vault.instance() != Some(&input.instance) || self.save_edit(cx).is_err() {
            self.composer.error = Some("草稿没有安全保存，请核对原工作库和存储位置。".into());
            cx.notify();
            return;
        }
        if self.vault.get(&key).is_none() {
            self.vault.change(
                &key,
                Some(Draft {
                    images: input.images.clone(),
                    text: input.text.clone(),
                    cwd: Some(input.cwd.clone()),
                    manual: input.manual,
                    session: input.session.clone(),
                    ..Default::default()
                }),
            );
        }
        if let Err(e) = self.vault.mark(&key, Some(input.clone())) {
            self.composer.error = Some(e.into());
            cx.notify();
            return;
        }
        self.composer.error = None;
        self.composer.busy = true;
        let executor = cx.background_executor().clone();
        cx.spawn(async move |board, cx| {
            let (result, unknown, request, current) = executor
                .spawn(async move {
                    let response = client.submit(&input);
                    let unknown = matches!(response, Err(Problem::Offline | Problem::Protocol));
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
                if board.vault.instance() != Some(&request.instance) {
                    draft.error = Some("已切换工作库，请核对原卡。".into());
                    cx.notify();
                    return;
                }
                if !unknown && !matches!(&result, Ok(gateway::SubmitResult::Choose { .. })) {
                    let next = if result.is_ok() {
                        None
                    } else {
                        board.vault.get(&key).cloned().map(|mut d| {
                            d.pending = None;
                            d.in_doubt = false;
                            d
                        })
                    };
                    if board.vault.set(&key, next).is_ok()
                        && let Some(path) = pending_path(&request)
                    {
                        let _ = fs::remove_file(path);
                    }
                }
                match result {
                    Ok(gateway::SubmitResult::Choose { recommendation }) => {
                        let mut request = request;
                        request.preview = Some(recommendation);
                        if board.vault.mark(&key, Some(request.clone())).is_err() {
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
                            } else if !settings {
                                "收起"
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
                .child(text("设置有改动，放弃这次修改？", 14., AMBER))
                .child(
                    row()
                        .gap(px(9.))
                        .child(
                            button("keep-supplement", "继续编辑", Some(TEAL), true).on_click(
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
                    controls.child(button("launch-guide", "查看配置步骤", None, true).on_click(
                        cx.listener(|b, _, _, cx| {
                            b.composer.guide = true;
                            cx.notify()
                        }),
                    ))
                });
                let first = draft.panel == Some(Panel::FirstRun);
                let minutes = draft.minutes(cx);
                if !first {
                    panel = panel.child(
                        column()
                            .gap(px(5.))
                            .flex_shrink_0()
                            .child(
                                row()
                                    .gap(px(8.))
                                    .child(text("待答会话空闲", 14., INK))
                                    .child(div().w(px(81.)).child(draft.idle.clone()))
                                    .child(text("分钟后休眠", 14., INK)),
                            )
                            .child(text(
                                if minutes.is_none() {
                                    "请输入 0 到 1440 的整数。"
                                } else {
                                    "默认 10 分钟，填 0 关闭自动休眠。"
                                },
                                13.,
                                if minutes.is_none() { AMBER } else { MUTED },
                            )),
                    );
                }
                if let Some(v) = &draft.newer {
                    panel = panel.child(
                        text(
                            format!(
                                "当前设置　{}　·　{} 分钟。请核对后保留修改。",
                                v.cwd.as_deref().unwrap_or("未指定目录"),
                                v.idle_minutes
                            ),
                            13.,
                            AMBER,
                        )
                        .whitespace_normal(),
                    );
                }
                panel = panel.child(
                    row()
                        .justify_end()
                        .gap(px(8.))
                        .flex_shrink_0()
                        .child(button("cancel-settings", "取消", None, enabled).on_click(
                            cx.listener(move |b, _, _, cx| {
                                if enabled {
                                    b.composer.discard = true;
                                    b.dismiss(cx)
                                }
                            }),
                        ))
                        .child(
                            button(
                                "save-settings",
                                if draft.newer.is_some() {
                                    "核对修改"
                                } else if first {
                                    "保存并返回"
                                } else {
                                    "保存"
                                },
                                Some(TEAL),
                                enabled
                                    && draft.dirty_preferences(cx)
                                    && (first || minutes.is_some()),
                            )
                            .on_click(cx.listener(|b, _, _, cx| b.save_preferences(cx))),
                        ),
                );
                #[cfg(windows)]
                if !first {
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
                let picture_count = draft.request.read(cx).image_ids().len();
                let label = if picture_count == 0 {
                    "任务内容".to_owned()
                } else {
                    format!("任务内容　·　{picture_count} 张图片")
                };
                body = body.child(text(label, 14., INK).font_weight(FontWeight::SEMIBOLD));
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
        if !settings && draft.retry.is_none() && draft.choices.is_none() && !draft.loading {
            let key = draft.target.clone().unwrap_or_default();
            if draft.reconfirm {
                panel = panel.child(text(
                    "原卡或配置有变化，提交前请核对目录和要求。",
                    13.,
                    AMBER,
                ));
            }
            if let Some(e) = self.vault.error {
                panel = panel
                    .child(text(e, 13., AMBER).whitespace_normal())
                    .when(self.vault.dirty() && !draft.busy, |p| {
                        p.child(self.rescue(cx))
                    })
            }
            if self.vault.get(&key).is_some() {
                panel = panel.child(
                    row()
                        .gap(px(10.))
                        .child(button("discard-local", "放弃草稿", None, enabled).on_click(
                            cx.listener(move |b, _, _, cx| {
                                if b.composer.busy {
                                    return;
                                }
                                b.forget_draft(key.clone(), cx);
                                if b.vault.get(&key).is_none() {
                                    b.composer.restore(cx);
                                    b.composer.panel = None;
                                    b.composer.generation += 1;
                                    b.show_drafts(cx);
                                }
                            }),
                        ))
                        .child(text("自动加密保存在本机", 12., MUTED)),
                );
            }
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
