//! Board drafts, never part of a ticket until the owner sends them.
//! Only ciphertext crosses the filesystem boundary (including temporary files).
use super::*;
use gateway::{Candidate, Submission};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

pub type Saved<T> = Result<T, &'static str>;
const INVALID: &str = "无法解密或核对草稿，已保留原文件。请使用原 Windows 账户和工作库。";
const WRITE: &str = "草稿未能保存，请检查本机存储权限和磁盘空间。";
const CHANGED: &str = "其他窗口已修改这份草稿。请先复制输入，关闭其他窗口，再重新载入。";
const INSTANCE: &str = "工作库已切换，请先关闭原编辑器并核对草稿。";
const MAX: usize = 16 * 1024 * 1024;

#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Draft {
    pub text: String,
    pub cwd: Option<String>,
    pub manual: bool,
    pub session: Option<Candidate>,
    pub revision: Option<u64>,
    pub config: Option<String>,
    pub ended: bool,
    pub in_doubt: bool,
    pub pending: Option<Submission>,
}
#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Slot {
    generation: String,
    draft: Option<Draft>,
}
#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct FileData {
    format: u8,
    instance: String,
    slots: BTreeMap<String, Slot>,
}

#[cfg(windows)]
fn protect(input: &[u8], seal: bool, instance: &str) -> Saved<Vec<u8>> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    };
    if input.is_empty() || input.len() > MAX {
        return Err(if seal { WRITE } else { INVALID });
    }
    let entropy = format!("OMP-Agent-Workbench/drafts/1/{instance}");
    let blob = |b: &[u8]| CRYPT_INTEGER_BLOB {
        cbData: b.len() as u32,
        pbData: b.as_ptr().cast_mut(),
    };
    let mut out = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };
    // Current Windows user only. No plaintext fallback and no interactive prompt.
    // DPAPI owns the returned buffer until we free it with LocalFree.
    unsafe {
        let data = blob(input);
        let salt = blob(entropy.as_bytes());
        let ok = if seal {
            CryptProtectData(
                &data,
                null(),
                &salt,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &data,
                null_mut(),
                &salt,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if ok == 0 || out.pbData.is_null() {
            return Err(if seal { WRITE } else { INVALID });
        }
        let len = out.cbData as usize;
        let result = if len > 0 && len <= MAX {
            Ok(std::slice::from_raw_parts(out.pbData, len).to_vec())
        } else {
            Err(if seal { WRITE } else { INVALID })
        };
        LocalFree(out.pbData.cast());
        result
    }
}

#[cfg(not(windows))]
fn protect(_: &[u8], _: bool, _: &str) -> Saved<Vec<u8>> {
    Err(WRITE)
}

fn read_file(path: &Path, instance: &str) -> Saved<FileData> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(FileData {
                format: 1,
                instance: instance.into(),
                slots: Default::default(),
            });
        }
        Ok(m) if m.is_file() && m.len() <= MAX as u64 => (),
        _ => return Err(INVALID),
    }
    let ciphertext = fs::read(path).map_err(|_| INVALID)?;
    let bytes = protect(&ciphertext, false, instance)?;
    let data: FileData = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
    if data.format != 1
        || data.instance != instance
        || data.slots.iter().any(|(key, slot)| {
            key.len() > 256
                || slot.generation.is_empty()
                || slot.draft.as_ref().is_some_and(|d| {
                    d.pending.as_ref().is_some_and(|p| {
                        p.instance != instance
                            || p.route
                                .as_ref()
                                .and_then(|r| r.ticket_id.as_deref())
                                .unwrap_or("")
                                != key
                    })
                })
        })
    {
        return Err(INVALID);
    }
    Ok(data)
}

#[derive(Default)]
pub(super) struct Vault {
    original: Option<FileData>,
    path: PathBuf,
    values: BTreeMap<String, Draft>,
    dirty: BTreeSet<String>,
    pub failed_instance: Option<String>,
    pub error: Option<&'static str>,
    pub list: bool,
    pub undo: Option<(String, Draft, std::time::Instant)>,
}
impl Vault {
    pub fn instance(&self) -> Option<&str> {
        self.original.as_ref().map(|d| d.instance.as_str())
    }
    pub fn load(&mut self, instance: &str) -> Saved<()> {
        if self.instance() == Some(instance) {
            return Ok(());
        }
        if !self.dirty.is_empty() {
            return Err(INSTANCE);
        }
        if instance.len() != 32 || !instance.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err(INVALID);
        }
        self.load_at(Self::file_path(instance)?, instance)
    }
    fn file_path(instance: &str) -> Saved<PathBuf> {
        if instance.len() != 32 || !instance.bytes().all(|ch| ch.is_ascii_hexdigit()) {
            return Err(INVALID);
        }
        let home = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or(WRITE)?;
        Ok(home
            .join("OMP-Agent-Workbench")
            .join("drafts")
            .join(format!("{instance}.bin")))
    }
    #[cfg(windows)]
    fn recover(&mut self) -> Saved<()> {
        let id = self.failed_instance.clone().ok_or(INVALID)?;
        let path = Self::file_path(&id)?;
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path.with_extension("lock"))
            .map_err(|_| WRITE)?;
        fs2::FileExt::try_lock_exclusive(&lock).map_err(|_| WRITE)?;
        // An intervening recovery wins. Never replace a valid book.
        if self.load_at(path.clone(), &id).is_ok() {
            return Ok(());
        }
        if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
            return Err(INVALID);
        }
        let backup = path.with_extension(format!("{}.backup", uuid::Uuid::new_v4().simple()));
        fs::rename(&path, backup).map_err(|_| WRITE)?;
        self.load_at(path, &id)
    }
    fn load_at(&mut self, path: PathBuf, instance: &str) -> Saved<()> {
        let original = read_file(&path, instance)?;
        let values = original
            .slots
            .iter()
            .filter_map(|(key, v)| Some((key.clone(), v.draft.clone()?)))
            .collect();
        *self = Self {
            original: Some(original),
            path,
            values,
            ..Default::default()
        };
        Ok(())
    }
    pub fn count(&self) -> usize {
        self.values.len()
    }
    pub fn get(&self, key: &str) -> Option<&Draft> {
        self.values.get(key)
    }
    pub fn change(&mut self, key: &str, next: Option<Draft>) {
        if self.get(key) == next.as_ref() {
            return;
        }
        if let Some(d) = next {
            self.values.insert(key.into(), d);
        } else {
            self.values.remove(key);
        }
        self.dirty.insert(key.into());
        if self.undo.as_ref().is_some_and(|(k, _, _)| k == key) {
            self.undo = None
        }
    }
    pub fn dirty(&self) -> bool {
        !self.dirty.is_empty()
    }
    pub fn flush(&mut self) -> Saved<()> {
        if !self.dirty() {
            return Ok(());
        }
        let result = self.write_dirty();
        self.error = result.as_ref().err().copied();
        result
    }
    #[cfg(windows)]
    fn write_dirty(&mut self) -> Saved<()> {
        use fs2::FileExt;
        let old = self.original.as_ref().ok_or(INSTANCE)?;
        fs::create_dir_all(self.path.parent().ok_or(WRITE)?).map_err(|_| WRITE)?;
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.path.with_extension("lock"))
            .map_err(|_| WRITE)?;
        FileExt::try_lock_exclusive(&lock).map_err(|_| WRITE)?;
        let mut current = read_file(&self.path, &old.instance)?;
        for key in &self.dirty {
            if current.slots.get(key).map(|v| &v.generation)
                != old.slots.get(key).map(|v| &v.generation)
            {
                return Err(CHANGED);
            }
            current.slots.insert(
                key.clone(),
                Slot {
                    generation: uuid::Uuid::new_v4().to_string(),
                    draft: self.get(key).cloned(),
                },
            );
        }
        let raw = serde_json::to_vec(&current).map_err(|_| WRITE)?;
        let bytes = protect(&raw, true, &current.instance)?;
        updates::atomic(&self.path, &bytes).map_err(|_| WRITE)?;
        // Keep the base version of other slots until the editor has reloaded them.
        let old = self.original.as_mut().unwrap();
        for key in &self.dirty {
            old.slots.insert(key.clone(), current.slots[key].clone());
        }
        self.dirty.clear();
        Ok(())
    }
    #[cfg(not(windows))]
    fn write_dirty(&mut self) -> Saved<()> {
        Err(WRITE)
    }
    pub fn set(&mut self, key: &str, d: Option<Draft>) -> Saved<()> {
        self.change(key, d);
        self.flush()
    }
    // Before sending, persist the exact recoverable pending version. A failed
    // write leaves the unsent editor untouched; a lost response cannot replay it.
    pub fn mark(&mut self, key: &str, request: Option<Submission>) -> Saved<()> {
        let previous = self.get(key).cloned().ok_or(WRITE)?;
        if previous.in_doubt
            && !matches!((&previous.pending,&request),(Some(p),Some(n)) if n.event_id==p.event_id && n.instance==p.instance)
        {
            return Err("请先核对上次提交。");
        }
        let mut value = previous.clone();
        value.pending = request;
        value.in_doubt = true;
        if let Err(e) = self.set(key, Some(value)) {
            self.change(key, Some(previous));
            return Err(e);
        }
        Ok(())
    }
}

impl Board {
    pub(super) fn save_edit(&mut self, cx: &mut Context<Self>) -> Saved<()> {
        let active = self.queue_edit(cx)?.or(self.composer.current(cx)?);
        if let Some((key, value)) = active {
            if self.vault.instance() != self.snapshot.as_ref().and_then(|s| s.instance.as_deref()) {
                return Err(INSTANCE);
            }
            if self.vault.get(&key).is_none_or(|d| !d.in_doubt) {
                self.vault.change(&key, value)
            }
        }
        self.vault.flush()
    }

    pub(super) fn autosave(&self, cx: &Context<Self>) {
        // The timer reads the *current* editor; it never captures an old draft
        // or a key which might have been dismissed, sent or replaced.
        cx.spawn(async move |b, cx| {
            loop {
                Timer::after(Duration::from_millis(480)).await;
                if b.update(cx, |board, cx| {
                    if board.composer.opened()
                        || board.queue_dialog.is_some()
                        || board.vault.dirty()
                    {
                        let before = (board.vault.count(), board.vault.error);
                        // Incomplete IME input is retried on the next tick, never cleared.
                        let _ = board.save_edit(cx);
                        if before != (board.vault.count(), board.vault.error) {
                            cx.notify()
                        }
                    }
                    if board
                        .vault
                        .undo
                        .as_ref()
                        .is_some_and(|(_, _, at)| at.elapsed() >= Duration::from_secs(8))
                    {
                        board.vault.undo = None;
                        cx.notify();
                    }
                })
                .is_err()
                {
                    break;
                }
            }
        })
        .detach()
    }
    pub(super) fn change_book(&mut self, instance: Option<&str>, cx: &mut Context<Self>) -> bool {
        let Some(instance) = instance else {
            return true;
        };
        if self.vault.instance() == Some(instance)
            || self.vault.failed_instance.as_deref() == Some(instance)
        {
            return true;
        }
        if self.vault.instance().is_some()
            && (self.composer.opened()
                || self.queue_dialog.is_some()
                || self.pending.is_some()
                || self.vault.dirty())
        {
            self.library.feedback = Some(INSTANCE.into());
            cx.notify();
            return false;
        }
        if let Err(e) = self.vault.load(instance) {
            self.vault = Vault {
                failed_instance: Some(instance.into()),
                error: Some(e),
                ..Default::default()
            };
            self.library.feedback = Some(e.into());
            cx.notify()
        }
        true
    }
    pub(super) fn show_drafts(&mut self, cx: &mut Context<Self>) {
        self.vault.list = true;
        cx.notify()
    }
    fn can_edit_draft(&self, key: &str, d: &Draft, ticket: Option<&Ticket>) -> bool {
        if self.pending.is_some()
            || self.sync != SyncState::Current
            || self.composer.opened()
            || self.queue_dialog.is_some()
        {
            return false;
        }
        if key.is_empty() {
            return true;
        }
        ticket.is_some_and(|t| {
            t.on_board()
                && ((d.in_doubt && d.pending.is_none())
                    || (t.ended()
                        && !d.in_doubt
                        && !t.queue.as_ref().is_some_and(|p| p.next || p.inspecting)
                        && t.card
                            .as_ref()
                            .is_none_or(|c| !c.can_reconcile && c.unknown == 0))
                    || t.can_add_session())
        })
    }
    fn read_draft(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.vault.get(key).cloned() else {
            return;
        };
        if !self.can_edit_draft(key, &d, self.tickets().iter().find(|t| t.id == key)) {
            self.show_drafts(cx);
            return;
        }
        self.vault.list = false;
        if key.is_empty() {
            self.select(None, cx);
            self.open_composer(false, w, cx);
        } else if let Some(t) = self.tickets().iter().find(|t| t.id == key).cloned() {
            if d.in_doubt && d.pending.is_none() {
                self.select(Some(t.id), cx);
                self.notice = Some((
                    "请核对上次追加的要求和分派记录，草稿不会自动重发。".into(),
                    false,
                ));
            } else if t.ended() {
                self.open_ended_editor(&t, w, cx);
            } else {
                self.select(Some(t.id), cx);
                self.open_composer(false, w, cx);
            }
        }
        cx.notify()
    }

    pub(super) fn revert_unsaved(&mut self, cx: &mut Context<Self>) {
        if self.vault.error.is_none() || self.pending.is_some() {
            return;
        }
        let Some(instance) = self.vault.instance().map(String::from) else {
            return;
        };
        let mut original = Vault::default();
        if original.load(&instance).is_ok() {
            self.vault = original;
        } else {
            // The unreadable on-disk file is never overwritten.
            self.vault = Vault {
                failed_instance: Some(instance),
                error: Some(INVALID),
                ..Default::default()
            };
        }
        self.queue_dialog = None;
        self.composer.reset_editor(cx);
        cx.notify();
    }
    pub(super) fn forget_draft(&mut self, key: String, cx: &mut Context<Self>) {
        let Some(d) = self.vault.get(&key).cloned() else {
            return;
        };
        if self.vault.set(&key, None).is_err() {
            self.vault.change(&key, Some(d));
            cx.notify();
            return;
        }
        self.vault.undo = Some((key, d, std::time::Instant::now()));
        cx.notify()
    }
    pub(super) fn draft_link(&self, t: &Ticket, cx: &Context<Self>) -> Stateful<Div> {
        let key = t.id.clone();
        let enabled = self.sync == SyncState::Current && self.pending.is_none();
        let label = if self.vault.get(&key).is_some_and(|d| d.in_doubt) {
            "待核对"
        } else {
            "继续写"
        };
        button(
            SharedString::from(format!("draft-{}", t.id)),
            label,
            None,
            enabled,
        )
        .h(px(26.))
        .px(px(6.))
        .text_color(rgb(AMBER))
        .on_click(cx.listener(move |b, _, w, cx| {
            cx.stop_propagation();
            if enabled {
                b.read_draft(&key, w, cx);
            }
        }))
    }

    pub(super) fn rescue(&self, cx: &Context<Self>) -> Div {
        let content = self
            .vault
            .dirty
            .iter()
            .filter_map(|k| self.vault.get(k))
            .map(|d| d.text.as_str())
            .collect::<Vec<_>>()
            .join("\n\n");
        row()
            .gap(px(6.))
            .flex_wrap()
            .when(!content.is_empty(), |r| {
                r.child(
                    button("copy-unsaved", "复制未保存内容", None, true).on_click(
                        move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(content.clone()))
                        },
                    ),
                )
            })
            .child(
                button("reload-drafts", "放弃本窗口修改并重新载入", None, true)
                    .on_click(cx.listener(|b, _, _, cx| b.revert_unsaved(cx))),
            )
    }
    pub(super) fn draft_dialog(&self, cx: &Context<Self>) -> Div {
        let close = |b: &mut Board, _: &ClickEvent, w: &mut Window, cx: &mut Context<Board>| {
            b.vault.list = false;
            b.focus.focus(w);
            cx.notify()
        };
        let mut panel = column()
            .id("draft-dialog")
            .occlude()
            .bg(rgb(0xffffff))
            .rounded(px(14.))
            .w(px(586.))
            .max_h(relative(0.86))
            .p(px(20.))
            .gap(px(12.))
            .shadow_lg()
            .child(
                row()
                    .child(
                        text(format!("草稿 {}", self.vault.count()), 18., INK)
                            .font_weight(FontWeight::BOLD),
                    )
                    .child(div().flex_1())
                    .child(button("draft-close", "关闭", None, true).on_click(cx.listener(close))),
            );
        let mut list = column()
            .id("drafts-scroll")
            .overflow_y_scroll()
            .min_h_0()
            .gap(px(8.));
        for (key, d) in &self.vault.values {
            let ticket = self.tickets().iter().find(|t| &t.id == key);
            let name = if key.is_empty() {
                "新建任务".into()
            } else if let Some(t) = ticket {
                format!("{} · {}", short_id(key), t.name())
            } else {
                format!("原卡 {} · 当前列表不可用", short_id(key))
            };
            let actionable = self.can_edit_draft(key, d, ticket);
            let target = key.clone();
            let discard = key.clone();
            let original = d.text.clone();
            let description = if d.text.is_empty() {
                d.cwd.clone().unwrap_or_else(|| "已保留任务选项".into())
            } else {
                d.text.lines().next().unwrap_or("").to_owned()
            };
            let label = if d.pending.as_ref().is_some_and(|p| p.preview.is_some()) {
                "查看推荐"
            } else if d.in_doubt {
                "核对提交"
            } else {
                "继续写"
            };
            let section = column()
                .id(SharedString::from(format!("draft-item-{key}")))
                .flex_shrink_0()
                .gap(px(7.))
                .p(px(12.))
                .bg(rgb(0xf5f8fa))
                .rounded(px(8.))
                .child(
                    text(name, 14., INK)
                        .font_weight(FontWeight::SEMIBOLD)
                        .truncate(),
                )
                .child(text(description, 13., MUTED).truncate())
                .when(d.in_doubt && d.pending.is_none(), |r| {
                    r.child(text("上次发送结果未确认。请先核对原卡。", 13., AMBER))
                })
                .when(!actionable, |r| {
                    r.child(text(
                        "请先回到看板核对原卡。可以复制或放弃这份草稿。",
                        13.,
                        AMBER,
                    ))
                })
                .child(
                    row()
                        .gap(px(7.))
                        .child(
                            button(
                                "drop-draft",
                                if d.in_doubt {
                                    "移除本机记录"
                                } else {
                                    "放弃草稿"
                                },
                                None,
                                true,
                            )
                            .on_click(
                                cx.listener(move |b, _, _, cx| b.forget_draft(discard.clone(), cx)),
                            ),
                        )
                        .child(div().flex_1())
                        .when(!original.is_empty(), |r| {
                            r.child(button("copy-draft", "复制原文", None, true).on_click(
                                move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        original.clone(),
                                    ))
                                },
                            ))
                        })
                        .when(actionable, |r| {
                            r.child(button("read-draft", label, Some(TEAL), true).on_click(
                                cx.listener(move |b, _, w, cx| b.read_draft(&target, w, cx)),
                            ))
                        }),
                );
            list = list.child(section)
        }
        if self.vault.count() == 0 {
            list = list.child(text("没有未提交的草稿", 14., MUTED))
        }
        panel = panel.child(list);
        if self.vault.undo.is_some() {
            panel = panel.child(row().gap(px(8.)).child(text("已移除", 13., MUTED)).child(
                button("undo-draft", "撤销", None, true).on_click(cx.listener(|b, _, _, cx| {
                    if let Some((key, d, at)) = b.vault.undo.take()
                        && at.elapsed() < Duration::from_secs(8)
                        && b.vault.get(&key).is_none()
                    {
                        let _ = b.vault.set(&key, Some(d));
                    }
                    cx.notify()
                })),
            ));
        }
        if let Some(error) = self.vault.error {
            panel = panel
                .child(text(error, 13., AMBER).whitespace_normal())
                .when(self.vault.dirty(), |p| p.child(self.rescue(cx)));
        }
        #[cfg(windows)]
        if self.vault.failed_instance.is_some() {
            panel = panel.child(
                button("restore-storage", "保留原文件并新建草稿库", None, true).on_click(
                    cx.listener(|b, _, _, cx| {
                        if let Err(e) = b.vault.recover() {
                            b.vault.error = Some(e)
                        } else {
                            b.library.feedback = Some("草稿库已恢复，旧文件已保留。".into());
                        }
                        cx.notify()
                    }),
                ),
            )
        }
        panel = panel.child(text("草稿只加密保存在这台电脑。收起不会发送。", 12., MUTED));
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("draft-scrim")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .bg(rgba(0x152a405c))
                    .on_click(cx.listener(close)),
            )
            .child(panel)
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::{Draft, Path, Submission, Vault, fs, protect};
    fn item(text: &str) -> Draft {
        Draft {
            text: text.into(),
            cwd: Some("D:/fake-owner-folder".into()),
            manual: true,
            ..Default::default()
        }
    }
    fn open(path: &Path) -> Vault {
        let mut b = Vault::default();
        b.load_at(path.into(), "test-01").unwrap();
        b
    }
    #[test]
    fn encrypted_drafts_reopen_and_conflicting_writes_fail_closed() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let path = root.join("file.bin");
        let mut a = open(&path);
        let text = "DO-NOT-LOG-SECRET-草稿";
        a.set("", Some(item(text))).unwrap();
        a.set("ticket-a", Some(item("主工单"))).unwrap();
        let mut b = open(&path);
        assert!(b.get("").unwrap().manual && b.get("").unwrap().text == text);
        assert!(b.get("ticket-a").unwrap().text == "主工单");
        let data = fs::read(&path).unwrap();
        assert!(!data.windows(text.len()).any(|w| w == text.as_bytes()));
        assert!(!data.windows(10).any(|w| w == b"DO-NOT-LOG"));
        assert!(protect(&data, false, "another-user-database").is_err());
        a.set("", None).unwrap();
        b.set("ticket-b", Some(item("Another card"))).unwrap();
        assert!(b.set("", Some(item("stale"))).is_err());
        assert!(b.dirty());
        let mut c = open(&path);
        assert!(c.get("").is_none() && c.get("ticket-b").is_some() && c.count() == 2);
        c.mark("ticket-a", None).unwrap();
        let mut after = open(&path);
        assert!(after.get("ticket-a").unwrap().in_doubt);
        assert!(after.mark("ticket-a", None).is_err());
        fs::write(&path, b"damaged").unwrap();
        assert!(Vault::default().load_at(path.clone(), "test-01").is_err());
        assert!(c.set("ticket-a", None).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"damaged");
        for file in [&path, &path.with_extension("lock")] {
            fs::remove_file(file).unwrap()
        }
        fs::remove_dir(root).unwrap();
    }
    #[test]
    fn unacknowledged_submission_keeps_its_identity_without_plaintext() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let path = root.join("data.bin");
        let mut a = open(&path);
        let text = "never send a new event twice";
        a.change("", Some(item(text)));
        let pending: Submission = serde_json::from_value(serde_json::json!({
           "eventId":"same-event","revision":2,"instance":"test-01","cwd":"X:/work","oneTime":false,
           "text":text,"manual":true
        }))
        .unwrap();
        a.mark("", Some(pending)).unwrap();
        let mut saved = open(&path);
        assert!(saved.mark("", None).is_err());
        assert!(saved.get("").unwrap().pending.as_ref().unwrap().event_id == "same-event");
        assert!(!String::from_utf8_lossy(&fs::read(&path).unwrap()).contains(text));
        for file in [&path, &path.with_extension("lock")] {
            fs::remove_file(file).unwrap()
        }
        fs::remove_dir(root).unwrap();
    }
}
