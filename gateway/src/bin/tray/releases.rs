use super::{package::Package, *};
use crate::updates::{self, Release, State};
use std::path::PathBuf;
use windows_sys::Win32::UI::Shell::{NIF_INFO, NIIF_INFO};

fn balloon(icon: &TrayIcon, title: &str, body: &str) {
    let mut data = icon.identity();
    data.uFlags = NIF_INFO;
    data.dwInfoFlags = NIIF_INFO;
    fn field<const N: usize>(s: &str) -> [u16; N] {
        let mut out = [0; N];
        for (v, c) in out[..N - 1].iter_mut().zip(s.encode_utf16()) {
            *v = c
        }
        out
    }
    data.szInfoTitle = field(title);
    data.szInfo = field(body);
    (icon.notify)(NIM_MODIFY, &data);
}

use super::update_window::{Button, Page, Panel};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::time::{Duration, Instant};

const REFRESH: usize = 49;
const CHANGED_TARGET: &str = "发布版本或附件已变化，请重新检查。";
// The manager only queries the extra read-only gate while the window needs it.
pub(super) static WATCH: AtomicBool = AtomicBool::new(false);
struct Reply {
    action: Action,
    auto: bool,
    result: updates::Result<Option<Package>>,
}
pub(super) struct Releases {
    root: PathBuf,
    local: String,
    panel: Option<Panel>,
    work: Option<Action>,
    selected: Option<Release>,
    error: Option<(Action, String)>,
    progress: updates::Progress,
    draft: Option<u32>,
    tx: mpsc::Sender<Reply>,
    rx: mpsc::Receiver<Reply>,
    state: State,
    read_at: Instant,
}
impl Releases {
    pub fn new(root: PathBuf, local: String) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            root,
            local,
            panel: None,
            work: None,
            selected: None,
            error: None,
            progress: Arc::new(AtomicUsize::new(0)),
            draft: None,
            tx,
            rx,
            state: State::read(),
            read_at: Instant::now(),
        }
    }
    fn visible(&self) -> bool {
        self.panel.as_ref().is_some_and(Panel::visible)
    }
    pub fn locked(&self) -> bool {
        self.work == Some(Action::Install)
    }
    pub fn items(
        &self,
        mut add: impl FnMut(&str, Option<Action>, bool) -> io::Result<()>,
    ) -> io::Result<()> {
        let s = State::read();
        let label = match self.work {
            Some(Action::Download) => "查看下载进度…".into(),
            Some(Action::Check) => "正在检查更新…".into(),
            _ if s.rate_until > updates::now() => "更新暂不可用…".into(),
            _ if s.badge(&self.local) => {
                let r = s.available(&self.local).unwrap();
                if r.cached() {
                    format!("新版 {} 已下载…", r.tag)
                } else {
                    format!("发现新版 {}…", r.tag)
                }
            }
            _ => "检查更新…".into(),
        };
        add("", None, false)?;
        add(&label, Some(Action::Check), true)
    }
    fn status(&mut self) {
        self.state = State::read();
        self.read_at = Instant::now();
    }
    pub fn open(&mut self, icon: &TrayIcon, view: &View, from_board: bool) {
        if self.panel.is_none() {
            match Panel::new(icon.icon) {
                Ok(p) => self.panel = Some(p),
                Err(_) => {
                    message(
                        icon.window,
                        "无法打开更新窗口，请重新打开或在看板设置中检查更新。",
                        MB_OK | MB_ICONWARNING,
                    );
                    return;
                }
            }
        }
        // A repeated signal only raises the window. Never replace the artifact
        // shown to the user while an existing button click can still be queued.
        if !self.visible() && self.work.is_none() {
            self.status();
            self.error = None;
            self.selected = self.state.available(&self.local).cloned();
            if !from_board
                && self.state.rate_until <= updates::now()
                && (!self.state.badge(&self.local) || self.state.failure.is_some())
            {
                self.start(Action::Check, false, icon);
            }
        }
        self.paint(view, None);
        self.panel.as_ref().unwrap().activate();
        unsafe {
            SetTimer(icon.window, REFRESH, 200, None);
        }
    }
    pub fn draft(&mut self, pid: u32, dirty: bool) {
        if dirty {
            self.draft = Some(pid)
        } else if self.draft == Some(pid) {
            self.draft = None;
        }
    }
    fn blocked(&self, view: &View) -> Option<(&'static str, Option<(Button, &'static str)>)> {
        if view.external_gateway {
            return Some(("请先退出单独运行的 Gateway。", None));
        }
        if !view.gateway_owned {
            return Some((
                "请先启动后台，再安装已下载的版本。",
                Some((Button::Start, "启动后台")),
            ));
        }
        if view.occupied.is_some_and(|n| n > 0) {
            return Some((
                "任务正在运行或仍有占用，请处理后再安装。",
                Some((Button::Occupied, "查看占用任务")),
            ));
        }
        if view.occupied.is_none() {
            return Some(("正在确认后台状态，请稍候。", None));
        }
        if self.draft.is_some() && self.draft == view.board_pid {
            return Some((
                "看板有未提交的内容，请先处理草稿。",
                Some((Button::Board, "回到看板")),
            ));
        }
        if let Some(reason) = &view.hold {
            return Some((upgrade::explain(reason), Some((Button::Board, "打开看板"))));
        }
        None
    }
    fn page(&self, view: &View, pending: Option<Action>) -> Page {
        let mut p = Page {
            later: "稍后",
            mark: "↑",
            ..Default::default()
        };
        let local = if self.local.is_empty() {
            "未知"
        } else {
            &self.local
        };
        let current = format!("当前版本 {local}   ·   Windows x64");
        let tag = self.selected.as_ref().map_or("", |r| r.tag.as_str());
        if pending == Some(Action::Install) || self.locked() {
            p.locked = true;
            p.mark = "…";
            p.title = if pending.is_some() {
                format!("正在安装 {tag}")
            } else {
                "正在核对安装包…".into()
            };
            p.text = if pending.is_some() {
                "正在备份任务与配置，完成后自动重启。请勿退出。"
            } else {
                "核对文件后会先检查任务和草稿。请勿退出。"
            }
            .into();
            return p;
        }
        if self.work == Some(Action::Download) {
            let n = self.progress.load(Ordering::Relaxed);
            let total = self.selected.as_ref().map_or(0, |r| r.bytes);
            p.mark = "↓";
            p.later = "收起";
            if n == updates::VERIFYING || n as u64 >= total {
                p.title = "正在校验安装包…".into();
                p.text = "核对文件和版本后，仍需你确认重启。".into();
            } else {
                p.title = format!("正在下载 {tag}");
                p.text = if n == 0 {
                    "正在连接 GitHub，可以收起窗口继续工作。".into()
                } else {
                    let percent = (100 * n as u64 / total) as u8;
                    p.progress = Some(percent);
                    format!(
                        "{percent}%    {:.1} / {:.1} MB    ·    收起后继续下载",
                        n as f64 / 1048576.,
                        total as f64 / 1048576.
                    )
                };
            }
            return p;
        }
        if self.work.is_some() {
            p.title = if self.work == Some(Action::Automatic) {
                "正在保存设置…"
            } else {
                "正在检查更新…"
            }
            .into();
            p.mark = "…";
            p.text = current;
            p.later = "收起";
            return p;
        }
        let known = updates::version(local).is_some();
        p.auto = known.then_some(self.state.auto);
        p.release = true;
        let at = updates::now();
        if let Some(notice) = self.state.retry_notice(at)
            && (self.state.rate_until > at
                || self
                    .error
                    .as_ref()
                    .is_none_or(|(_, e)| self.state.failure.as_ref() == Some(e)))
        {
            p.title = if self.state.rate_until > at {
                "暂时无法更新"
            } else {
                "可以重新检查了"
            }
            .into();
            p.mark = "!";
            p.text = if self.state.rate_until > at {
                format!("{notice}\r\n可继续工作，或打开发布页手动下载。")
            } else {
                "现在可以重试，不会自动下载或安装。".into()
            };
            if at >= self.state.rate_until {
                p.primary = Some(
                    if matches!(self.error, Some((Action::Download, _))) && self.selected.is_some()
                    {
                        (Button::Download, "重试下载")
                    } else {
                        (Button::Check, "重试")
                    },
                );
            }
            return p;
        }
        if let Some((op, reason)) = &self.error {
            p.title = match op {
                Action::Download => "下载失败",
                Action::Install => "未完成安装",
                Action::Release => "无法打开发布页",
                _ => "检查失败",
            }
            .into();
            p.mark = "!";
            p.text = if reason.chars().count() <= 77 {
                reason.clone()
            } else {
                p.more = Some(reason.replace('\n', "\r\n"));
                format!(
                    "{}…  请查看详情。",
                    reason.chars().take(54).collect::<String>()
                )
            };
            if !upgrade::marker(&self.root).exists() {
                p.primary = Some(
                    if *op == Action::Download
                        && self.selected.is_some()
                        && reason != CHANGED_TARGET
                    {
                        (Button::Download, "重新下载")
                    } else {
                        (Button::Check, "重新检查")
                    },
                );
            }
            return p;
        }
        if let Some(r) = &self.selected {
            if r.cached() {
                p.detail_label = "安装与备份位置";
                p.title = format!("可以安装 {}", r.tag);
                p.mark = "✓";
                p.more = Some(format!(
                    "安装目录\r\n{}\r\n数据备份\r\n{}\r\n若数据库升级，回退时请使用备份。",
                    self.root.display(),
                    updates::home()
                        .map(|p| p.join("backups").display().to_string())
                        .unwrap_or_else(
                            |_| "%LOCALAPPDATA%\\OMP-Agent-Workbench\\backups".to_owned()
                        )
                ));
                if let Some((why, action)) = self.blocked(view) {
                    p.title = format!("{} 已下载", r.tag);
                    p.mark = "!";
                    p.text = why.into();
                    p.primary = action;
                } else {
                    p.text="将关闭看板和后台，备份任务与配置后重启。\r\n请先保存草稿。重启后可能继续派工。".into();
                    p.primary = Some((Button::Install, "安装并重启"));
                }
            } else {
                p.mark = "↓";
                p.title = format!("发现新版 {}", r.tag);
                p.text = format!(
                    "{current}   ·   {:.1} MB\r\n下载期间可以继续工作。",
                    r.bytes as f64 / 1048576.
                );
                if !self.state.notes.is_empty() {
                    p.more = Some(self.state.notes.clone());
                    p.detail_label = "查看更新内容";
                }
                p.primary = Some((Button::Download, "下载新版"));
            }
        } else {
            p.title = if self.state.failure.is_some() {
                "检查失败".into()
            } else if !known {
                "无法确认本机版本".into()
            } else if self.state.release.as_ref().is_some_and(|r| r.tag == local) {
                "已是最新版本".into()
            } else {
                "工作台更新".into()
            };
            p.mark = if self.state.failure.is_some() {
                "!"
            } else {
                "✓"
            };
            p.text = if p.title == "已是最新版本" {
                current
            } else {
                format!("{current}\r\n{}", self.state.headline(local))
            };
            p.later = "关闭";
            p.primary = Some((Button::Check, "重新检查"));
        }
        p
    }
    fn paint(&mut self, view: &View, pending: Option<Action>) {
        if self.panel.is_none() {
            return;
        }
        let mut page = self.page(view, pending);
        if pending.is_some() && !page.locked {
            page.primary = None;
            page.auto = None;
        }
        self.panel.as_mut().unwrap().render(page);
    }
    pub fn handle(&self, msg: &MSG) -> bool {
        self.panel.as_ref().is_some_and(|p| p.handles(msg))
    }
    pub fn input(
        &mut self,
        icon: &TrayIcon,
        view: &View,
        pending: Option<Action>,
    ) -> Option<Action> {
        let choice = self.panel.as_mut()?.take()?;
        if pending.is_some() || self.work.is_some() {
            return None;
        }
        let allowed = self.page(view, None);
        if choice == Button::Release && allowed.release {
            if let Err(reason) =
                updates::open_release(self.selected.as_ref().map(|r| r.tag.as_str()))
            {
                self.error = Some((Action::Release, reason));
            }
        } else if choice == Button::Auto && allowed.auto.is_some() {
            self.start(Action::Automatic, false, icon);
        } else if allowed.primary.is_some_and(|(b, _)| b == choice) {
            match choice {
                Button::Check => self.start(Action::Check, false, icon),
                Button::Download => self.start(Action::Download, false, icon),
                Button::Install => self.start(Action::Install, false, icon),
                Button::Board | Button::Start => return Some(Action::Open),
                Button::Occupied => return Some(Action::Occupied),
                _ => {}
            }
        }
        self.paint(view, pending);
        None
    }
    pub fn automatic(&mut self, icon: &TrayIcon) {
        if !self.visible() {
            self.start(Action::Check, true, icon);
        }
    }
    fn start(&mut self, op: Action, auto: bool, icon: &TrayIcon) {
        if self.work.is_some() {
            return;
        }
        self.status();
        if auto && (!self.state.due(updates::now()) || updates::version(&self.local).is_none()) {
            return;
        }
        if op != Action::Automatic && self.state.rate_until > updates::now() {
            return;
        }
        self.error = None;
        if matches!(op, Action::Download | Action::Install)
            && (self.selected.is_none()
                || self.selected.as_ref() != self.state.available(&self.local))
        {
            self.error = Some((Action::Check, CHANGED_TARGET.into()));
            return;
        }
        let dest = icon.window as usize;
        let local = self.local.clone();
        let root = self.root.clone();
        let tx = self.tx.clone();
        let expected = self.selected.clone();
        let auto_setting = self.state.auto;
        self.progress = Arc::new(AtomicUsize::new(0));
        let progress = self.progress.clone();
        self.work = Some(op);
        if thread::Builder::new()
            .name("check-release".into())
            .spawn(move || {
                let result = Self::execute(
                    op,
                    auto,
                    &root,
                    &local,
                    expected.as_ref(),
                    auto_setting,
                    progress,
                );
                let _ = tx.send(Reply {
                    action: op,
                    auto,
                    result,
                });
                unsafe {
                    PostMessageW(dest as HWND, CHANGED, 0, 0);
                }
            })
            .is_err()
        {
            self.work = None;
            self.error = Some((op, "无法启动更新检查，请重试。".into()));
        }
    }
    fn execute(
        op: Action,
        auto: bool,
        root: &std::path::Path,
        local: &str,
        expected: Option<&Release>,
        auto_setting: bool,
        progress: updates::Progress,
    ) -> updates::Result<Option<Package>> {
        match op {
            Action::Automatic => {
                updates::modify(|s| s.auto = !auto_setting)?;
            }
            Action::Check => {
                if updates::version(local).is_some()
                    && let Err(reason) = upgrade::check_current(root, local)
                {
                    if auto {
                        let _ = updates::modify(|s| s.attempt = updates::now());
                    }
                    return Err(reason);
                }
                #[cfg(test)]
                if std::env::var("OMP_TEST_FIXTURE_UPDATE").as_deref() == Ok("flow") {
                    let file = updates::home()?.join("test-release.json");
                    let rel: Release =
                        serde_json::from_slice(&updates::limited(&file, 65536)?).unwrap();
                    updates::modify(|s| {
                        s.release = Some(rel);
                        s.notes = "工作台更新\r\n新版本说明".into();
                        s.failure = None;
                        s.last = updates::now()
                    })?;
                    return Ok(None);
                }
                updates::check(auto)?;
            }
            Action::Download | Action::Install => {
                let expected = expected.ok_or("请先检查更新。")?;
                #[cfg(test)]
                if let Ok(mode) = std::env::var("OMP_TEST_FIXTURE_UPDATE")
                    && mode != "online"
                {
                    let path = expected.file()?;
                    if op == Action::Download && mode == "flow" {
                        let bytes = updates::limited(
                            &updates::home()?.join("test-package.zip"),
                            updates::MAX_ZIP,
                        )?;
                        progress.store(bytes.len() / 2, Ordering::Relaxed);
                        thread::sleep(Duration::from_millis(1200));
                        updates::atomic(&path, &bytes)?;
                    }
                    let bytes = updates::limited(&path, updates::MAX_ZIP)?;
                    let bundle = Package::unpack(&bytes, expected)?;
                    return Ok((op == Action::Install).then_some(bundle));
                }
                let (rel, bytes) = updates::verified_zip(
                    local,
                    expected,
                    op == Action::Download,
                    Some(progress.clone()),
                )?;
                progress.store(updates::VERIFYING, Ordering::Relaxed);
                let bundle = Package::unpack(&bytes, &rel)?;
                if op == Action::Install {
                    return Ok(Some(bundle));
                }
            }
            _ => return Err("未知的更新操作。".into()),
        }
        Ok(None)
    }
    pub fn failure(&mut self, reason: String) {
        self.error = Some((Action::Install, reason));
    }
    pub fn poll(
        &mut self,
        icon: &TrayIcon,
        view: &View,
        pending: Option<Action>,
    ) -> Option<Package> {
        if let Ok(reply) = self.rx.try_recv() {
            self.work = None;
            self.status();
            let different = self.selected.as_ref() != self.state.available(&self.local);
            match reply.result {
                Ok(Some(bundle))
                    if reply.action == Action::Install
                        && !different
                        && pending.is_none()
                        && self.blocked(view).is_none()
                        && self.state.rate_until <= updates::now() =>
                {
                    self.paint(view, Some(Action::Install));
                    return Some(bundle);
                }
                Ok(Some(_)) => self.failure(if different {
                    CHANGED_TARGET.into()
                } else {
                    "工作台状态已变化，请重新确认安装。".into()
                }),
                Err(err) => self.error = Some((reply.action, err)),
                Ok(None) => {
                    if reply.action == Action::Check {
                        self.selected = self.state.available(&self.local).cloned();
                    } else if different {
                        self.error = Some((Action::Check, CHANGED_TARGET.into()));
                    }
                }
            }
            if !reply.auto && !self.visible() {
                let msg = self
                    .state
                    .retry_notice(updates::now())
                    .or_else(|| self.error.as_ref().map(|(_, s)| s.clone()))
                    .unwrap_or_else(|| self.state.headline(&self.local));
                balloon(icon, "工作台更新", &msg);
            }
        }
        let visible = self.visible();
        if visible
            && self.work.is_none()
            && pending.is_none()
            && self.read_at.elapsed() >= Duration::from_secs(1)
        {
            self.status();
            if self.selected.as_ref() != self.state.available(&self.local) && self.error.is_none() {
                self.error = Some((Action::Check, CHANGED_TARGET.into()));
            }
        }
        WATCH.store(
            visible && self.selected.as_ref().is_some_and(Release::cached),
            Ordering::Relaxed,
        );
        if visible {
            self.paint(view, pending);
        } else if self.panel.is_some() {
            unsafe {
                KillTimer(icon.window, REFRESH);
            }
        }
        None
    }
    pub fn success(&self, icon: &TrayIcon) {
        balloon(
            icon,
            "工作台已更新",
            &format!("当前版本 {}。旧版和数据备份已保留。", self.local),
        );
    }
}
