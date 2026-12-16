//! Release discovery and local preferences, shared by the Windows board and tray.
//! No Gateway connection, control token, or database is involved in checking.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    env,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Storage::FileSystem::{MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW},
    UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
};
mod network;
pub type Result<T> = std::result::Result<T, String>;
pub const REPO: &str = "BaiYunfeiii/omp-agent-workbench";
pub const TARGET: &str = "x86_64-pc-windows-msvc";
pub const MAX_ZIP: usize = 64 * 1024 * 1024;
pub const FILES: [&str; 8] = [
    "omp-workbench.exe",
    "app/omp-workbench-board.exe",
    "app/omp-workbench-gateway.exe",
    "app/omp/workbench.ts",
    "app/omp/independent.yml",
    "QUICKSTART.md",
    "THIRD-PARTY-NOTICES.txt",
    "BUILDINFO.json",
];
pub const DRAFT_MSG: u32 = 0x8000 + 87;
pub const UPDATE_MSG: u32 = 0x8000 + 83;
pub const CHOOSE_MSG: u32 = 0x8000 + 84;
pub const REPAIR_MSG: u32 = 0x8000 + 85;
pub const REMEMBER_MSG: u32 = 0x8000 + 86;
pub const SELECTION_ENV: &str = "OMP_WORKBENCH_PROFILE_STATE";
pub const UPDATE_ENV: &str = "OMP_WORKBENCH_INSTALL_WINDOW";
const THROTTLE: &str = "GitHub 要求稍后再试。";
const QUOTA: &str = "GitHub 匿名请求额度已用完。";
pub type Progress = Arc<AtomicUsize>;
pub const VERIFYING: usize = usize::MAX;
const INVALID: &str = "发布信息不完整，无法确认新版本。";
pub const OFFICIAL: &str = "https://github.com/BaiYunfeiii/omp-agent-workbench/releases";
pub fn ensure(ok: bool, msg: &str) -> Result<()> {
    if ok { Ok(()) } else { Err(msg.into()) }
}
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
pub fn sha(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}
pub fn valid_hash(v: &str) -> bool {
    v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit())
}
pub fn version(tag: &str) -> Option<[u32; 3]> {
    let mut parts = tag.strip_prefix('v')?.split('.');
    let mut triple = [0; 3];
    for p in &mut triple {
        let n = parts.next()?;
        if n.is_empty()
            || n.len() > 1 && n.starts_with('0')
            || !n.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        *p = n.parse().ok()?;
    }
    parts.next().is_none().then_some(triple)
}
pub fn regular(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.file_attributes() & 0x400 == 0)
}
pub fn limited(path: &Path, max: usize) -> Result<Vec<u8>> {
    ensure(regular(path), "找不到所需的本地文件。")?;
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|f| f.take(max as u64 + 1).read_to_end(&mut bytes))
        .map_err(|_| "无法读取本地文件。")?;
    ensure(bytes.len() <= max, "本地文件超过大小限制。")?;
    Ok(bytes)
}
#[derive(Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub version: String,
    pub target: String,
    pub schema_version: u32,
    pub sha256: BTreeMap<String, String>,
}
impl Manifest {
    pub fn parse(data: &[u8]) -> Result<Self> {
        let m: Self = serde_json::from_slice(data).map_err(|_| "BUILDINFO.json 无法读取。")?;
        ensure(
            m.target == TARGET
                && m.schema_version > 0
                && m.sha256.len() == FILES.len() - 1
                && FILES[..7]
                    .iter()
                    .all(|p| m.sha256.get(*p).is_some_and(|h| valid_hash(h))),
            "发行包与 Windows x64 版本不匹配或缺少组件。",
        )?;
        Ok(m)
    }
    pub fn read(root: &Path) -> Result<Self> {
        Self::parse(&limited(&root.join("BUILDINFO.json"), 64 * 1024)?)
    }
    pub fn verify(&self, root: &Path) -> Result<()> {
        for (path, expected) in &self.sha256 {
            let file = root.join(path);
            let actual = sha(&limited(&file, 96 * 1024 * 1024)?);
            ensure(
                &actual == expected,
                &format!("文件 {path} 已更改，未覆盖。请完整解压官方发行包。"),
            )?;
        }
        Ok(())
    }
}
pub fn install_dir() -> Option<PathBuf> {
    let exe = env::current_exe().ok()?;
    let dir = exe.parent()?;
    Some(
        if dir.file_name().is_some_and(|v| v == "app")
            && exe
                .file_name()
                .is_some_and(|v| v == "omp-workbench-board.exe")
        {
            dir.parent()?
        } else {
            dir
        }
        .into(),
    )
}
pub fn local(root: &Path) -> String {
    Manifest::read(root)
        .ok()
        .map(|m| m.version)
        .filter(|v| {
            version(v).is_some()
                || v.starts_with("local-preview-")
                    && v.len() <= 40
                    && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        .unwrap_or_default()
}
pub fn home() -> Result<PathBuf> {
    Ok(env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|v| v.is_absolute())
        .ok_or("找不到本机工作台数据目录。")?
        .join("OMP-Agent-Workbench"))
}
pub fn replace(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    let wide = |path: &Path| {
        path.as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>()
    };
    let ok = unsafe {
        MoveFileExW(
            wide(from).as_ptr(),
            wide(to).as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok != 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}
pub fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|_| "无法创建文件，请检查目录权限和可用空间。")?;
    f.write_all(bytes)
        .and_then(|_| f.sync_all())
        .map_err(|_| "保存失败，请检查磁盘空间。".into())
}
pub fn atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4().simple()));
    let result = write_new(&tmp, bytes)
        .and_then(|_| replace(&tmp, path).map_err(|_| "文件被占用，保存失败。".into()));
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Release {
    pub tag: String,
    pub id: u64,
    pub zip_id: u64,
    pub checksum_id: u64,
    pub bytes: u64,
    pub hash: String,
    pub checksum_hash: String,
}
impl Release {
    pub fn ready(&self) -> bool {
        version(&self.tag).is_some()
            && self.id > 0
            && self.zip_id > 0
            && self.checksum_id > 0
            && (1..=MAX_ZIP as u64).contains(&self.bytes)
            && valid_hash(&self.hash)
            && valid_hash(&self.checksum_hash)
    }
    pub fn filename(&self) -> String {
        format!("omp-agent-workbench-{}-windows-x64.zip", self.tag)
    }
    pub fn newer(&self, local: &str) -> bool {
        matches!((version(&self.tag),version(local)),(Some(to),Some(from)) if to>from)
    }
    pub fn file(&self) -> Result<PathBuf> {
        ensure(self.ready(), INVALID)?;
        Ok(home()?.join("updates").join(format!("{}.zip", self.hash)))
    }
    pub fn cached(&self) -> bool {
        self.file()
            .is_ok_and(|p| regular(&p) && p.metadata().is_ok_and(|m| m.len() == self.bytes))
    }
}
#[derive(Deserialize)]
struct ApiRelease {
    tag_name: String,
    id: u64,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
    body: Option<String>,
}
#[derive(Deserialize)]
struct Asset {
    name: String,
    id: u64,
    size: u64,
    state: String,
    digest: Option<String>,
}
impl Asset {
    fn hash(&self) -> String {
        self.digest
            .as_deref()
            .and_then(|d| d.strip_prefix("sha256:"))
            .filter(|v| valid_hash(v))
            .unwrap_or("")
            .to_ascii_lowercase()
    }
}
// Read-only plain text for the expandable changelog, never executable markup.
// Identity and downloaded file verification do not depend on the release prose.
fn excerpt(body: &str) -> String {
    let mut notes = String::new();
    for line in body.lines().take(80) {
        let line = line
            .trim()
            .trim_start_matches('#')
            .trim()
            .replace("**", "")
            .replace('`', "");
        if line.is_empty() || line.contains("](") || line.contains("://") {
            continue;
        }
        if !notes.is_empty() {
            notes.push_str("\r\n");
        }
        notes.extend(
            line.chars()
                .filter(|c| {
                    !c.is_control() && !matches!(*c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                })
                .take(350),
        );
        if notes.len() > 2300 {
            notes.push('…');
            break;
        }
    }
    notes
}
#[cfg(test)]
fn parse_release(data: &[u8]) -> Result<Release> {
    parse_metadata(data).map(|(r, _)| r)
}
fn parse_metadata(data: &[u8]) -> Result<(Release, String)> {
    let meta: ApiRelease = serde_json::from_slice(data).map_err(|_| INVALID)?;
    ensure(
        !meta.draft && !meta.prerelease && meta.id != 0 && version(&meta.tag_name).is_some(),
        INVALID,
    )?;
    let mut rel = Release {
        tag: meta.tag_name,
        id: meta.id,
        bytes: 0,
        zip_id: 0,
        checksum_id: 0,
        hash: String::new(),
        checksum_hash: String::new(),
    };
    let name = rel.filename();
    for a in meta.assets {
        if a.state != "uploaded" || a.size == 0 {
            continue;
        }
        if a.name == name {
            ensure(rel.zip_id == 0, INVALID)?;
            rel.zip_id = a.id;
            rel.bytes = a.size;
            rel.hash = a.hash();
        } else if a.name == format!("{name}.sha256") && a.size <= 4096 {
            ensure(rel.checksum_id == 0, INVALID)?;
            rel.checksum_id = a.id;
            rel.checksum_hash = a.hash();
        }
    }
    Ok((rel, excerpt(meta.body.as_deref().unwrap_or_default())))
}
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct State {
    pub auto: bool,
    pub skipped: String,
    pub last: u64,
    pub attempt: u64,
    pub rate_until: u64,
    pub release: Option<Release>,
    pub failure: Option<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub notes: String,
}
impl State {
    pub fn read() -> Self {
        home()
            .ok()
            .and_then(|p| limited(&p.join("updates.json"), 32768).ok())
            .and_then(|s| serde_json::from_slice::<Self>(&s).ok())
            .map(|mut s| {
                s.release = s.release.filter(|v| version(&v.tag).is_some());
                if s.rate_until > now() + 86400 {
                    s.rate_until = 0
                }
                s
            })
            .unwrap_or_default()
    }
    pub fn due(&self, at: u64) -> bool {
        self.auto
            && at >= self.rate_until
            && at.saturating_sub(self.attempt.max(self.last)) >= 86400
    }
    pub fn available(&self, local: &str) -> Option<&Release> {
        self.release
            .as_ref()
            .filter(|r| r.ready() && r.newer(local))
    }
    pub fn badge(&self, local: &str) -> bool {
        self.available(local).is_some_and(|r| r.tag != self.skipped)
    }
    pub fn retry_notice(&self, at: u64) -> Option<String> {
        let remaining = self.rate_until.saturating_sub(at);
        if remaining > 0 {
            let reason = if self.failure.as_deref() == Some(QUOTA) {
                "GitHub 匿名请求额度已用完"
            } else {
                "GitHub 要求暂停请求"
            };
            let delay = if remaining < 60 {
                format!("{remaining} 秒")
            } else {
                format!("{} 分 {:02} 秒", remaining / 60, remaining % 60)
            };
            return Some(format!("{reason}，{delay}后可重试。"));
        }
        if matches!(
            self.failure.as_deref(),
            Some(THROTTLE | QUOTA | "GitHub 暂时限制访问。")
        ) {
            return Some("等待时间已过，可以重试。".into());
        }
        None
    }
    pub fn headline(&self, local: &str) -> String {
        if let Some(notice) = self.retry_notice(now()) {
            return notice;
        }
        if let Some(text) = &self.failure {
            return format!("本次检查失败。{text}");
        }
        if version(local).is_none() {
            return if local.starts_with("local-preview-") {
                "本地预览版，不参与正式版比较。"
            } else {
                "无法确认当前版本，请核对 BUILDINFO.json。"
            }
            .into();
        }
        let Some(r) = self.release.as_ref() else {
            return "还没有检查过更新。".to_string();
        };
        if r.tag == local {
            return "已是最新正式版。".to_string();
        }
        if !r.newer(local) {
            return "本机版本更高，无需降级。".into();
        }
        if !r.ready() {
            return format!("已发布 {}，Windows x64 附件或校验信息尚未就绪。", r.tag);
        }
        if self.skipped == r.tag {
            return format!("已跳过 {}，仍可手动下载。", r.tag);
        }
        if r.cached() {
            return format!("{} 已下载，可以安装。", r.tag);
        }
        format!("发现新版 {} · {:.1} MB", r.tag, r.bytes as f64 / 1_048_576.)
    }
}
fn take(path: &str) -> Result<File> {
    let dir = home()?;
    fs::create_dir_all(&dir).map_err(|_| "无法访问工作台数据目录。")?;
    let f = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir.join(path))
        .map_err(|_| "无法打开更新状态。")?;
    fs2::FileExt::try_lock_exclusive(&f).map_err(|_| "正在处理更新，请稍后查看。")?;
    Ok(f)
}
pub fn modify(f: impl FnOnce(&mut State)) -> Result<State> {
    let _lock = take("updates.state.lock")?;
    let mut s = State::read();
    f(&mut s);
    atomic(
        &home()?.join("updates.json"),
        &serde_json::to_vec(&s).map_err(|_| INVALID)?,
    )?;
    Ok(s)
}
fn fresh(automatic: bool) -> Result<State> {
    let saved = State::read();
    if automatic && !saved.due(now()) {
        return Ok(saved);
    }
    ensure(saved.rate_until <= now(), "已达到 GitHub 请求限制。")?;
    if automatic {
        modify(|s| s.attempt = now())?;
    }
    let result = network::get(true, format!("/repos/{REPO}/releases/latest"), 1024 * 1024)
        .and_then(|b| parse_metadata(&b));
    match result {
        Ok((rel, notes)) => modify(|s| {
            s.notes = notes;
            s.last = now();
            s.release = Some(rel);
            s.failure = None;
            s.rate_until = 0;
        }),
        Err(reason) => {
            let _ = modify(|s| s.failure = Some(reason.clone()));
            Err(reason)
        }
    }
}
pub fn check(automatic: bool) -> Result<State> {
    // A concurrent board and tray share a single request even across processes.
    let _guard = take("updates.fetch.lock")?;
    fresh(automatic)
}
fn asset(rel: &Release, checksum: bool) -> Result<Vec<u8>> {
    asset_progress(rel, checksum, None)
}
fn asset_progress(rel: &Release, checksum: bool, progress: Option<Progress>) -> Result<Vec<u8>> {
    let name = rel.filename();
    network::get_progress(
        false,
        format!(
            "/{REPO}/releases/download/{}/{}{}",
            rel.tag,
            name,
            if checksum { ".sha256" } else { "" }
        ),
        if checksum { 4096 } else { rel.bytes as usize },
        progress,
    )
}
fn validate_sidecar(rel: &Release, contents: &[u8]) -> Result<()> {
    let line = std::str::from_utf8(contents)
        .map_err(|_| "校验文件不是有效文本。")?
        .trim_end_matches(['\r', '\n']);
    ensure(
        sha(contents) == rel.checksum_hash && line == format!("{}  {}", rel.hash, rel.filename()),
        "校验文件不匹配，已取消。",
    )
}
pub fn verified_zip(
    local: &str,
    expected: &Release,
    download: bool,
    progress: Option<Progress>,
) -> Result<(Release, Vec<u8>)> {
    let _guard = take("updates.fetch.lock")?;
    // Never install by trusting data in the preferences or cached ZIP.
    let release = fresh(false)?.release.ok_or(INVALID)?;
    ensure(
        release.ready() && release.newer(local) && release == *expected,
        "发布版本或附件已变化，请重新检查。",
    )?;
    let path = release.file()?;
    let side = asset(&release, true)?;
    validate_sidecar(&release, &side)?;
    if let Ok(data) = limited(&path, MAX_ZIP)
        && data.len() as u64 == release.bytes
        && sha(&data) == release.hash
    {
        return Ok((release, data));
    }
    if regular(&path) {
        let _ = fs::remove_file(&path);
    }
    ensure(download, "下载包缺失或已损坏，请重新下载。")?;
    let data = asset_progress(&release, false, progress.clone())?;
    if let Some(counter) = progress {
        counter.store(VERIFYING, Ordering::Relaxed)
    }
    ensure(
        data.len() as u64 == release.bytes && sha(&data) == release.hash,
        "下载包校验失败，不会安装。",
    )?;
    fs::create_dir_all(path.parent().unwrap()).map_err(|_| "无法建立下载缓存。")?;
    atomic(&path, &data)?;
    Ok((release, data))
}
pub fn open_release(version_tag: Option<&str>) -> Result<()> {
    let page = match version_tag.filter(|tag| version(tag).is_some()) {
        Some(tag) => format!("{OFFICIAL}/tag/{tag}"),
        None => OFFICIAL.into(),
    };
    let url = page.encode_utf16().chain([0]).collect::<Vec<_>>();
    let open = "open".encode_utf16().chain([0]).collect::<Vec<_>>();
    let code = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            open.as_ptr(),
            url.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    ensure(code as usize > 32, "无法打开浏览器，请从发布页查看。")
}

#[cfg(test)]
mod tests;
