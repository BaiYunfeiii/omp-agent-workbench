//! Only the tray chooses executable configuration. Window messages carry no file names.
use super::super::{confirm, wide};
use super::*;
use crate::updates::{atomic, ensure, home, limited, sha, write_new};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{env, fs};
use windows_sys::Win32::UI::Controls::Dialogs::{
    CommDlgExtendedError, GetOpenFileNameW, OFN_DONTADDTORECENT, OFN_FILEMUSTEXIST,
    OFN_HIDEREADONLY, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};

const LAUNCH: &str = "OMP_WORKBENCH_LAUNCH";
const HASH: &str = "OMP_WORKBENCH_CONFIG_HASH";
const CHANGED: &str = "启动配置已修改或移走。请在托盘中重新选择可信的配置文件。";
const CUSTOM: &str =
    "无法自动识别 OMP 启动命令。请在设置中查看配置步骤，生成新文件并保留自定义设置。";

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub(in crate::tray) struct Pin {
    pub path: PathBuf,
    hash: String,
}

#[derive(Deserialize, Serialize)]
struct Choice {
    selected: Pin,
    // An old shortcut may still specify the exact file we just replaced.
    superseded: Option<Pin>,
}

impl Pin {
    fn read(path: PathBuf) -> Outcome<Self> {
        ensure(path.is_absolute(), CHANGED)?;
        let bytes = limited(&path, 4 * 1024 * 1024).map_err(|_| CHANGED)?;
        Ok(Self {
            path,
            hash: sha(&bytes),
        })
    }
    fn contents(&self) -> Outcome<Value> {
        let bytes = limited(&self.path, 4 * 1024 * 1024).map_err(|_| CHANGED)?;
        ensure(sha(&bytes) == self.hash, CHANGED)?;
        serde_json::from_slice(&bytes).map_err(|_| "启动配置不是有效的 JSON。".into())
    }
}

pub(in crate::tray) struct Profiles {
    pub file: Option<PathBuf>,
    from_env: Option<Pin>,
    pub active: Option<Pin>,
    pub saved: bool,
    pub current_saved: bool,
    pub missing: bool,
}

fn select(saved: Option<&Choice>, supplied: Option<&Pin>) -> Outcome<Option<Pin>> {
    if let Some(saved) = saved
        && (supplied.is_none()
            || supplied.is_some_and(|p| p.path == saved.selected.path)
            || saved.superseded.as_ref() == supplied)
    {
        let active = Pin::read(saved.selected.path.clone())?;
        ensure(active == saved.selected, CHANGED)?;
        return Ok(Some(active));
    }
    Ok(supplied.cloned())
}

impl Profiles {
    pub fn new(root: &Path, port: u16) -> Self {
        let key = format!(
            "{}\n{}\n{}",
            root.display(),
            port,
            env::var("OMP_WORKBENCH_DB").unwrap_or_default()
        );
        let file = home().ok().map(|dir| {
            dir.join("preferences")
                .join(format!("launch-{}.json", &sha(key.as_bytes())[..24]))
        });
        Self {
            file,
            from_env: None,
            active: None,
            saved: false,
            current_saved: false,
            missing: false,
        }
    }
    fn load(&self) -> Outcome<Option<Choice>> {
        let Some(file) = &self.file else {
            return Ok(None);
        };
        if !file.try_exists().map_err(|_| CHANGED)? {
            return Ok(None);
        }
        serde_json::from_slice(&limited(file, 65536)?).map_err(|_| CHANGED.into())
    }
    fn save(&self, pin: Option<&Pin>) -> Outcome<()> {
        let file = self.file.as_ref().ok_or("找不到本机配置目录。")?;
        fs::create_dir_all(file.parent().unwrap()).map_err(|_| "无法保存配置选择。")?;
        let choice = pin.map(|p| Choice {
            selected: p.clone(),
            superseded: self.from_env.clone().filter(|old| old != p),
        });
        atomic(
            file,
            &serde_json::to_vec_pretty(&choice).map_err(|_| "无法保存配置路径。")?,
        )
    }
    pub fn initialize(&mut self, root: &Path, handover: bool) -> Outcome<()> {
        self.from_env = env::var_os(LAUNCH)
            .map(|v| Pin::read(root.join(v)))
            .transpose()?;
        if handover {
            self.active = self.from_env.clone();
            if let Ok(hash) = env::var(HASH) {
                ensure(
                    self.active.as_ref().is_some_and(|p| p.hash == hash),
                    CHANGED,
                )?;
            }
        } else {
            let saved = self.load()?;
            self.active = select(saved.as_ref(), self.from_env.as_ref())?;
        }
        self.refresh();
        Ok(())
    }
    pub fn refresh(&mut self) {
        let stored = self.load().ok().flatten();
        self.saved = stored.is_some();
        self.current_saved = stored.is_some_and(|v| self.active.as_ref() == Some(&v.selected));
        self.missing = self
            .active
            .as_ref()
            .and_then(|p| p.contents().ok())
            .is_some_and(|v| v["worker"].is_array() && v["boardWorker"].is_null());
    }
    pub fn bind(&self, cmd: &mut Command) {
        cmd.env_remove(LAUNCH).env_remove(HASH);
        if let Some(p) = &self.active {
            cmd.env(LAUNCH, &p.path).env(HASH, &p.hash);
        }
    }
    pub fn checked_path(&self) -> Outcome<Option<&Path>> {
        if let Some(pin) = &self.active {
            pin.contents()?;
        }
        Ok(self.active.as_ref().map(|p| p.path.as_path()))
    }
}

fn is_named(file: &str, name: &str) -> bool {
    let p = Path::new(file);
    p.is_absolute() && p.file_name().is_some_and(|n| n.eq_ignore_ascii_case(name))
}

fn repaired(mut config: Value, app: &Path) -> Outcome<Value> {
    ensure(
        config["boardWorker"].is_null() && config["worker"].is_array(),
        "已有主 Worker 或尚未启用 OMP，未修改配置。",
    )?;
    let router: Vec<String> =
        serde_json::from_value(config["ompRouter"].clone()).map_err(|_| CUSTOM)?;
    let n = router.len();
    let base = if n >= 3
        && router[n - 2] == "--model"
        && !router[n - 1].starts_with('-')
        && !router[n - 1].trim().is_empty()
    {
        &router[..n - 2]
    } else {
        &router
    };
    ensure(
        match base {
            [exe] => is_named(exe, "omp.exe"),
            [exe, cli] => {
                is_named(exe, "bun.exe")
                    && Path::new(cli).is_absolute()
                    && Path::new(cli).ends_with("@oh-my-pi/pi-coding-agent/dist/cli.js")
            }
            _ => false,
        } && base.iter().all(|p| Path::new(p).is_file()),
        CUSTOM,
    )?;
    let extension = app.join("omp").join("workbench.ts");
    ensure(
        extension.is_file() && app.join("omp/independent.yml").is_file(),
        "本包缺少 OMP 扩展，请完整解压工作台。",
    )?;
    // A previously generated pair can still point at an older extracted package.
    // Relocate only these known paths, never alter its tool limits or custom commands.
    let mut standard = router.clone();
    standard.extend([
        "--tools".into(),
        "ask,workbench_report".into(),
        "--extension".into(),
    ]);
    if let Ok(worker) = serde_json::from_value::<Vec<String>>(config["worker"].clone())
        && worker.len() == standard.len() + 1
        && worker.starts_with(&standard)
        && Path::new(&worker[standard.len()]).ends_with("omp/workbench.ts")
        && let Some(old) = Path::new(&worker[standard.len()])
            .parent()
            .and_then(Path::parent)
        && config["activation"] == json!([old.join("omp-workbench-gateway.exe"), "activate"])
    {
        config["worker"][standard.len()] = json!(extension);
        config["activation"] = json!([app.join("omp-workbench-gateway.exe"), "activate"]);
    }
    let mut board = router;
    board.extend([
        "--extension".into(),
        extension.to_str().ok_or(CUSTOM)?.into(),
    ]);
    config["boardWorker"] = json!(board);
    config["boardInheritApproval"] = json!(true);
    Ok(config)
}

fn choose(owner: HWND) -> Outcome<Option<PathBuf>> {
    let mut path = vec![0u16; 32768];
    let title = wide("选择可信的工作台启动配置");
    let filter = wide("工作台配置 (*.json)\0*.json\0");
    let dir = wide(&home()?.to_string_lossy());
    let mut dialog = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: filter.as_ptr(),
        lpstrTitle: title.as_ptr(),
        lpstrFile: path.as_mut_ptr(),
        nMaxFile: path.len() as u32,
        lpstrInitialDir: dir.as_ptr(),
        Flags: OFN_DONTADDTORECENT
            | OFN_HIDEREADONLY
            | OFN_NOCHANGEDIR
            | OFN_FILEMUSTEXIST
            | OFN_PATHMUSTEXIST,
        ..Default::default()
    };
    if unsafe { GetOpenFileNameW(&mut dialog) } == 0 {
        ensure(
            unsafe { CommDlgExtendedError() } == 0,
            "无法打开配置选择器。",
        )?;
        return Ok(None);
    }
    let n = path.iter().position(|c| *c == 0).ok_or(CHANGED)?;
    Ok(Some(OsString::from_wide(&path[..n]).into()))
}

impl Manager {
    fn verify_launch(&self, pin: &Pin) -> Outcome<()> {
        let mut child = self
            .command("omp-workbench-gateway.exe")
            .arg("--check-launch")
            .arg(&pin.path)
            .arg(&pin.hash)
            .spawn()
            .map_err(|_| "无法检查配置。")?;
        if !wait_exit(&mut child, Duration::from_secs(10)) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("检查配置超时，未切换。".into());
        }
        ensure(
            child.wait().is_ok_and(|s| s.success()),
            "配置未通过检查。请核对工作目录、程序路径和项目设置。",
        )
    }

    pub(super) fn configure(&mut self, action: Action) -> Outcome<()> {
        let owner = self.window_id as HWND;
        if action == Action::Forget {
            if confirm(
                owner,
                "忘记已保存的启动配置？当前运行不变。下次启动仍会读取明确指定的环境变量。",
            ) {
                self.profiles.save(None)?;
                self.profiles.refresh();
            }
            return Ok(());
        }
        if action == Action::Remember {
            let active = self.profiles.active.as_ref().ok_or("请先选择启动配置。")?;
            active.contents()?;
            if confirm(
                owner,
                &format!(
                    "以后从此目录启动工作台时使用这份配置？\n{}\n启动时可能自动派工。",
                    active.path.display()
                ),
            ) {
                self.verify_launch(active)?;
                self.profiles.save(Some(active))?;
                self.profiles.refresh();
            }
            return Ok(());
        }
        self.ensure_consistent()?;
        let source = if action == Action::Repair {
            self.profiles.active.clone().ok_or("请先选择启动配置。")?
        } else {
            let Some(path) = choose(owner)? else {
                return Ok(());
            };
            Pin::read(path)?
        };
        let value = source.contents()?;
        let repair = action == Action::Repair
            || value["worker"].is_array() && value["boardWorker"].is_null();
        let replacement = if repair {
            Some(repaired(value, &self.root)?)
        } else {
            None
        };
        let description = if repair {
            "修复主 Worker 并记住新配置？\n保留原文件和自定义项目，使用本版扩展。只选择可信文件。\n工具与审批沿用本机 OMP，可能免审。"
        } else {
            "切换并记住这份配置？\n它可以运行本机程序，请只选择可信文件。"
        };
        if !confirm(
            owner,
            &format!(
                "{description}\n{}\n将重启 Gateway，排队任务可能开始执行。",
                source.path.display()
            ),
        ) {
            return Ok(());
        }
        source.contents()?;
        if self.gateway.is_some() && (repair || self.profiles.active.as_ref() != Some(&source)) {
            self.idle(false)?;
        }
        let next = if let Some(value) = replacement {
            let path = home()?.join(format!("board-{}.json", uuid::Uuid::new_v4().simple()));
            fs::create_dir_all(path.parent().unwrap()).map_err(|_| "无法保存新配置。")?;
            let bytes = serde_json::to_vec_pretty(&value).map_err(|_| CUSTOM)?;
            write_new(&path, &bytes)?;
            Pin {
                path,
                hash: sha(&bytes),
            }
        } else {
            source
        };
        self.verify_launch(&next)?;
        if self.gateway.is_some() && self.profiles.active.as_ref() == Some(&next) {
            self.profiles.save(Some(&next))?;
            self.profiles.refresh();
            return Ok(());
        }
        let running = self.gateway.is_some();
        if running {
            self.idle(true)?;
        }
        let old = self.profiles.active.replace(next.clone());
        if let Err(err) = self.start_gateway() {
            self.reap();
            if self.gateway.is_none() {
                self.profiles.active = old;
                if running && self.start_gateway().is_ok() {
                    return Err(format!("{err}\n已恢复原配置。"));
                }
            }
            return Err(format!("{err}\n没有记住新配置，请核对 Gateway 状态。"));
        }
        self.profiles.refresh();
        self.profiles
            .save(Some(&next))
            .map_err(|e| format!("已切换，但未记住配置。\n{e}"))?;
        self.profiles.refresh();
        if self.board.is_none() {
            self.open()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(test: impl FnOnce(&Path)) {
        let tmp = env::temp_dir().join(format!("wb-profile-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&tmp).unwrap();
        for name in [
            "omp.exe",
            "bun.exe",
            "@oh-my-pi/pi-coding-agent/dist/cli.js",
            "omp/workbench.ts",
            "omp/independent.yml",
        ] {
            let path = tmp.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "test").unwrap();
        }
        test(&tmp);
        fs::remove_dir_all(tmp).unwrap();
    }
    #[test]
    fn choose_only_verified_file_and_ignore_the_exact_obsolete_shortcut() {
        fixture(|dir| {
            let p = |name: &str| Pin::read(dir.join(name)).unwrap();
            let old = p("omp.exe");
            let new = p("bun.exe");
            let other = p("omp/workbench.ts");
            let saved = Choice {
                selected: new.clone(),
                superseded: Some(old.clone()),
            };
            assert_eq!(select(Some(&saved), None).unwrap(), Some(new.clone()));
            assert_eq!(select(Some(&saved), Some(&old)).unwrap(), Some(new.clone()));
            assert_eq!(select(Some(&saved), Some(&other)).unwrap(), Some(other));
            fs::write(&new.path, "different").unwrap();
            assert!(select(Some(&saved), None).is_err());
            assert!(select(Some(&saved), Some(&p("bun.exe"))).is_err());
            assert!(select(Some(&saved), Some(&old)).is_err());
        })
    }
    #[test]
    fn repair_recognized_omp_preserves_model_and_custom_jobs() {
        fixture(|dir| {
            let exe = dir.join("omp.exe");
            let tool = dir.join("omp").join("workbench.ts");
            let mut custom = json!({"cwd":dir,"projects":{"p":{"verifier":["v"],"developmentWorker":["d"]}},
                "worker":["custom","--tools","ask"],"verifier":["check"],"ompRouter":[exe,"--model","fixture/a"]});
            let fix = repaired(custom.clone(), dir).unwrap();
            assert_eq!(
                fix["boardWorker"],
                json!([exe, "--model", "fixture/a", "--extension", tool])
            );
            assert_eq!(fix["boardInheritApproval"], true);
            for (key, value) in custom.as_object().unwrap() {
                assert_eq!(fix[key], *value);
            }
            assert!(repaired(fix, dir).is_err());
            custom["ompRouter"] = json!([
                dir.join("bun.exe"),
                dir.join("@oh-my-pi/pi-coding-agent/dist/cli.js")
            ]);
            assert!(repaired(custom.clone(), dir).is_ok());
            for cmd in [
                json!([exe, "--tools", "read"]),
                json!([exe, "--no-tools"]),
                json!([dir.join("bun.exe")]),
                json!(["omp.exe"]),
                json!([]),
            ] {
                custom["ompRouter"] = cmd;
                assert!(repaired(custom.clone(), dir).is_err());
            }
        })
    }
    #[test]
    fn relocate_only_matching_generated_pair() {
        fixture(|dir| {
            let exe = dir.join("omp.exe");
            let old = dir.join("old");
            let initial = json!({"ompRouter":[exe],"worker":[exe,"--tools","ask,workbench_report","--extension",old.join("omp/workbench.ts")],
            "activation":[old.join("omp-workbench-gateway.exe"),"activate"]});
            let fixed = repaired(initial, dir).unwrap();
            assert_eq!(
                fixed["worker"],
                json!([
                    exe,
                    "--tools",
                    "ask,workbench_report",
                    "--extension",
                    dir.join("omp").join("workbench.ts")
                ])
            );
            assert_eq!(
                fixed["activation"][0],
                json!(dir.join("omp-workbench-gateway.exe"))
            );
        })
    }
}
