//! The hidden top-level window owns the notification icon. Only the Shell and
//! menu live on this thread; process waits and pipe I/O run in manager.rs.
mod manager;
mod package;
mod releases;
#[cfg(test)]
mod tests;
mod update_window;
mod upgrade;

use manager::{Action, Manager, Update, View};
use std::{
    env, io,
    mem::size_of,
    os::windows::io::{AsRawHandle, FromRawHandle, IntoRawHandle, OwnedHandle},
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicU32, Ordering},
        mpsc,
    },
    thread,
};
use windows_sys::Win32::{
    Foundation::{
        ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, POINT, SetLastError, WPARAM,
    },
    System::{
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject,
        },
        LibraryLoader::GetModuleHandleW,
        Threading::{CreateMutexW, GetCurrentProcess},
    },
    UI::{
        Shell::{
            NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
            NIM_SETVERSION, NIN_SELECT, NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
        },
        WindowsAndMessaging::*,
    },
};

const CALLBACK: u32 = WM_APP + 30;
const CHANGED: u32 = WM_APP + 31;
const RECREATE: u32 = WM_APP + 32;
const OPEN: u32 = WM_APP + 33;
const MENU: u32 = WM_APP + 34;
const EXIT: u32 = WM_APP + 35;
const TIMER: usize = 47;
const UPDATE_TIMER: usize = 48;
const ICON_ID: u32 = 7;
static EXPLORER: AtomicU32 = AtomicU32::new(0);
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

fn message(owner: HWND, body: &str, flags: u32) -> i32 {
    unsafe {
        MessageBoxW(
            owner,
            wide(body).as_ptr(),
            wide("OMP 工作台").as_ptr(),
            flags,
        )
    }
}
pub fn report(error: &str) {
    message(null_mut(), error, MB_ICONERROR | MB_OK);
}
fn confirm(owner: HWND, body: &str) -> bool {
    message(owner, body, MB_ICONWARNING | MB_YESNO | MB_DEFBUTTON2) == IDYES
}

// Children inherit membership from this launcher before executing their first
// instruction. No PID scan, name-based termination, or handle inheritance.
fn contain_process_tree() -> io::Result<usize> {
    unsafe {
        let raw = CreateJobObjectW(null(), null());
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = OwnedHandle::from_raw_handle(raw);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        ) == 0
            || AssignProcessToJobObject(job.as_raw_handle(), GetCurrentProcess()) == 0
        {
            return Err(io::Error::last_os_error());
        }
        // Lifetime is exactly this process. Closing this last handle early
        // would kill the tray itself before it removes its icon.
        Ok(job.into_raw_handle() as usize)
    }
}

unsafe extern "system" fn procedure(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // Dispatch to the outer loop; TrackPopupMenu and MessageBox both pump
    // nested messages and must never reenter the manager.
    let forward = match msg {
        CALLBACK => match l as u32 & 0xffff {
            WM_CONTEXTMENU => MENU,
            select if select == NIN_SELECT || select == NIN_SELECT + 1 => OPEN,
            _ => return 0,
        },
        WM_CLOSE => EXIT,
        msg if msg != 0 && msg == EXPLORER.load(Ordering::Relaxed) => RECREATE,
        _ => return unsafe { DefWindowProcW(window, msg, w, l) },
    };
    unsafe {
        PostMessageW(window, forward, w, l);
    }
    0
}

struct Window(HWND);
impl Window {
    fn new(name: &[u16]) -> io::Result<Self> {
        unsafe {
            let instance = GetModuleHandleW(null());
            let class = WNDCLASSW {
                lpfnWndProc: Some(procedure),
                hInstance: instance,
                lpszClassName: name.as_ptr(),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                return Err(io::Error::last_os_error());
            }
            let created = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
            if created == 0 {
                return Err(io::Error::last_os_error());
            }
            EXPLORER.store(created, Ordering::Relaxed);
            // TaskbarCreated is broadcast only to top-level windows.
            let window = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                name.as_ptr(),
                wide("OMP 工作台托盘").as_ptr(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                instance,
                null(),
            );
            if window.is_null() {
                return Err(io::Error::last_os_error());
            }
            Ok(Self(window))
        }
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.0);
        }
    }
}

// Same three white bars as the GPUI header. Use a 32-bit icon and a matching
// monochrome mask so the rounded corners also work on older Shell renderers.
fn mark() -> io::Result<HICON> {
    let mut mask = [0xffu8; 128];
    let mut pixels = [0u32; 1024];
    for y in 0usize..32 {
        for x in 0usize..32 {
            let dx = x.abs_diff(x.clamp(8, 23));
            let dy = y.abs_diff(y.clamp(8, 23));
            if dx * dx + dy * dy > 64 {
                continue;
            }
            let bar = [(7, 14), (14, 19), (21, 10)]
                .iter()
                .any(|&(left, h)| x >= left && x < left + 4 && y >= 7 && y < 7 + h);
            mask[y * 4 + x / 8] &= !(0x80 >> (x % 8));
            pixels[y * 32 + x] = if bar { 0xffffffff } else { 0xff0a6259 };
        }
    }
    let icon = unsafe {
        CreateIcon(
            GetModuleHandleW(null()),
            32,
            32,
            1,
            32,
            mask.as_ptr(),
            pixels.as_ptr().cast(),
        )
    };
    if icon.is_null() {
        Err(io::Error::last_os_error())
    } else {
        Ok(icon)
    }
}

type Notify = fn(u32, &NOTIFYICONDATAW) -> bool;
fn notify(op: u32, data: &NOTIFYICONDATAW) -> bool {
    unsafe { Shell_NotifyIconW(op, data) != 0 }
}
struct TrayIcon {
    window: HWND,
    icon: HICON,
    registered: bool,
    notify: Notify,
}
impl TrayIcon {
    fn identity(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.window,
            uID: ICON_ID,
            ..Default::default()
        }
    }
    fn refresh(&mut self, tip: &str) -> bool {
        let mut data = self.identity();
        data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        data.uCallbackMessage = CALLBACK;
        data.hIcon = self.icon;
        let mut buf = [0; 128];
        for (slot, unit) in buf[..127].iter_mut().zip(tip.encode_utf16()) {
            *slot = unit;
        }
        data.szTip = buf;
        {
            if self.registered && (self.notify)(NIM_MODIFY, &data) {
                return true;
            }
            self.remove();
            if !(self.notify)(NIM_ADD, &data) {
                return false;
            }
            self.registered = true;
            let mut version = self.identity();
            version.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            if !(self.notify)(NIM_SETVERSION, &version) {
                self.remove();
                return false;
            }
        }
        true
    }
    fn remove(&mut self) {
        if self.registered {
            (self.notify)(NIM_DELETE, &self.identity());
            self.registered = false
        }
    }
}
impl Drop for TrayIcon {
    fn drop(&mut self) {
        self.remove();
        unsafe {
            KillTimer(self.window, TIMER);
            DestroyIcon(self.icon);
        }
    }
}

struct Menu(HMENU);
impl Drop for Menu {
    fn drop(&mut self) {
        unsafe {
            DestroyMenu(self.0);
        }
    }
}
impl Menu {
    #[cfg(test)]
    fn new(view: &View, pending: Option<Action>) -> io::Result<Self> {
        Self::build(view, pending, None)
    }
    fn build(
        view: &View,
        pending: Option<Action>,
        versions: Option<&releases::Releases>,
    ) -> io::Result<Self> {
        let raw = unsafe { CreatePopupMenu() };
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        let menu = Self(raw);
        let add = |label: &str, op: Option<Action>, enabled: bool| -> io::Result<()> {
            let enabled = enabled
                && (pending.is_none()
                    || (op == Some(Action::Exit)
                        && !matches!(pending, Some(Action::Exit | Action::Install))));
            let flags = if label.is_empty() {
                MF_SEPARATOR
            } else if enabled {
                MF_STRING
            } else {
                MF_STRING | MF_GRAYED
            };
            let result = unsafe {
                AppendMenuW(
                    raw,
                    flags,
                    op.map_or(0, |v| v as usize),
                    wide(label).as_ptr(),
                )
            };
            if result == 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        };
        add(&view.gateway, None, false)?;
        add(&view.board, None, false)?;
        if pending == Some(Action::Install) {
            add("正在安装，完成后自动重启", None, false)?;
        }
        add("", None, false)?;
        add(
            if view.gateway_owned {
                "打开看板"
            } else {
                "启动 Gateway 并打开看板"
            },
            Some(Action::Open),
            !view.external_gateway,
        )?;
        add(
            "重启看板",
            Some(Action::RestartBoard),
            view.board_owned && view.gateway_owned,
        )?;
        add("关闭看板", Some(Action::CloseBoard), view.board_owned)?;
        add("", None, false)?;
        if view.gateway_owned {
            let idle = view.occupied.is_none_or(|n| n == 0);
            add("重启 Gateway", Some(Action::RestartGateway), idle)?;
            add("停止 Gateway", Some(Action::StopGateway), idle)?;
            if !idle {
                add("查看占用任务", Some(Action::Occupied), true)?;
            }
        } else {
            add(
                "启动 Gateway",
                Some(Action::StartGateway),
                !view.external_gateway,
            )?;
        }
        add("", None, false)?;
        if view.missing {
            add(
                "修复主 Worker 并记住",
                Some(Action::Repair),
                !view.external_gateway,
            )?;
        }
        add(
            "选择启动配置…",
            Some(Action::Choose),
            !view.external_gateway,
        )?;
        if view.launch {
            add("记住当前配置", Some(Action::Remember), view.gateway_owned)?;
        }
        if view.saved {
            add("忘记启动配置", Some(Action::Forget), true)?;
        }
        if let Some(versions) = versions {
            versions.items(&add)?;
        }
        add("", None, false)?;
        add("退出工作台", Some(Action::Exit), true)?;
        Ok(menu)
    }
    fn choose(&self, window: HWND, location: WPARAM) -> Option<Action> {
        let mut p = POINT {
            x: location as i16 as i32,
            y: (location >> 16) as i16 as i32,
        };
        let id = unsafe {
            if p.x == -1 && p.y == -1 && GetCursorPos(&mut p) == 0 {
                return None;
            }
            SetForegroundWindow(window);
            let id = TrackPopupMenu(
                self.0,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_RIGHTALIGN,
                p.x,
                p.y,
                0,
                window,
                null(),
            );
            PostMessageW(window, WM_NULL, 0, 0);
            id
        };
        [
            Action::Open,
            Action::RestartBoard,
            Action::CloseBoard,
            Action::StartGateway,
            Action::StopGateway,
            Action::RestartGateway,
            Action::Exit,
            Action::Occupied,
            Action::Check,
            Action::Choose,
            Action::Repair,
            Action::Remember,
            Action::Forget,
        ]
        .into_iter()
        .find(|a| *a as i32 == id)
    }
}

fn acquire(port: u16, class: &[u16]) -> io::Result<Option<OwnedHandle>> {
    let name = wide(&format!("Local\\OMPWorkbench.Tray.{port}"));
    let (mutex, code) = unsafe {
        SetLastError(0);
        let handle = CreateMutexW(null(), 0, name.as_ptr());
        (handle, GetLastError())
    };
    if mutex.is_null() {
        return Err(io::Error::from_raw_os_error(code as i32));
    }
    let lease = unsafe { OwnedHandle::from_raw_handle(mutex) };
    if code == ERROR_ALREADY_EXISTS {
        // A simultaneous second launch may precede the first window by a few ms.
        for _ in 0..20 {
            let hwnd = unsafe { FindWindowW(class.as_ptr(), null()) };
            if !hwnd.is_null() {
                unsafe {
                    let mut pid = 0;
                    GetWindowThreadProcessId(hwnd, &mut pid);
                    if pid != 0 {
                        AllowSetForegroundWindow(pid);
                    }
                    PostMessageW(hwnd, OPEN, 0, 0);
                }
                break;
            }
            thread::sleep(std::time::Duration::from_millis(50));
        }
        return Ok(None);
    }
    Ok(Some(lease))
}

pub fn run() -> io::Result<()> {
    let root = crate::updates::install_dir().ok_or_else(|| io::Error::other("找不到工作台目录"))?;
    run_with(root, notify)
}
fn run_with(root: std::path::PathBuf, shell: Notify) -> io::Result<()> {
    // Distribution: only the launcher is at the top level. Cargo builds the
    // three binaries as siblings. Never look up either executable on PATH.
    let app = root.join("app");
    let components = if app.is_dir() { app } else { root.clone() };
    let port = env::var("OMP_WORKBENCH_PORT")
        .unwrap_or_else(|_| "41741".into())
        .parse()
        .map_err(|_| io::Error::other("OMP_WORKBENCH_PORT 不是有效端口"))?;
    let class = wide(&format!("OMPWorkbench.Tray.Window.{port}"));
    let inherited = manager::handover::inherited()?;
    let lease = if inherited.is_some() {
        None
    } else {
        let Some(lease) = acquire(port, &class)? else {
            return Ok(());
        };
        if upgrade::marker(&root).exists() {
            let backup = std::fs::read_to_string(upgrade::marker(&root)).unwrap_or_default();
            return Err(io::Error::other(format!(
                "发现未完成的升级，请先核对备份再启动。\n{}",
                backup.chars().take(1024).collect::<String>()
            )));
        }
        Some(lease)
    };
    let window = Window::new(&class)?;
    let hwnd = window.0;
    let mut icon = TrayIcon {
        window: hwnd,
        icon: mark()?,
        registered: false,
        notify: shell,
    };
    let mut tip = "OMP 工作台 · 正在启动".to_string();
    if !icon.refresh(&tip) {
        return Err(io::Error::other(
            "无法在 Windows 通知区域创建工作台图标。请确认资源管理器正在运行。",
        ));
    }
    let guards = match inherited {
        Some(pair) => pair,
        None => (
            contain_process_tree()?,
            lease.as_ref().unwrap().as_raw_handle() as usize,
        ),
    };
    let local = crate::updates::local(&root);
    let mut versions = releases::Releases::new(root, local.clone());
    let mut manager = Manager::new(components, port, guards, local, hwnd as usize);
    if let Err(error) = manager
        .profiles
        .initialize(&manager.root, inherited.is_some())
    {
        if inherited.is_some() {
            return Err(io::Error::other(error));
        }
        manager.profiles.active = None;
        manager.profiles.refresh();
        message(
            hwnd,
            &format!("{error}\n暂时只打开看板，不自动派工。"),
            MB_ICONWARNING | MB_OK,
        );
    }
    if inherited.is_some() {
        manager.prepare_replacement().map_err(io::Error::other)?;
        versions.success(&icon);
    }
    unsafe {
        SetTimer(hwnd, UPDATE_TIMER, 30000, None);
    }
    let (commands, work) = mpsc::channel();
    let (updates, ui) = mpsc::channel();
    let destination = hwnd as usize;
    thread::Builder::new()
        .name("workbench-supervisor".into())
        .spawn(move || {
            manager::manage(manager, work, updates, move || unsafe {
                PostMessageW(destination as HWND, CHANGED, 0, 0);
            })
        })?;
    let mut view = View {
        gateway: "Gateway　正在启动".into(),
        board: "看板　等待 Gateway".into(),
        gateway_owned: false,
        board_owned: false,
        external_gateway: false,
        occupied: None,
        board_pid: None,
        hold: None,
        launch: false,
        saved: false,
        missing: false,
    };
    let mut pending = Some(Action::Open);
    commands
        .send((Action::Open, None))
        .map_err(|_| io::Error::other("无法启动工作台"))?;
    let mut msg = MSG::default();
    loop {
        // Native popup and confirmation loops may consume a wake message.
        // Drain before *every* wait so a completed command is never stranded.
        for update in ui.try_iter() {
            match update {
                Update::State(status) => {
                    view = status;
                    tip = view.tip();
                    if !icon.refresh(&tip) {
                        unsafe {
                            SetTimer(hwnd, TIMER, 2000, None);
                        }
                    }
                }
                Update::Done(completed, result) => {
                    // A confirmed full exit can be queued behind an in-flight
                    // start or restart. That earlier reply is not the exit reply.
                    if pending != Some(completed) {
                        continue;
                    }
                    let exiting = pending.take() == Some(Action::Exit);
                    if let Err(error) = result {
                        if completed == Action::Install {
                            versions.failure(error);
                        } else if exiting {
                            if confirm(
                                hwnd,
                                &format!("{error}\n仍有程序未正常退出。强制结束本次启动的进程？"),
                            ) {
                                return Ok(());
                            }
                        } else {
                            message(hwnd, &error, MB_ICONWARNING | MB_OK);
                        }
                    }
                }
                Update::Exited => return Ok(()),
            }
        }
        if let Some(package) = versions.poll(&icon, &view, pending) {
            commands
                .send((Action::Install, Some(package)))
                .map_err(|_| io::Error::other("工作台控制线程已退出。"))?;
            pending = Some(Action::Install);
        }
        let result = unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) };
        if result < 0 {
            return Err(io::Error::last_os_error());
        }
        if result == 0 {
            return Ok(());
        }
        if versions.handle(&msg) {
            continue;
        }
        let action = match msg.message {
            WM_NULL => versions.input(&icon, &view, pending),
            crate::updates::DRAFT_MSG if msg.hwnd == hwnd => {
                versions.draft(msg.wParam as u32, msg.lParam != 0);
                continue;
            }
            CHANGED => continue,
            WM_TIMER if msg.hwnd == hwnd && msg.wParam == UPDATE_TIMER => {
                if pending.is_none() {
                    versions.automatic(&icon)
                }
                continue;
            }
            crate::updates::UPDATE_MSG if msg.hwnd == hwnd => {
                if pending.is_none() && !versions.locked() {
                    versions.open(&icon, &view, true);
                }
                continue;
            }
            crate::updates::CHOOSE_MSG if msg.hwnd == hwnd => Some(Action::Choose),
            crate::updates::REPAIR_MSG if msg.hwnd == hwnd => Some(Action::Repair),
            crate::updates::REMEMBER_MSG if msg.hwnd == hwnd => Some(Action::Remember),
            RECREATE | WM_TIMER
                if msg.hwnd == hwnd && (msg.message == RECREATE || msg.wParam == TIMER) =>
            {
                if msg.message == RECREATE {
                    icon.remove()
                }
                if icon.refresh(&tip) {
                    unsafe {
                        KillTimer(hwnd, TIMER);
                    }
                } else {
                    unsafe {
                        SetTimer(hwnd, TIMER, 2000, None);
                    }
                }
                continue;
            }
            OPEN => Some(Action::Open),
            EXIT => Some(Action::Exit),
            MENU => match Menu::build(
                &view,
                if versions.locked() {
                    Some(Action::Install)
                } else {
                    pending
                },
                Some(&versions),
            ) {
                Ok(menu) => menu.choose(hwnd, msg.wParam),
                Err(_) => {
                    message(hwnd, "暂时无法打开菜单，请重试。", MB_ICONWARNING | MB_OK);
                    None
                }
            },
            _ => {
                unsafe {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                continue;
            }
        };
        let Some(action) = action else { continue };
        if pending == Some(Action::Install) || versions.locked() {
            continue;
        }
        if pending.is_some() && (action != Action::Exit || pending == Some(Action::Exit)) {
            continue;
        }
        if action == Action::Check {
            versions.open(&icon, &view, false);
            continue;
        }
        let prompt = match action {
            Action::Exit => Some(format!(
                "退出将关闭看板并停止 Gateway。\n{}\n未提交的草稿会丢失，排队工单保留，手开终端不受影响。确定退出？",
                view.occupied
                    .map(|n| format!(
                        "最近一次状态有 {n} 个受管名额被占用，本次启动组内的执行将中断。"
                    ))
                    .unwrap_or_else(|| "受管占用尚未确认，本次启动组内的执行将中断。".into())
            )),
            Action::Open if !view.gateway_owned && !view.external_gateway => Some(
                "Gateway 已停止。重新启动并打开看板可能立即派发排队任务。确定继续？".to_owned(),
            ),
            Action::CloseBoard => {
                Some("关闭看板会丢失未提交的草稿，后台继续运行。确定关闭？".to_owned())
            }
            Action::RestartBoard => {
                Some("将关闭并重新打开看板，未提交的草稿会丢失。确定重启？".to_owned())
            }
            _ => None,
        };
        if prompt.is_some_and(|text| !confirm(hwnd, &text)) {
            continue;
        }
        commands
            .send((action, None))
            .map_err(|_| io::Error::other("工作台管理线程已退出"))?;
        pending = Some(action);
    }
}
