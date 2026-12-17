//! Windows-only PTY host. The Worker never shares a console with the viewer.
//! Only the Gateway can create a viewer. No terminal stream crosses HTTP.
use crate::store::{Failure, Result};
use std::{
    collections::HashMap,
    fs::OpenOptions,
    io::{self, Read, Write},
    num::NonZeroU16,
    os::windows::{io::AsRawHandle, process::CommandExt},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex, OnceLock, Weak,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, SyncSender},
    },
    thread,
    time::Duration,
};
use windows_sys::Win32::System::{Console::*, Threading::CREATE_NEW_CONSOLE};
type Registry = Mutex<HashMap<String, Weak<Host>>>;
fn registry() -> &'static Registry {
    static HOSTS: OnceLock<Registry> = OnceLock::new();
    HOSTS.get_or_init(Default::default)
}

pub fn find(run: &str) -> Option<Arc<Host>> {
    registry()
        .lock()
        .ok()?
        .get(run)?
        .upgrade()
        .filter(|host| host.live.load(Ordering::Acquire))
}

struct Viewer {
    generation: u64,
    process: Child,
    notify: SyncSender<()>,
    foreground: Arc<AtomicBool>,
}
impl Drop for Viewer {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

struct State {
    screen: vt100::Parser,
    viewer: Option<Viewer>,
    generation: u64,
    saving: bool,
}
pub struct Host {
    handle: HPCON,
    state: Mutex<State>,
    opening: Mutex<()>,
    input: SyncSender<Vec<u8>>,
    live: AtomicBool,
}
pub struct Registration {
    pub host: Arc<Host>,
    key: String,
}

impl Drop for Registration {
    fn drop(&mut self) {
        registry().lock().unwrap().remove(&self.key);
        self.host.live.store(false, Ordering::Release);
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.state.get_mut().ok().and_then(|s| s.viewer.take());
        // The independent pipe reader continues draining even during close.
        let handle = self.handle;
        thread::spawn(move || unsafe { ClosePseudoConsole(handle) });
    }
}

fn nz(v: u16) -> NonZeroU16 {
    NonZeroU16::new(v).unwrap()
}

impl Registration {
    pub fn create(key: &str) -> io::Result<Self> {
        let (input_read, mut input_write) = io::pipe()?;
        let (mut output_read, output_write) = io::pipe()?;
        let mut handle = 0;
        let hr = unsafe {
            CreatePseudoConsole(
                COORD { X: 110, Y: 34 },
                input_read.as_raw_handle(),
                output_write.as_raw_handle(),
                0,
                &mut handle,
            )
        };
        if hr < 0 {
            return Err(io::Error::other(format!("CreatePseudoConsole: {hr:#x}")));
        }
        drop(input_read);
        drop(output_write);
        let (input, events) = mpsc::sync_channel::<Vec<u8>>(64);
        let host = Arc::new(Host {
            handle,
            live: AtomicBool::new(true),
            input,
            opening: Mutex::new(()),
            state: Mutex::new(State {
                screen: vt100::Parser::new(nz(34), nz(110), 0),
                viewer: None,
                generation: 0,
                saving: false,
            }),
        });
        let weak = Arc::downgrade(&host);
        thread::Builder::new()
            .name("terminal-drain".into())
            .spawn(move || {
                let mut buf = [0; 16384];
                while let Ok(n) = output_read.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    if let Some(host) = weak.upgrade() {
                        let mut state = host.state.lock().unwrap();
                        state.screen.process(&buf[..n]);
                        if let Some(viewer) = &state.viewer {
                            let _ = viewer.notify.try_send(());
                        }
                    }
                }
                if let Some(host) = weak.upgrade() {
                    host.live.store(false, Ordering::Release);
                }
            })?;
        thread::Builder::new()
            .name("terminal-input".into())
            .spawn(move || {
                while let Ok(bytes) = events.recv() {
                    if input_write.write_all(&bytes).is_err() {
                        break;
                    }
                }
            })?;
        registry()
            .lock()
            .unwrap()
            .insert(key.to_owned(), Arc::downgrade(&host));
        Ok(Self {
            host,
            key: key.to_owned(),
        })
    }
    pub fn handle(&self) -> HPCON {
        self.host.handle
    }
}

impl State {
    fn reap(&mut self) {
        if self
            .viewer
            .as_mut()
            .is_some_and(|v| v.process.try_wait().is_ok_and(|code| code.is_some()))
        {
            self.viewer = None;
        }
    }
}
impl Host {
    pub fn detached_generation(&self) -> Option<u64> {
        let mut state = self.state.try_lock().ok()?;
        state.reap();
        state.viewer.is_none().then_some(state.generation)
    }

    pub fn viewing(&self) -> bool {
        // A snapshot is read under the database lock. Never wait on console I/O.
        let Ok(mut state) = self.state.try_lock() else {
            return true;
        };
        state.reap();
        state.viewer.is_some()
    }

    pub fn set_saving(&self, value: bool) -> Result<()> {
        let _launch = if value {
            Some(self.opening.try_lock().map_err(|_| Failure::Conflict)?)
        } else {
            None
        };
        let mut state = self.state.lock().unwrap();
        state.reap();
        if value && (state.viewer.is_some() || state.saving) {
            return Err(Failure::Conflict);
        }
        state.saving = value;
        Ok(())
    }

    pub fn show(self: &Arc<Self>, session: &str) -> Result<bool> {
        let _launch = self.opening.lock().unwrap();
        let mut state = self.state.lock().unwrap();
        state.reap();
        if state.saving || !self.live.load(Ordering::Acquire) {
            return Err(Failure::Conflict);
        }
        if let Some(v) = &state.viewer {
            v.foreground.store(true, Ordering::Release);
            let _ = v.notify.try_send(());
            return Ok(false);
        }
        state.generation += 1;
        let id = state.generation;
        drop(state);
        let label: String = session
            .chars()
            .rev()
            .take(8)
            .filter(char::is_ascii_alphanumeric)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        let mut command = Command::new(std::env::current_exe().map_err(|_| Failure::Conflict)?);
        command
            .arg("terminal-view")
            .arg(label)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NEW_CONSOLE);
        for (key, _) in std::env::vars_os() {
            if key
                .to_string_lossy()
                .to_ascii_uppercase()
                .starts_with("OMP_WORKBENCH_")
            {
                command.env_remove(key);
            }
        }
        let mut child = command.spawn().map_err(|_| Failure::Conflict)?;
        let mut output = child.stdin.take().unwrap();
        let mut input = child.stdout.take().unwrap();
        let (notify, rx) = mpsc::sync_channel(1);
        let foreground = Arc::new(AtomicBool::new(false));
        let (begin, installed) = mpsc::sync_channel::<()>(1);
        // Require a successful console setup before reporting an attachment.
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let weak = Arc::downgrade(self);
        thread::spawn(move || {
            let mut hello = [0; 1];
            if input.read_exact(&mut hello).is_err() || hello != [1] {
                return;
            }
            let _ = ready_tx.send(());
            if installed.recv().is_err() {
                return;
            }
            while let Ok(event) = read_packet(&mut input, 64 * 1024) {
                let Some(host) = weak.upgrade() else { break };
                if host.receive(id, &event).is_err() {
                    break;
                }
            }
        });
        if ready_rx.recv_timeout(Duration::from_secs(3)).is_err() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Failure::Conflict);
        }
        let mut state = self.state.lock().unwrap();
        if !self.live.load(Ordering::Acquire) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Failure::Conflict);
        }
        let _ = notify.try_send(());
        state.viewer = Some(Viewer {
            generation: id,
            process: child,
            notify,
            foreground: foreground.clone(),
        });
        drop(state);
        let _ = begin.send(());
        let weak = Arc::downgrade(self);
        thread::spawn(move || {
            let mut last: Option<vt100::Screen> = None;
            while rx.recv().is_ok() {
                if foreground.swap(false, Ordering::AcqRel) && packet(&mut output, &[]).is_err() {
                    break;
                }
                let screen = {
                    let Some(host) = weak.upgrade() else { break };
                    let state = host.state.lock().unwrap();
                    if state.generation != id {
                        break;
                    }
                    state.screen.screen().clone()
                };
                let data = match &last {
                    Some(prev)
                        if prev.size() == screen.size()
                            && prev.alternate_screen() == screen.alternate_screen() =>
                    {
                        screen.state_diff(prev)
                    }
                    _ => format!("\x1b[0m\x1b[2J\x1b[H{}", screen.state_formatted()),
                };
                if !data.is_empty() && packet(&mut output, data.as_bytes()).is_err() {
                    break;
                }
                last = Some(screen);
                thread::sleep(Duration::from_millis(16));
            }
        });
        Ok(true)
    }
    fn receive(&self, id: u64, event: &[u8]) -> Result<()> {
        let s = self.state.lock().unwrap();
        if s.saving || !s.viewer.as_ref().is_some_and(|v| v.generation == id) {
            return Err(Failure::Conflict);
        }
        match event {
            [b'R', a, b, c, d] => {
                let cols = u16::from_le_bytes([*a, *b]).clamp(10, 400);
                let rows = u16::from_le_bytes([*c, *d]).clamp(3, 160);
                if s.screen.screen().size() != (nz(rows), nz(cols)) {
                    // ConPTY may synchronously emit output during a resize. Keep
                    // the screen unlocked so the drain thread can make progress.
                    drop(s);
                    if unsafe {
                        ResizePseudoConsole(
                            self.handle,
                            COORD {
                                X: cols as i16,
                                Y: rows as i16,
                            },
                        )
                    } < 0
                    {
                        return Err(Failure::Conflict);
                    }
                    let mut s = self.state.lock().unwrap();
                    if !s.viewer.as_ref().is_some_and(|v| v.generation == id) {
                        return Err(Failure::Conflict);
                    }
                    s.screen.set_size(nz(rows), nz(cols));
                    if let Some(v) = &s.viewer {
                        let _ = v.notify.try_send(());
                    }
                }
            }
            [b'I', data @ ..] => {
                let tx = self.input.clone();
                drop(s);
                tx.send(data.to_vec()).map_err(|_| Failure::Conflict)?;
            }
            _ => return Err(Failure::Invalid),
        }
        Ok(())
    }
}

fn packet(out: &mut impl Write, data: &[u8]) -> io::Result<()> {
    out.write_all(&(data.len() as u32).to_le_bytes())?;
    out.write_all(data)?;
    out.flush()
}
fn read_packet(input: &mut impl Read, max: usize) -> io::Result<Vec<u8>> {
    let mut len = [0; 4];
    input.read_exact(&mut len)?;
    let n = u32::from_le_bytes(len) as usize;
    if n > max {
        return Err(io::Error::other("Oversized terminal frame"));
    }
    let mut b = vec![0; n];
    input.read_exact(&mut b)?;
    Ok(b)
}

// A short-lived companion. The only handles crossing the boundary are its own
// redirected stdin/stdout. CONIN$ and CONOUT$ refer to the viewer, not the Worker.
pub fn viewer(label: &std::ffi::OsStr) -> io::Result<()> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SW_RESTORE, SetForegroundWindow, ShowWindowAsync,
    };
    let console = |path: &str| OpenOptions::new().read(true).write(true).open(path);
    let keys = console("CONIN$")?;
    let screen = console("CONOUT$")?;
    let mut sent = io::stdout();
    let mut display = io::stdin();
    let title = format!(
        "OMP · {}   |   Ctrl+] 断开，任务继续\0",
        label.to_string_lossy()
    )
    .encode_utf16()
    .collect::<Vec<_>>();
    unsafe {
        if SetConsoleMode(
            keys.as_raw_handle(),
            ENABLE_VIRTUAL_TERMINAL_INPUT | ENABLE_EXTENDED_FLAGS,
        ) == 0
            || SetConsoleMode(
                screen.as_raw_handle(),
                ENABLE_PROCESSED_OUTPUT
                    | ENABLE_WRAP_AT_EOL_OUTPUT
                    | ENABLE_VIRTUAL_TERMINAL_PROCESSING
                    | DISABLE_NEWLINE_AUTO_RETURN,
            ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        SetConsoleTitleW(title.as_ptr());
    }
    sent.write_all(&[1])?;
    sent.flush()?;
    let output = Arc::new(Mutex::new(sent));
    let input = output.clone();
    thread::spawn(move || {
        let mut buf = [0u16; 4096];
        let mut high = None;
        loop {
            let mut n = 0;
            if unsafe {
                ReadConsoleW(
                    keys.as_raw_handle(),
                    buf.as_mut_ptr().cast(),
                    buf.len() as u32,
                    &mut n,
                    std::ptr::null(),
                )
            } == 0
                || n == 0
            {
                break;
            }
            if n == 1 && buf[0] == 29 {
                break;
            }
            let mut utf16: Vec<u16> = high
                .take()
                .into_iter()
                .chain(buf[..n as usize].iter().copied())
                .collect();
            if utf16.last().is_some_and(|u| (0xd800..=0xdbff).contains(u)) {
                high = utf16.pop();
            }
            let mut event = vec![b'I'];
            event.extend_from_slice(String::from_utf16_lossy(&utf16).as_bytes());
            if packet(&mut *input.lock().unwrap(), &event).is_err() {
                break;
            }
        }
        std::process::exit(0);
    });
    let probe = screen.try_clone()?;
    thread::spawn(move || {
        let mut last = None;
        loop {
            let mut info = CONSOLE_SCREEN_BUFFER_INFO::default();
            if unsafe { GetConsoleScreenBufferInfo(probe.as_raw_handle(), &mut info) } == 0 {
                break;
            }
            let w = info.srWindow;
            let size = (w.Right - w.Left + 1, w.Bottom - w.Top + 1);
            if last != Some(size) {
                let mut msg = vec![b'R'];
                msg.extend_from_slice(&size.0.to_le_bytes());
                msg.extend_from_slice(&size.1.to_le_bytes());
                if packet(&mut *output.lock().unwrap(), &msg).is_err() {
                    break;
                }
                last = Some(size);
            }
            thread::sleep(Duration::from_millis(150));
        }
    });
    while let Ok(frame) = read_packet(&mut display, 8 * 1024 * 1024) {
        if frame.is_empty() {
            unsafe {
                let hwnd = GetConsoleWindow();
                if !hwnd.is_null() {
                    ShowWindowAsync(hwnd, SW_RESTORE);
                    SetForegroundWindow(hwnd);
                }
            }
            continue;
        }
        let data = String::from_utf8_lossy(&frame)
            .encode_utf16()
            .collect::<Vec<_>>();
        let mut rest = &data[..];
        while !rest.is_empty() {
            let mut n = 0;
            if unsafe {
                WriteConsoleW(
                    screen.as_raw_handle(),
                    rest.as_ptr(),
                    rest.len().min(16000) as u32,
                    &mut n,
                    std::ptr::null(),
                )
            } == 0
                || n == 0
            {
                return Err(io::Error::last_os_error());
            }
            rest = &rest[n as usize..];
        }
    }
    Ok(())
}
