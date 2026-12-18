pub(super) mod handover;
mod profiles;
use super::package::Package;
// All process ownership lives on this worker thread. Never wait on the Shell thread.
use std::{
    ffi::OsString,
    io::{self, BufRead, BufReader, Write},
    net::{Ipv4Addr, SocketAddrV4},
    os::windows::{
        ffi::OsStringExt,
        io::{FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HWND, LPARAM},
    System::Threading::{
        CREATE_NO_WINDOW, OpenEventW, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW, SYNCHRONIZATION_SYNCHRONIZE,
    },
    UI::WindowsAndMessaging::*,
};

type Outcome<T> = Result<T, String>;

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
#[repr(i32)]
pub enum Action {
    Open = 1,
    RestartBoard,
    CloseBoard,
    StartGateway,
    RestartGateway,
    StopGateway,
    Exit,
    Occupied,
    Check,
    Download,
    Release,
    Automatic,
    Install,
    Choose,
    Repair,
    Remember,
    Forget,
    Startup,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    pub gateway: String,
    pub board: String,
    pub gateway_owned: bool,
    pub board_owned: bool,
    pub external_gateway: bool,
    pub occupied: Option<u32>,
    pub board_pid: Option<u32>,
    pub hold: Option<String>,
    pub launch: bool,
    pub saved: bool,
    pub missing: bool,
}

impl View {
    pub fn tip(&self) -> String {
        format!("OMP 工作台\n{}\n{}", self.gateway, self.board)
    }
}

pub enum Update {
    State(View),
    Done(Action, Outcome<()>),
    Exited,
}

struct Gateway {
    process: Child,
    commands: ChildStdin,
    lines: Receiver<String>,
    // This is set only after reading a valid listener address from our child.
    address: Option<SocketAddrV4>,
}

fn parse_address(line: &str, port: u16) -> Option<SocketAddrV4> {
    let address: SocketAddrV4 = line
        .strip_prefix("OMP_WORKBENCH_URL=http://")?
        .parse()
        .ok()?;
    (*address.ip() == Ipv4Addr::LOCALHOST
        && address.port() != 0
        && (port == 0 || address.port() == port))
        .then_some(address)
}

impl Gateway {
    fn spawn(mut command: Command, port: u16, upgrading: bool) -> io::Result<Self> {
        let mut process = command
            .arg(if upgrading {
                "--tray-upgrade"
            } else {
                "--tray-child"
            })
            .env("OMP_WORKBENCH_PORT", port.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let commands = process.stdin.take().expect("piped stdin");
        let out = process.stdout.take().expect("piped stdout");
        let (tx, lines) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            process,
            commands,
            lines,
            address: None,
        })
    }

    fn ready(&mut self, port: u16, timeout: Duration) -> Outcome<SocketAddrV4> {
        if let Some(address) = self.address {
            return Ok(address);
        }
        let greeting = self.lines.recv_timeout(timeout).map_err(|e| match e {
            mpsc::RecvTimeoutError::Timeout => "Gateway 尚未报告就绪，请稍后重试。".to_owned(),
            _ => "Gateway 启动失败。请检查端口和数据库。若配置失效，请在托盘中重新选择启动配置。"
                .to_owned(),
        })?;
        self.address = parse_address(&greeting, port);
        self.address
            .ok_or_else(|| "Gateway 未返回预期的本机地址。".to_owned())
    }

    fn request(&mut self, cmd: &str) -> Outcome<String> {
        let error = "Gateway 未响应，未确认操作结果。";
        writeln!(self.commands, "{cmd}")
            .and_then(|_| self.commands.flush())
            .map_err(|_| error.to_string())?;
        let deadline = Instant::now()
            + Duration::from_millis(match cmd {
                "status" => 500,
                "activate" => 30000,
                _ => 1800,
            });
        loop {
            let line = self
                .lines
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .map_err(|_| error.to_string())?;
            // Late health replies are never acknowledgments for a stop.
            if cmd == "status" || !line.starts_with("status ") {
                return Ok(line);
            }
        }
    }
}

pub(super) fn wait_exit(child: &mut Child, deadline: Duration) -> bool {
    let until = Instant::now() + deadline;
    while Instant::now() < until {
        if matches!(child.try_wait(), Ok(Some(_))) {
            return true;
        }
        thread::sleep(Duration::from_millis(60));
    }
    false
}

fn external_gateway(port: u16) -> bool {
    let name = super::wide(&format!("Local\\OMPWorkbench.Gateway.Ready.{port}"));
    unsafe {
        let event = OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, 0, name.as_ptr());
        if event.is_null() {
            return false;
        }
        CloseHandle(event);
    }
    true
}

// The external scan is only a status hint, never an ownership check.
struct WindowLookup<'a> {
    path: &'a Path,
    owned_pid: Option<u32>,
    found: Option<(HWND, u32)>,
}
unsafe extern "system" fn find_window(hwnd: HWND, param: LPARAM) -> i32 {
    // SAFETY: EnumWindows is synchronous and param is borrowed only during the call.
    let lookup = unsafe { &mut *(param as *mut WindowLookup<'_>) };
    unsafe {
        if IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if lookup.owned_pid.is_some_and(|expected| pid != expected) {
            return 1;
        }
        let mut title = [0u16; 64];
        let len = GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32);
        if len <= 0
            || !title[..len as usize]
                .iter()
                .copied()
                .eq("OMP 工作台".encode_utf16())
        {
            return 1;
        }
        if lookup.owned_pid.is_none() {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return 1;
            }
            let _handle = OwnedHandle::from_raw_handle(h);
            let mut buf = vec![0u16; 32768];
            let mut count = buf.len() as u32;
            if QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut count) == 0 {
                return 1;
            }
            let path = PathBuf::from(OsString::from_wide(&buf[..count as usize]));
            if path != lookup.path {
                return 1;
            }
        }
        lookup.found = Some((hwnd, pid));
    }
    0
}

pub struct Manager {
    guards: (usize, usize),
    pub(super) profiles: profiles::Profiles,
    pub(super) local: String,
    window_id: usize,

    pub(super) root: PathBuf,
    port: u16,
    gateway: Option<Gateway>,
    board: Option<Child>,
    gateway_exit: Option<String>,
    board_exit: Option<String>,
}

impl Manager {
    pub fn new(
        root: PathBuf,
        port: u16,
        guards: (usize, usize),
        local: String,
        window_id: usize,
    ) -> Self {
        Self {
            guards,
            local,
            window_id,
            profiles: profiles::Profiles::new(&root, port),
            root,
            port,
            gateway: None,
            board: None,
            gateway_exit: None,
            board_exit: None,
        }
    }
    fn command(&self, file: &str) -> Command {
        let mut cmd = Command::new(self.root.join(file));
        cmd.current_dir(&self.root)
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if file == "omp-workbench-gateway.exe" {
            self.profiles.bind(&mut cmd);
        }
        for key in [
            "OMP_WORKBENCH_RUN",
            "OMP_WORKBENCH_CLAIM",
            "OMP_WORKBENCH_TICKET",
            "OMP_WORKBENCH_CHILD_ID",
            "OMP_WORKBENCH_PROMPT",
            "OMP_WORKBENCH_SCOPE",
            "OMP_WORKBENCH_LISTENER_TOKEN",
            "OMP_WORKBENCH_EXPECTED_SESSION",
            "OMP_WORKBENCH_EXPECTED_CWD",
            "OMP_WORKBENCH_EXPECTED_STAMP",
        ] {
            cmd.env_remove(key);
        }
        cmd
    }

    fn window(&self) -> Option<(HWND, u32)> {
        let path = self.root.join("omp-workbench-board.exe");
        let mut lookup = WindowLookup {
            path: &path,
            owned_pid: self.board.as_ref().map(Child::id),
            found: None,
        };
        unsafe {
            EnumWindows(
                Some(find_window),
                (&mut lookup as *mut WindowLookup<'_>) as isize,
            );
        }
        lookup.found
    }

    fn reap(&mut self) {
        if let Some(g) = &mut self.gateway
            && let Ok(Some(status)) = g.process.try_wait()
        {
            self.gateway_exit = Some(if status.success() {
                "已停止".to_owned()
            } else {
                format!("异常退出 ({status})")
            });
            self.gateway = None;
        }
        if let Some(child) = &mut self.board
            && let Ok(Some(status)) = child.try_wait()
        {
            self.board_exit = Some(if status.success() {
                "已关闭".to_owned()
            } else {
                format!("异常退出 ({status})")
            });
            self.board = None;
        }
    }

    fn start_gateway(&mut self) -> Outcome<SocketAddrV4> {
        self.ensure_consistent()?;
        if self.gateway.is_none() {
            if external_gateway(self.port) {
                return Err("已有独立启动的 Gateway。请先从原窗口正常退出，再从托盘启动。".into());
            }
            self.gateway = Some(
                Gateway::spawn(self.command("omp-workbench-gateway.exe"), self.port, false)
                    .map_err(|e| format!("无法启动 Gateway，请完整解压工作台。\n{e}"))?,
            );
        }
        let g = self.gateway.as_mut().unwrap();
        let address = g.ready(self.port, Duration::from_secs(12))?;
        self.port = address.port();
        if g.process.try_wait().ok().flatten().is_some() {
            return Err("Gateway 启动后已退出。".into());
        }
        Ok(address)
    }

    fn open(&mut self) -> Outcome<()> {
        // Reopening the launcher restores both components, including an
        // intentionally stopped Gateway while the board is still open.
        let address = self.start_gateway()?;
        if self.board.is_some() {
            if let Some((hwnd, _)) = self.window() {
                unsafe {
                    if IsIconic(hwnd) != 0 {
                        ShowWindowAsync(hwnd, SW_RESTORE);
                    }
                    SetForegroundWindow(hwnd);
                }
            }
            return Ok(());
        }
        self.launch_board(address)
    }

    fn ensure_consistent(&self) -> Outcome<()> {
        if self
            .root
            .parent()
            .is_some_and(|p| super::upgrade::marker(p).exists())
        {
            return Err("安装尚未完成，请先检查升级备份。".into());
        }
        Ok(())
    }
    fn launch_board(&mut self, address: SocketAddrV4) -> Outcome<()> {
        let mut board = self.command("omp-workbench-board.exe");
        board
            .env_remove(crate::updates::SELECTION_ENV)
            .env_remove("OMP_WORKBENCH_CONFIG_HASH");
        if let Some(file) = &self.profiles.file {
            board.env(crate::updates::SELECTION_ENV, file);
        }
        self.board = Some(
            board
                .env(crate::updates::UPDATE_ENV, self.window_id.to_string())
                .env_remove("OMP_WORKBENCH_SOURCE_TOKEN")
                .env_remove("OMP_WORKBENCH_LAUNCH")
                .env_remove("OMP_WORKBENCH_DB")
                .env("OMP_WORKBENCH_URL", format!("http://{address}"))
                .spawn()
                .map_err(|e| format!("无法启动看板，请完整解压工作台。\n{e}"))?,
        );
        Ok(())
    }

    fn close_board(&mut self) -> Outcome<()> {
        if self.board.is_none() {
            return Ok(());
        }
        let until = Instant::now() + Duration::from_secs(3);
        loop {
            self.reap();
            if self.board.is_none() {
                return Ok(());
            }
            if let Some((hwnd, pid)) = self.window() {
                let child = self.board.as_mut().unwrap();
                let mut actual = 0;
                unsafe {
                    GetWindowThreadProcessId(hwnd, &mut actual);
                }
                if actual == pid
                    && pid == child.id()
                    && matches!(child.try_wait(), Ok(None))
                    && unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) } != 0
                    && wait_exit(child, Duration::from_secs(4))
                {
                    self.reap();
                    return Ok(());
                }
                break;
            }
            if Instant::now() >= until {
                break;
            }
            thread::sleep(Duration::from_millis(80));
        }
        Err("看板没有正常退出。请先处理打开的对话框或保存草稿。".into())
    }

    fn stop_gateway(&mut self, all: bool) -> Outcome<()> {
        let Some(g) = &mut self.gateway else {
            return Ok(());
        };
        match g.request(if all { "exit" } else { "stop" })?.as_str() {
            "busy" => {
                return Err("仍有受管执行或结果待核对，未停止 Gateway。请先在看板处理。".into());
            }
            "stopping" => {}
            _ => return Err("未确认 Gateway 可以安全停止。".into()),
        }
        if !wait_exit(&mut g.process, Duration::from_secs(7)) {
            return Err("Gateway 尚未退出，请稍后再试。".into());
        }
        self.reap();
        Ok(())
    }

    pub fn act(&mut self, action: Action) -> Outcome<()> {
        self.reap();
        if matches!(
            action,
            Action::Open
                | Action::StartGateway
                | Action::RestartGateway
                | Action::RestartBoard
                | Action::Occupied
        ) {
            self.ensure_consistent()?;
        }
        match action {
            Action::Choose | Action::Repair | Action::Remember | Action::Forget => {
                self.configure(action)
            }
            Action::Check
            | Action::Release
            | Action::Download
            | Action::Automatic
            | Action::Install => Err("请通过托盘发起更新。".into()),
            Action::Startup => self.open(),
            Action::Open => {
                // Check after reap, not against the possibly stale menu snapshot.
                if self.gateway.is_none() && external_gateway(self.port) {
                    return Err("已有独立启动的 Gateway，请先核对原工作台。".into());
                }
                if self.gateway.is_none()
                    && !super::confirm(
                        self.window_id as _,
                        "打开看板将启动后台，可能立即执行排队任务。确定打开？",
                    )
                {
                    return Ok(());
                }
                self.open()
            }
            Action::Occupied => {
                let gateway = self
                    .gateway
                    .as_mut()
                    .ok_or_else(|| "Gateway 已停止。".to_string())?;
                if gateway.request("occupied")? != "ok" {
                    return Err("无法查看占用，请打开看板。".into());
                }
                self.open()
            }
            Action::CloseBoard => self.close_board(),
            Action::RestartBoard => {
                // Restarting just the UI must never implicitly restart dispatch.
                let address = self
                    .gateway
                    .as_ref()
                    .and_then(|g| g.address)
                    .ok_or_else(|| "请先启动 Gateway。".to_string())?;
                self.close_board()?;
                self.launch_board(address)
            }
            Action::StartGateway => self.start_gateway().map(|_| ()),
            Action::StopGateway => self.stop_gateway(false),
            Action::RestartGateway => {
                self.stop_gateway(false)?;
                self.start_gateway().map(|_| ())
            }
            Action::Exit => {
                // The board can refuse WM_CLOSE if any draft is unsafe.
                self.close_board()?;
                self.stop_gateway(true)
            }
        }
    }

    pub fn view(&mut self) -> View {
        self.reap();
        let external = self.gateway.is_none() && external_gateway(self.port);
        let mut occupied = None;
        let mut hold = None;
        let gateway = if let Some(g) = &mut self.gateway {
            let pid = g.process.id();
            if let Ok(addr) = g.ready(self.port, Duration::ZERO) {
                self.port = addr.port();
                let details = g
                    .request("status")
                    .ok()
                    .and_then(|line| {
                        let mut words = line.split_whitespace();
                        if words.next()? != "status" {
                            return None;
                        }
                        let n = words.next()?.parse::<u32>().ok()?;
                        let max = words.next()?.parse::<u32>().ok()?;
                        let uncertain = words.next()?.parse::<u32>().ok()?;
                        occupied = Some(n);
                        Some(format!(
                            "运行中 · 端口 {} · 受管 {n}/{max}{}",
                            addr.port(),
                            if uncertain > 0 {
                                format!(" · {uncertain} 待核对")
                            } else {
                                String::new()
                            }
                        ))
                    })
                    .unwrap_or_else(|| "未响应".into());
                if occupied == Some(0)
                    && super::releases::WATCH.load(std::sync::atomic::Ordering::Relaxed)
                {
                    hold = Some(
                        g.request("update-check")
                            .unwrap_or_else(|_| "unknown".into()),
                    )
                    .filter(|s| s != "ready");
                }
                format!("{details} · PID {pid}")
            } else {
                format!("等待就绪 · PID {pid}")
            }
        } else if external {
            "独立运行（不接管）".into()
        } else {
            self.gateway_exit.clone().unwrap_or_else(|| "未启动".into())
        };
        let board = if let Some((hwnd, pid)) = self.window() {
            let state = if self.board.is_none() {
                "未启动 · 另有独立窗口"
            } else if unsafe { IsHungAppWindow(hwnd) } != 0 {
                "未响应"
            } else if unsafe { IsIconic(hwnd) } != 0 {
                "已最小化"
            } else {
                "运行中"
            };
            format!("{state} · PID {pid}")
        } else if let Some(child) = &self.board {
            format!("等待窗口 · PID {}", child.id())
        } else {
            self.board_exit.clone().unwrap_or_else(|| "未启动".into())
        };
        View {
            gateway: format!("Gateway　{gateway}"),
            board: format!("看板　{board}"),
            gateway_owned: self.gateway.is_some(),
            board_owned: self.board.is_some(),
            external_gateway: external,
            occupied,
            board_pid: self.board.as_ref().map(Child::id),
            hold,
            launch: self.profiles.active.is_some()
                && !self.profiles.current_saved
                && !self.profiles.missing,
            missing: self.profiles.missing,
            saved: self.profiles.saved,
        }
    }
}

pub fn manage(
    mut manager: Manager,
    commands: Receiver<(Action, Option<Package>)>,
    events: Sender<Update>,
    wake: impl Fn(),
) {
    let mut last = None;
    loop {
        let (action, package) = match commands.recv_timeout(Duration::from_secs(2)) {
            Ok((action, p)) => (Some(action), p),
            Err(mpsc::RecvTimeoutError::Timeout) => (None, None),
            Err(_) => return,
        };
        let result = match (action, package) {
            (Some(Action::Install), Some(p)) => Some(manager.upgrade(p)),
            _ => action.map(|op| manager.act(op)),
        };
        if matches!(action, Some(Action::Exit | Action::Install)) && matches!(result, Some(Ok(())))
        {
            let _ = events.send(Update::Exited);
            wake();
            return;
        }
        let current = manager.view();
        let changed = last.as_ref() != Some(&current);
        if changed {
            last = Some(current.clone());
            if events.send(Update::State(current)).is_err() {
                return;
            }
        }
        if let (Some(op), Some(outcome)) = (action, result)
            && events.send(Update::Done(op, outcome)).is_err()
        {
            return;
        }
        if changed || action.is_some() {
            wake()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ready_requires_an_exact_loopback_port() {
        let valid = "OMP_WORKBENCH_URL=http://127.0.0.1:41741";
        assert!(parse_address(valid, 41741).is_some());
        assert!(parse_address(valid, 0).is_some());
        assert!(parse_address(valid, 41742).is_none());
        for bad in [
            "127.0.0.1:41741",
            "OMP_WORKBENCH_URL=http://127.0.0.1:0",
            "OMP_WORKBENCH_URL=http://10.0.0.2:41741",
            "OMP_WORKBENCH_URL=http://localhost:41741",
        ] {
            assert!(parse_address(bad, 0).is_none());
        }
    }
}
