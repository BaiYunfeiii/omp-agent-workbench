//! The supervisor stays alive while the replacement checks its own window,
//! opens the database and prepares the two new processes. Job ownership is
//! transferred, not broken away or weakened. No detached command shell.
use super::{
    super::{
        package::Package,
        upgrade::{self, Transaction},
    },
    *,
};
use crate::updates::ensure;
use std::os::windows::io::AsRawHandle;
use windows_sys::Win32::{
    Foundation::{DUPLICATE_SAME_ACCESS, DuplicateHandle},
    System::{JobObjects::IsProcessInJob, Threading::GetCurrentProcess},
};

pub(in crate::tray) fn inherited() -> io::Result<Option<(usize, usize)>> {
    #[cfg(test)]
    let handover = std::env::var_os("OMP_TEST_RECEIVE_NEW_TRAY").is_some();
    #[cfg(not(test))]
    let handover =
        std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--update-handover"));
    if !handover {
        return Ok(None);
    }
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    let fields = line
        .split_whitespace()
        .map(|p| p.parse::<usize>().unwrap_or_default())
        .collect::<Vec<_>>();
    let mut member = 0;
    if fields.len() != 2
        || fields.contains(&0)
        || fields.contains(&usize::MAX)
        || unsafe { IsProcessInJob(GetCurrentProcess(), fields[0] as _, &mut member) } == 0
        || member == 0
    {
        return Err(io::Error::other("无效的升级交接。"));
    }
    // Both handles, including the instance mutex, live until this process exits.
    Ok(Some((fields[0], fields[1])))
}

fn transfer(process: &Child, handle: usize) -> Outcome<usize> {
    let mut remote = std::ptr::null_mut();
    let ok = unsafe {
        DuplicateHandle(
            GetCurrentProcess(),
            handle as _,
            process.as_raw_handle(),
            &mut remote,
            0,
            0,
            DUPLICATE_SAME_ACCESS,
        )
    };
    ensure(ok != 0, "无法移交托盘管理权。")?;
    Ok(remote as usize)
}

impl Manager {
    pub(super) fn idle(&mut self, stop: bool) -> Outcome<()> {
        let g = self
            .gateway
            .as_mut()
            .ok_or("请先用当前托盘启动 Gateway，再安装已下载的更新。")?;
        let status = g.request(if stop { "update-stop" } else { "update-check" })?;
        if status != if stop { "stopping" } else { "ready" } {
            return Err(upgrade::explain(&status).into());
        }
        if stop {
            ensure(
                wait_exit(&mut g.process, Duration::from_secs(10)),
                "后台未正常退出，操作已取消。",
            )?;
            ensure(
                g.process
                    .try_wait()
                    .is_ok_and(|s| s.is_some_and(|s| s.success())),
                "后台异常退出，操作已取消。",
            )?;
            self.reap();
        }
        Ok(())
    }
    pub(super) fn upgrade(&mut self, package: Package) -> Outcome<()> {
        self.reap();
        self.idle(false)?;
        let root = self.root.parent().ok_or("无法确认安装目录。")?.to_owned();
        ensure(self.root == root.join("app"), "只能升级完整安装包。")?;
        let mut tx =
            Transaction::prepare(&root, &self.local, package, self.profiles.checked_path()?)?;
        let opened = self.board.is_some();
        let result = (|| {
            self.close_board()?;
            ensure(self.window().is_none(), "仍有独立看板正在运行。")?;
            self.idle(true)?;
            tx.backup_and_probe()?;
            tx.swap()?;
            self.pass_control(&root, &mut tx)
        })();
        if let Err(error) = result {
            let msg = tx.rollback(error);
            if !upgrade::marker(&root).exists() {
                let recovered = if opened {
                    self.open()
                } else {
                    self.start_gateway().map(|_| ())
                };
                if recovered.is_err() {
                    return Err(format!("{msg}\n请先核对进程，再打开原版工作台。"));
                }
            }
            return Err(msg);
        }
        Ok(())
    }

    fn pass_control(&self, root: &Path, tx: &mut Transaction) -> Outcome<()> {
        let mut next = Command::new(root.join("omp-workbench.exe"));
        #[cfg(test)]
        next.args([
            "--ignored",
            "--exact",
            "tray::tests::private_desktop",
            "--nocapture",
        ])
        .env("OMP_TEST_RECEIVE_NEW_TRAY", "1");
        #[cfg(not(test))]
        next.arg("--update-handover");
        self.profiles.bind(&mut next);
        next.current_dir(root)
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = next.spawn().map_err(|_| "无法启动新版托盘。")?;
        let mut input = child.stdin.take().ok_or("升级通道不可用。")?;
        let reader = child.stdout.take().ok_or("升级通道不可用。")?;
        let (send, recv) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(reader).lines().map_while(Result::ok) {
                #[cfg(test)]
                if !matches!(line.as_str(), "prepared" | "activated") {
                    continue;
                }
                if send.send(line).is_err() {
                    break;
                }
            }
        });
        let prepare = (|| -> Outcome<()> {
            let job = transfer(&child, self.guards.0)?;
            let lease = transfer(&child, self.guards.1)?;
            writeln!(input, "{job} {lease}").map_err(|_| "新版托盘启动失败。")?;
            ensure(
                recv.recv_timeout(Duration::from_secs(30)).as_deref() == Ok("prepared"),
                "新版工作台未能就绪。",
            )?;
            ensure(
                child.try_wait().is_ok_and(|s| s.is_none()),
                "新版托盘已退出。",
            )?;
            tx.commit()?;
            Ok(())
        })();
        if let Err(reason) = prepare {
            drop(input);
            if !wait_exit(&mut child, Duration::from_secs(12)) {
                // Never overwrite data while a boot process might still hold it.
                tx.quarantine();
                return Err("新版启动结果未知，请保留现场并检查备份。".into());
            }
            return Err(reason);
        }
        // From here on, no automatic rollback: the new Gateway may accept writes.
        if writeln!(input, "activate").is_err()
            || recv.recv_timeout(Duration::from_secs(35)).as_deref() != Ok("activated")
        {
            super::super::report(&format!(
                "升级已切换，但未确认重启成功。请检查工作台后手动打开。备份目录：{}",
                tx.backup().display()
            ));
        }
        Ok(())
    }

    pub(in crate::tray) fn prepare_replacement(&mut self) -> Outcome<()> {
        let result = (|| -> Outcome<()> {
            self.gateway = Some(
                Gateway::spawn(self.command("omp-workbench-gateway.exe"), self.port, true)
                    .map_err(|_| "无法启动新版后台。")?,
            );
            let address = self
                .gateway
                .as_mut()
                .unwrap()
                .ready(self.port, Duration::from_secs(14))?;
            self.port = address.port();
            self.launch_board(address)?;
            let until = Instant::now() + Duration::from_secs(9);
            loop {
                if self.window().is_some() {
                    break;
                }
                if Instant::now() >= until
                    || self
                        .board
                        .as_mut()
                        .is_none_or(|c| c.try_wait().ok().flatten().is_some())
                {
                    return Err("新版看板无法启动。".into());
                }
                thread::sleep(Duration::from_millis(75));
            }
            let g = self.gateway.as_mut().ok_or("后台未启动。")?;
            ensure(
                g.process.try_wait().is_ok_and(|s| s.is_none()),
                "新版后台已退出。",
            )?;
            #[cfg(test)]
            if std::env::var("OMP_TEST_FIXTURE_UPDATE").as_deref() == Ok("rollback") {
                return Err("Injected failure before activation".into());
            }
            println!("prepared");
            io::stdout().flush().map_err(|_| "无法通知旧托盘。")?;
            let mut line = String::new();
            io::stdin().read_line(&mut line).map_err(|_| "交接中断。")?;
            ensure(line.trim() == "activate", "未完成升级确认。")?;
            ensure(
                g.request("activate")? == "activated",
                "未确认后台恢复服务。",
            )?;
            println!("activated");
            let _ = io::stdout().flush();
            Ok(())
        })();
        if result.is_err() {
            let _ = self.close_board();
            if let Some(g) = self.gateway.take() {
                drop(g.commands);
                let mut child = g.process;
                let _ = wait_exit(&mut child, Duration::from_secs(6));
            }
        }
        result
    }
}
