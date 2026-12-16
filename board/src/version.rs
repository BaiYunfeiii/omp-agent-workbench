//! Local release state. No workbench bearer token or session data goes to GitHub.
use super::*;
use crate::updates::{self, State};
use std::path::PathBuf;
use windows_sys::Win32::UI::WindowsAndMessaging::{IsWindow, PostMessageW};

pub struct Version {
    root: Option<PathBuf>,
    local: String,
    result: State,
    message: Option<String>,
    busy: bool,
    downloaded: bool,
    revision: u64,
}
impl Version {
    pub fn new() -> Self {
        let root = updates::install_dir();
        let local = root.as_deref().map(updates::local).unwrap_or_default();
        Self {
            root,
            local,
            result: State::read(),
            message: None,
            busy: false,
            downloaded: false,
            revision: 0,
        }
    }
    pub fn label(&self) -> &'static str {
        if self.result.badge(&self.local) {
            "设置 · 有新版"
        } else {
            "设置"
        }
    }
}
pub(super) fn tray() -> Option<usize> {
    let target = std::env::var(updates::UPDATE_ENV)
        .ok()?
        .parse::<usize>()
        .ok()?;
    (unsafe { IsWindow(target as _) } != 0).then_some(target)
}
fn last_time(ts: u64) -> String {
    chrono::DateTime::from_timestamp(ts as i64, 0)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}
impl Board {
    fn update_blocked(&self, cx: &App) -> bool {
        self.pending.is_some()
            || self.tag_draft.is_some()
            || self.composer.has_draft(cx)
            || self.library.sheet.is_some()
            || self.flow.form.is_some()
            || self.flow.unsent(cx)
            || self.library.answer_id.is_some()
                && self
                    .library
                    .answer
                    .read(cx)
                    .value()
                    .is_none_or(|s| !s.trim().is_empty())
    }
    pub fn watch_version(&self, window: &mut Window, cx: &Context<Self>) {
        let board = cx.weak_entity();
        let flag = self
            .version
            .root
            .as_ref()
            .map(|r| r.join(".workbench-installing"));
        window.on_window_should_close(cx, move |_, cx| {
            if !flag.as_ref().is_some_and(|f| f.exists()) {
                return true;
            }
            board
                .update(cx, |b, cx| {
                    if b.update_blocked(cx) {
                        b.library.feedback =
                            Some("有未提交内容，未关闭看板。请处理后再安装。".into());
                        cx.notify();
                        return false;
                    }
                    true
                })
                .unwrap_or(false)
        });
        let executor = cx.background_executor().clone();
        let local = self.version.local.clone();
        cx.spawn(async move |view, cx| {
            let mut last = None;
            let mut last_draft = None;
            loop {
                let Ok((revision, draft)) =
                    view.read_with(cx, |b, cx| (b.version.revision, b.update_blocked(cx)))
                else {
                    break;
                };
                // This signal can only block the preview. Close still rechecks drafts.
                if last_draft != Some(draft)
                    && let Some(hwnd) = tray()
                    && unsafe {
                        PostMessageW(
                            hwnd as _,
                            updates::DRAFT_MSG,
                            std::process::id() as usize,
                            draft as isize,
                        )
                    } != 0
                {
                    last_draft = Some(draft);
                }
                let local = local.clone();
                let (state, downloaded) = executor
                    .spawn(async move {
                        let s = State::read();
                        let downloaded = s.available(&local).is_some_and(|r| r.cached());
                        (s, downloaded)
                    })
                    .await;
                let wait = state.rate_until.saturating_sub(updates::now());
                let tick = last.replace(wait).is_some_and(|old| old != wait);
                if view
                    .update(cx, |b, cx| {
                        if !b.version.busy
                            && revision == b.version.revision
                            && (tick
                                || b.version.result != state
                                || b.version.downloaded != downloaded)
                        {
                            b.version.message = None;
                            b.version.result = state;
                            b.version.downloaded = downloaded;
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
                Timer::after(Duration::from_secs(if wait > 0 { 1 } else { 3 })).await;
            }
        })
        .detach();
    }

    fn update_command(&mut self, cmd: &'static str, cx: &mut Context<Self>) {
        if self.version.busy {
            return;
        }
        let version = &mut self.version;
        let installed = version.local.clone();
        let result = version.result.clone();
        if cmd == "install" {
            version.message = Some(
                if let Some(hwnd) = tray()
                    && unsafe { PostMessageW(hwnd as _, updates::UPDATE_MSG, 0, 0) } != 0
                {
                    "请在更新窗口确认安装。"
                } else {
                    "请从已解压目录的 omp-workbench.exe 启动工作台后安装。"
                }
                .to_string(),
            );
            version.revision += 1;
            let rev = version.revision;
            cx.spawn(async move |b, cx| {
                Timer::after(Duration::from_secs(5)).await;
                let _ = b.update(cx, |b, cx| {
                    if b.version.revision == rev && !b.version.busy {
                        b.version.message = None;
                        cx.notify()
                    }
                });
            })
            .detach();
            cx.notify();
            return;
        }
        let root = version.root.clone();
        version.busy = true;
        version.revision += 1;
        version.message = Some(
            match cmd {
                "check" => "正在检查更新…",
                "download" => "正在下载并核对安装包…",
                _ => "正在处理…",
            }
            .into(),
        );
        cx.notify();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |b, cx| {
            let (outcome, state, downloaded) = executor
                .spawn(async move {
                    let operation = || -> updates::Result<()> {
                        match cmd {
                            "auto" => {
                                updates::modify(|s| s.auto = !result.auto)?;
                            }
                            "skip" => {
                                if let Some(r) = result.available(&installed) {
                                    updates::modify(|s| {
                                        s.skipped = if result.skipped == r.tag {
                                            String::new()
                                        } else {
                                            r.tag.clone()
                                        }
                                    })?;
                                }
                            }
                            "check" => {
                                if updates::version(&installed).is_some() {
                                    let path = root.as_deref().ok_or("当前安装目录未知。")?;
                                    updates::Manifest::read(path)?.verify(path)?;
                                }
                                updates::check(false)?;
                            }
                            "release" => updates::open_release(
                                result.release.as_ref().map(|r| r.tag.as_str()),
                            )?,
                            "download" => {
                                let r = result.available(&installed).ok_or("请重新检查更新。")?;
                                updates::verified_zip(&installed, r, true, None)?;
                            }
                            _ => (),
                        }
                        Ok(())
                    };
                    let outcome = operation();
                    let state = State::read();
                    let downloaded = state.available(&installed).is_some_and(|r| r.cached());
                    (outcome, state, downloaded)
                })
                .await;
            let _ = b.update(cx, |b, cx| {
                let ui = &mut b.version;
                ui.busy = false;
                ui.revision += 1;
                ui.result = state;
                ui.downloaded = downloaded;
                ui.message = if ui.result.rate_until > updates::now() {
                    None
                } else {
                    outcome.err()
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn version_action(
        &self,
        key: &'static str,
        label: &'static str,
        primary: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let enabled = !self.version.busy
            && (!matches!(key, "check" | "download" | "install")
                || self.version.result.rate_until <= updates::now());
        button(
            SharedString::from(format!("update-{key}")),
            label,
            primary.then_some(TEAL),
            enabled,
        )
        .on_click(cx.listener(move |b, e: &ClickEvent, _, cx| {
            if enabled && e.click_count() == 1 {
                b.update_command(key, cx)
            }
        }))
    }

    pub fn version_settings(&self, cx: &Context<Self>) -> Div {
        let v = &self.version;
        let state = &v.result;
        let known = updates::version(&v.local).is_some();
        let available = state.available(&v.local);
        let summary = v
            .message
            .clone()
            .unwrap_or_else(|| state.headline(&v.local));
        let local = if v.local.is_empty() {
            "未知"
        } else {
            &v.local
        };
        let mut panel = column()
            .border_t_1()
            .border_color(rgb(0xdce5eb))
            .pt(px(11.))
            .gap(px(8.))
            .child(
                row()
                    .gap(px(8.))
                    .flex_wrap()
                    .child(
                        text(format!("工作台更新　{local}"), 15., INK)
                            .font_weight(FontWeight::BOLD),
                    )
                    .child(div().flex_1())
                    .when(known, |r| {
                        r.child(self.version_action(
                            "auto",
                            if state.auto {
                                "☑ 每天自动检查"
                            } else {
                                "□ 每天自动检查"
                            },
                            false,
                            cx,
                        ))
                    })
                    .child(self.version_action(
                        "check",
                        if state.retry_notice(updates::now()).is_some()
                            && state.rate_until <= updates::now()
                        {
                            "重试"
                        } else {
                            "检查更新"
                        },
                        false,
                        cx,
                    )),
            )
            .child(
                text(
                    summary,
                    14.,
                    if state.failure.is_some() || v.message.is_some() {
                        AMBER
                    } else {
                        TEAL
                    },
                )
                .whitespace_normal(),
            );
        let mut line = row().gap(px(8.)).flex_wrap();
        if let Some(r) = available {
            if v.downloaded {
                if tray().is_some() {
                    line = line.child(self.version_action("install", "安装并重启…", true, cx));
                } else {
                    panel = panel.child(text("请从托盘入口启动工作台再安装。", 13., AMBER))
                }
            } else {
                line = line.child(self.version_action("download", "下载新版", true, cx))
            }
            line = line.child(self.version_action(
                "skip",
                if state.skipped == r.tag {
                    "恢复提醒"
                } else {
                    "跳过此版本"
                },
                false,
                cx,
            ));
        }
        line = line.child(self.version_action("release", "查看发布页", false, cx));
        if let Some(r) = &state.release
            && state.last > 0
        {
            line = line.child(text(
                format!("上次成功　{} · {}", last_time(state.last), r.tag),
                12.,
                MUTED,
            ))
        }
        panel.child(line).child(
            text(
                if state.rate_until > updates::now() {
                    "可继续工作，或打开发布页手动下载。"
                } else if !known {
                    "当前不是可比较的正式安装，仅可查看 GitHub 发布信息。"
                } else if available.is_some() {
                    "安装前请先处理会话和草稿。确认后备份、安装并重启。"
                } else {
                    "开启后托盘每天最多检查一次 GitHub，不自动安装。"
                },
                12.,
                MUTED,
            )
            .whitespace_normal(),
        )
    }
}
