//! The running launcher remains the transaction coordinator until the new
//! tray has prepared its window, board and a *gated* Gateway.
use super::package::Package;
use crate::updates::{self, FILES, Manifest, Result, ensure, regular};
use std::{
    env,
    fs::{self, File, OpenOptions},
    io,
    os::windows::{fs::MetadataExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

const MARKER: &str = ".workbench-installing";
const SPACE: &str = "无法写入升级目录，请检查权限和可用空间。";
const BUSY: &str = "数据库仍在使用，请先关闭独立运行的 Gateway。";
pub fn marker(root: &Path) -> PathBuf {
    root.join(MARKER)
}
fn directory(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir() && m.file_attributes() & 0x400 == 0)
}
fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}
fn claim(db: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(sibling(db, ".lock"))
        .map_err(|_| BUSY)?;
    fs2::FileExt::try_lock_exclusive(&file).map_err(|_| BUSY)?;
    Ok(file)
}
fn copy_new(from: &Path, to: &Path) -> Result<()> {
    ensure(regular(from), "备份源不可读，请检查配置及数据库。")?;
    let mut src = File::open(from).map_err(|_| SPACE)?;
    let mut dst = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(to)
        .map_err(|_| SPACE)?;
    let copied = io::copy(&mut src, &mut dst).map_err(|_| SPACE)?;
    dst.sync_all().map_err(|_| SPACE)?;
    ensure(
        copied == src.metadata().map_err(|_| SPACE)?.len(),
        "备份长度校验失败。",
    )
}
fn db_path() -> Result<PathBuf> {
    let path = match env::var_os("OMP_WORKBENCH_DB") {
        Some(p) => PathBuf::from(p),
        None => updates::home()?.join("workbench.sqlite"),
    };
    ensure(
        path.is_absolute() && regular(&path),
        "找不到当前数据库。请先启动 Gateway，使用自定义路径时请指定绝对路径。",
    )?;
    path.canonicalize()
        .map_err(|_| "无法确认数据库位置。".into())
}
fn checkpoint(db: &Path) -> Result<()> {
    use rusqlite::{Connection, OpenFlags};
    let conn =
        Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_WRITE).map_err(|_| BUSY)?;
    conn.busy_timeout(Duration::from_secs(2))
        .map_err(|_| BUSY)?;
    let busy: i64 = conn
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))
        .map_err(|_| BUSY)?;
    ensure(busy == 0, BUSY)?;
    drop(conn);
    for suffix in ["-wal", "-journal"] {
        let p = sibling(db, suffix);
        ensure(
            !p.exists() || p.metadata().is_ok_and(|m| m.len() == 0),
            BUSY,
        )?;
    }
    Ok(())
}
pub fn explain(code: &str) -> &'static str {
    match code {
        "saved" => "有已保存或正在恢复的会话。请先在原配置中回复并完成，或明确终止对应任务。",
        "busy" => "任务正在执行或进程尚未确认退出，请先查看占用。",
        "effects" => "有工作目录或子任务待核对，请先在原卡检查占用。",
        "sessions" => "仍有在线会话，请先保存并正常退出原终端。",
        "queue" => "任务正在排队，请先暂停后续步骤或等任务结束。",
        _ => "无法确认工作台空闲，操作已取消。",
    }
}
pub fn check_current(root: &Path, version: &str) -> Result<Manifest> {
    ensure(
        directory(root) && directory(&root.join("app")) && directory(&root.join("app/omp")),
        "安装目录包含链接或结构不完整，请使用完整发行包。",
    )?;
    let m = Manifest::read(root)?;
    ensure(
        m.version == version && updates::version(version).is_some(),
        "当前版本无法核实，未执行安装。",
    )?;
    m.verify(root)?;
    Ok(m)
}
fn config_path(root: &Path, selected: Option<&Path>) -> Result<Option<PathBuf>> {
    let Some(path) = selected.map(Path::to_owned) else {
        return Ok(None);
    };
    ensure(path.is_absolute(), "请用绝对路径指定启动配置。")?;
    let json = updates::limited(&path, 4 * 1024 * 1024)?;
    let value: serde_json::Value =
        serde_json::from_slice(&json).map_err(|_| "启动配置格式不正确。")?;
    // Absolute paths pinned by our generated config stay unchanged in-place.
    // Never patch arbitrary custom commands or silently change their privileges.
    let ext = root
        .join("app/omp/workbench.ts")
        .canonicalize()
        .map_err(|_| SPACE)?;
    if let Some(arg) = value
        .get("activation")
        .and_then(|a| a.get(0))
        .and_then(|v| v.as_str())
    {
        let exe = Path::new(arg);
        if exe
            .file_name()
            .is_some_and(|n| n == "omp-workbench-gateway.exe")
        {
            ensure(
                exe.is_absolute()
                    && exe.canonicalize().ok()
                        == root
                            .join("app/omp-workbench-gateway.exe")
                            .canonicalize()
                            .ok(),
                "启动配置指向另一个工作台的 Gateway。请核对后再升级。",
            )?;
        }
    }
    check_extensions(&value, &ext)?;
    Ok(Some(path))
}

pub struct Transaction {
    root: PathBuf,
    work: PathBuf,
    backup: PathBuf,
    db: PathBuf,
    config: Option<PathBuf>,
    original: Manifest,
    package: Package,
    swapped: Vec<&'static str>,
    guard: Option<File>,
    locked: bool,
    database_replaced: bool,
    committed: bool,
}

impl Transaction {
    pub fn prepare(
        root: &Path,
        local: &str,
        package: Package,
        selected: Option<&Path>,
    ) -> Result<Self> {
        let original = check_current(root, local)?;
        ensure(
            updates::version(&package.manifest.version) > updates::version(local)
                && package.manifest.schema_version >= original.schema_version,
            "新版不支持当前数据库。",
        )?;
        ensure(
            !marker(root).exists(),
            "发现未完成的升级，请先检查备份目录。",
        )?;
        let db = db_path()?;
        let config = config_path(root, selected)?;
        let id = format!("{}-{}", local, uuid::Uuid::new_v4().simple());
        let backup = updates::home()?.join("backups").join(&id);
        let work = root.join(format!(".workbench-{id}"));
        fs::create_dir(&work).map_err(|_| SPACE)?;
        for sub in [
            "new",
            "old",
            "old/app",
            "old/app/omp",
            "failed",
            "failed/app",
            "failed/app/omp",
        ] {
            fs::create_dir(work.join(sub)).map_err(|_| SPACE)?;
        }
        package.write(&work.join("new"))?;
        // Only a marker created here may be removed. It is not a command
        // file; interrupted installations fail closed at normal launch.
        updates::write_new(
            &marker(root),
            format!("{}\n{}\n", work.display(), backup.display()).as_bytes(),
        )?;
        Ok(Self {
            root: root.into(),
            work,
            backup,
            db,
            config,
            original,
            package,
            swapped: vec![],
            guard: None,
            locked: true,
            database_replaced: false,
            committed: false,
        })
    }
    pub fn backup_and_probe(&mut self) -> Result<()> {
        self.guard = Some(claim(&self.db)?);
        checkpoint(&self.db)?;
        fs::create_dir_all(self.backup.parent().unwrap()).map_err(|_| SPACE)?;
        fs::create_dir(&self.backup).map_err(|_| SPACE)?;
        let saved = self.backup.join("workbench.sqlite");
        copy_new(&self.db, &saved)?;
        if let Some(config) = &self.config {
            copy_new(config, &self.backup.join("launch.json"))?;
        }
        let probe = self.backup.join("migration-probe.sqlite");
        copy_new(&saved, &probe)?;
        let bin = self.work.join("new/app/omp-workbench-gateway.exe");
        self.package.manifest.verify(&self.work.join("new"))?;
        let mut probe_command = Command::new(bin);
        probe_command
            .env_remove("OMP_WORKBENCH_LAUNCH")
            .env_remove("OMP_WORKBENCH_CONFIG_HASH");
        if let Some(config) = &self.config {
            probe_command.env("OMP_WORKBENCH_LAUNCH", config);
        }
        let mut child = probe_command
            .args(["--validate-upgrade"])
            .arg(&probe)
            .current_dir(self.work.join("new/app"))
            .creation_flags(CREATE_NO_WINDOW)
            .env_remove("OMP_WORKBENCH_TOKEN")
            .env_remove("OMP_WORKBENCH_SOURCE_TOKEN")
            .env_remove("OMP_WORKBENCH_LISTENER_TOKEN")
            .env("OMP_WORKBENCH_DB", &probe)
            .env("OMP_WORKBENCH_NOTIFICATIONS", "off")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "新版 Gateway 无法启动。")?;
        if !super::manager::wait_exit(&mut child, Duration::from_secs(60)) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("数据库试迁移超时，未替换工作台。".into());
        }
        let output = child.wait_with_output().map_err(|_| SPACE)?;
        ensure(
            output.status.success()
                && String::from_utf8_lossy(&output.stdout).trim()
                    == format!("verified {}", self.package.manifest.schema_version),
            "新版试迁移或配置检查失败，未替换工作台。",
        )?;
        // The validated copy may contain a new schema. Keep it until
        // activation. Never run a trial migration against the original.
        checkpoint(&probe)?;
        if let Some(path) = &self.config {
            ensure(
                updates::limited(path, 4 * 1024 * 1024)?
                    == updates::limited(&self.backup.join("launch.json"), 4 * 1024 * 1024)?,
                "配置在升级期间发生变化，安装已取消。",
            )?;
        }
        Ok(())
    }
    pub fn swap(&mut self) -> Result<()> {
        ensure(self.guard.is_some(), BUSY)?;
        check_current(&self.root, &self.original.version)?;
        self.package.manifest.verify(&self.work.join("new"))?;
        // Both renames stay on this volume. Only the eight known files move.
        for name in FILES[1..].iter().chain(FILES[..1].iter()).copied() {
            let live = self.root.join(name);
            fs::rename(&live, self.work.join("old").join(name))
                .map_err(|_| format!("无法替换 {name}，请检查文件占用。"))?;
            self.swapped.push(name);
            fs::rename(self.work.join("new").join(name), &live)
                .map_err(|_| format!("新版 {name} 无法就位。"))?;
        }
        check_current(&self.root, &self.package.manifest.version)?;
        Ok(())
    }
    pub fn quarantine(&mut self) {
        self.committed = true;
    }
    pub fn commit(&mut self) -> Result<()> {
        // The next pipe write authorizes business traffic. Never restore an
        // old database after this point, even if the acknowledgement is lost.
        ensure(self.guard.is_some(), BUSY)?;
        if let Some(config) = &self.config {
            ensure(
                updates::limited(config, 4 * 1024 * 1024)?
                    == updates::limited(&self.backup.join("launch.json"), 4 * 1024 * 1024)?,
                "配置已变化，请重新确认。",
            )?;
        }
        if self.original.schema_version != self.package.manifest.schema_version {
            // Only swap an upgraded snapshot after the replacement tray,
            // listening socket and native window have all acknowledged readiness.
            let candidate = sibling(&self.db, &format!(".migrated-{}", uuid::Uuid::new_v4()));
            copy_new(&self.backup.join("migration-probe.sqlite"), &candidate)?;
            updates::replace(&candidate, &self.db).map_err(|_| BUSY)?;
            self.database_replaced = true;
        }
        fs::remove_file(marker(&self.root)).map_err(|_| "无法结束安装事务。")?;
        self.locked = false;
        self.committed = true;
        self.guard = None;
        let _ = fs::remove_file(self.backup.join("migration-probe.sqlite"));
        Ok(())
    }
    pub fn backup(&self) -> &Path {
        &self.backup
    }
    fn clean_unused_stage(&self) {
        // Only remove our own exact contents after the old installation is
        // verified. Unexpected files and failed restorations remain untouched.
        for sub in ["new", "failed"] {
            let dir = self.work.join(sub);
            if !directory(&dir) || !directory(&dir.join("app")) || !directory(&dir.join("app/omp"))
            {
                continue;
            }
            for name in FILES {
                let file = dir.join(name);
                if let Ok(data) = updates::limited(&file, 96 * 1024 * 1024)
                    && self.package.matches(name, &data)
                {
                    let _ = fs::remove_file(file);
                }
            }
        }
        for sub in ["new", "failed", "old"] {
            let dir = self.work.join(sub);
            for d in [dir.join("app/omp"), dir.join("app"), dir] {
                if directory(&d) {
                    let _ = fs::remove_dir(d);
                }
            }
        }
        let _ = fs::remove_dir(&self.work);
    }
    fn undo(&mut self) -> Result<()> {
        if self.committed {
            return Err("新版已经接管，不能回写旧数据库。".into());
        }
        if self.database_replaced {
            ensure(self.guard.is_some(), BUSY)?;
            let snapshot = self.backup.join("workbench.sqlite");
            let tmp = sibling(&self.db, &format!(".restore-{}", uuid::Uuid::new_v4()));
            copy_new(&snapshot, &tmp)?;
            updates::replace(&tmp, &self.db).map_err(|_| BUSY)?;
        }
        while let Some(&name) = self.swapped.last() {
            let origin = self.root.join(name);
            if origin.exists() {
                fs::rename(&origin, self.work.join("failed").join(name)).map_err(|_| SPACE)?;
            }
            fs::rename(self.work.join("old").join(name), origin).map_err(|_| SPACE)?;
            self.swapped.pop();
        }
        self.original.verify(&self.root)?;
        if self.locked {
            fs::remove_file(marker(&self.root)).map_err(|_| SPACE)?;
            self.locked = false
        }
        self.guard = None;
        self.clean_unused_stage();
        Ok(())
    }
    pub fn rollback(&mut self, why: String) -> String {
        match self.undo() {
            Ok(()) => format!("{why}\n仍使用原版本，已下载的包保留。"),
            Err(_) => format!(
                "{why}\n未能确认恢复。请保留安装目录，检查程序备份 {} 和数据备份 {}。",
                self.work.join("old").display(),
                self.backup.display()
            ),
        }
    }
}

fn check_extensions(value: &serde_json::Value, ext: &Path) -> Result<()> {
    let projects = value
        .get("projects")
        .and_then(|v| v.as_object())
        .into_iter()
        .flat_map(|p| p.values());
    for profile in std::iter::once(value).chain(projects) {
        for key in [
            "worker",
            "boardWorker",
            "developmentWorker",
            "verifier",
            "ompRouter",
            "router",
        ] {
            if let Some(args) = profile[key].as_array() {
                for (i, v) in args.iter().enumerate() {
                    let Some(flag) = v.as_str() else { continue };
                    let arg = match flag {
                        "--extension" | "-e" | "--trusted-extension" | "--hook" => {
                            args.get(i + 1).and_then(|v| v.as_str())
                        }
                        _ => flag
                            .strip_prefix("--extension=")
                            .or_else(|| flag.strip_prefix("--trusted-extension="))
                            .or_else(|| flag.strip_prefix("--hook="))
                            .or_else(|| flag.strip_prefix("-e=")),
                    };
                    if let Some(path) = arg.map(Path::new)
                        && path
                            .file_name()
                            .is_some_and(|n| n.eq_ignore_ascii_case("workbench.ts"))
                    {
                        ensure(
                            path.is_absolute() && path.canonicalize().is_ok_and(|p| p == ext),
                            "启动配置指向其他目录的 workbench.ts。请核对配置，避免升级后仍用旧扩展。",
                        )?;
                    }
                }
            }
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::check_extensions;
    use serde_json::json;
    #[test]
    fn check_nested_workers_before_stopping() {
        let target = std::env::current_exe().unwrap();
        let projects = json!({"projects":{"p":{"developmentWorker":["omp","--extension=C:/other/workbench.ts"]}}});
        assert!(check_extensions(&projects, &target).is_err());
        assert!(
            check_extensions(&json!({"boardWorker":["omp","-e","workbench.ts"]}), &target).is_err()
        );
        assert!(
            check_extensions(&json!({"boardWorker":["omp","-e","different.ts"]}), &target).is_ok()
        );
    }
}
