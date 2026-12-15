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

struct Reply {
    auto: bool,
    outcome: updates::Result<Option<Package>>,
}
pub(super) struct Releases {
    root: PathBuf,
    local: String,
    waiting: bool,
    tx: mpsc::Sender<Reply>,
    rx: mpsc::Receiver<Reply>,
    status: Option<String>,
}
impl Releases {
    pub fn new(root: PathBuf, local: String) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            root,
            local,
            waiting: false,
            tx,
            rx,
            status: None,
        }
    }
    pub fn items(
        &self,
        mut add: impl FnMut(&str, Option<Action>, bool) -> io::Result<()>,
    ) -> io::Result<()> {
        let state = State::read();
        let free = !self.waiting;
        let normal = updates::version(&self.local).is_some();
        let online = state.rate_until <= updates::now();
        let current = if normal {
            format!("工作台 {}", self.local)
        } else {
            "工作台 · 本地版本未确认".into()
        };
        add("", None, false)?;
        add(&current, None, false)?;
        if let Some(status) = &self.status {
            add(status, None, false)?;
        } else if state.failure.is_some()
            || state.rate_until > updates::now()
            || (state.release.is_some()
                && !state.badge(&self.local)
                && state.available(&self.local).is_none())
        {
            add(&state.headline(&self.local), None, false)?;
        }
        if let Some(r) = state
            .available(&self.local)
            .filter(|_| state.badge(&self.local))
        {
            let caption = if state.failure.is_some() {
                "上次发现"
            } else {
                "查看新版"
            };
            add(&format!("{caption} {}", r.tag), Some(Action::Release), free)?;
            if r.cached() {
                add("安装并重启…", Some(Action::Install), free && online)?;
            } else {
                add("下载新版", Some(Action::Download), free && online)?
            }
        } else if !normal
            || state.available(&self.local).is_some()
            || state.failure.is_some()
            || state.release.as_ref().is_some_and(|r| !r.ready())
        {
            add("查看发布页", Some(Action::Release), free)?;
        }
        add(
            if free {
                "检查更新"
            } else {
                "正在处理更新…"
            },
            Some(Action::Check),
            free && online,
        )?;
        if normal {
            add(
                if state.auto {
                    "关闭每日检查"
                } else {
                    "开启每日检查（GitHub）"
                },
                Some(Action::Automatic),
                free,
            )?;
        }
        Ok(())
    }
    pub fn start(&mut self, op: Action, auto: bool, icon: &TrayIcon, view: &View) {
        if self.waiting {
            return;
        }
        let state = State::read();
        if auto && (!state.due(updates::now()) || updates::version(&self.local).is_none()) {
            return;
        }
        if op == Action::Install {
            if !view.gateway_owned || view.external_gateway {
                message(
                    icon.window,
                    "请从此托盘启动 Gateway，完成原有任务后再安装。",
                    MB_OK | MB_ICONINFORMATION,
                );
                return;
            }
            if view.occupied != Some(0) {
                message(
                    icon.window,
                    "仍有任务占用名额或状态未知。下载包已保留，请先查看占用任务。",
                    MB_OK | MB_ICONINFORMATION,
                );
                return;
            }
            let Some(r) = state.available(&self.local).filter(|r| r.cached()) else {
                balloon(icon, "工作台更新", "请先检查并下载新版。");
                return;
            };
            let warn = format!(
                "安装 {} 并重启工作台？\n\n请先处理会话并保存草稿。安装会关闭看板和 Gateway，备份数据库、启动配置与原版程序，然后原地更新。若数据库升级，回退要使用备份。重启后可能继续派工。\n\n数据备份：%LOCALAPPDATA%\\OMP-Agent-Workbench\\backups\n原有安装目录：{}",
                r.tag,
                self.root.display()
            );
            if !confirm(icon.window, &warn) {
                return;
            }
        }
        if op == Action::Release {
            if let Err(e) = updates::open_release(state.release.as_ref().map(|r| r.tag.as_str())) {
                balloon(icon, "工作台更新", &e)
            }
            return;
        }
        let dest = icon.window as usize;
        let local = self.local.clone();
        let root = self.root.clone();
        let tx = self.tx.clone();
        self.waiting = true;
        self.status = None;
        if !auto && matches!(op, Action::Download | Action::Install) {
            balloon(
                icon,
                "工作台更新",
                if op == Action::Install {
                    "正在重新核实发行包，请稍候。"
                } else {
                    "正在下载并校验，请稍候。"
                },
            )
        }
        if thread::Builder::new()
            .name("check-release".into())
            .spawn(move || {
                let outcome = Self::execute(op, auto, &root, &local, &state);
                let _ = tx.send(Reply { auto, outcome });
                unsafe {
                    PostMessageW(dest as HWND, CHANGED, 0, 0);
                }
            })
            .is_err()
        {
            self.waiting = false;
            self.status = Some("无法启动检查线程".into());
        }
    }
    fn execute(
        op: Action,
        auto: bool,
        root: &std::path::Path,
        local: &str,
        state: &State,
    ) -> updates::Result<Option<Package>> {
        match op {
            Action::Automatic => {
                updates::modify(|s| s.auto = !state.auto)?;
            }
            Action::Check => {
                if updates::version(local).is_some() {
                    if let Err(reason) = upgrade::check_current(root, local) {
                        if auto {
                            let _ = updates::modify(|s| s.attempt = updates::now());
                        }
                        return Err(reason);
                    }
                }
                updates::check(auto)?;
            }
            Action::Download | Action::Install => {
                let expected: &Release = state.available(local).ok_or("请先检查更新。")?;
                #[cfg(test)]
                if op == Action::Install && std::env::var_os("OMP_TEST_FIXTURE_UPDATE").is_some() {
                    let bytes = updates::limited(&expected.file()?, updates::MAX_ZIP)?;
                    return Package::unpack(&bytes, expected).map(Some);
                }
                let (rel, bytes) = updates::verified_zip(local, expected, op == Action::Download)?;
                let bundle = Package::unpack(&bytes, &rel)?;
                if op == Action::Install {
                    return Ok(Some(bundle));
                }
            }
            _ => return Err("未知的更新操作。".into()),
        }
        Ok(None)
    }
    pub fn poll(&mut self, icon: &TrayIcon, pending: Option<Action>) -> Option<Package> {
        let reply = self.rx.try_recv().ok()?;
        self.waiting = false;
        let state = State::read();
        let msg = match reply.outcome {
            Ok(Some(bundle)) if pending.is_none() => return Some(bundle),
            Ok(Some(_)) => "工作台状态已变，请重新确认安装。".into(),
            Err(err) => err,
            Ok(None) => state.headline(&self.local),
        };
        if !reply.auto {
            balloon(icon, "工作台更新", &msg);
        }
        self.status = if msg == state.headline(&self.local) {
            None
        } else {
            Some(msg)
        };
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
