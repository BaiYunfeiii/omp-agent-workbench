use std::{
    collections::VecDeque,
    io,
    ptr::{null, null_mut},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

use tokio::sync::oneshot;
use windows_sys::{
    Win32::{
        Foundation::HWND,
        UI::{
            Shell::{
                NIF_ICON, NIF_INFO, NIF_REALTIME, NIF_SHOWTIP, NIF_TIP, NIIF_INFO, NIIF_NOSOUND,
                NIIF_RESPECT_QUIET_TIME, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION,
                NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
            },
            WindowsAndMessaging::{
                CreateWindowExW, DestroyWindow, DispatchMessageW, GetMessageW, IDI_APPLICATION,
                KillTimer, LoadIconW, MSG, PostMessageW, SetTimer, WM_APP, WM_TIMER, WS_POPUP,
            },
        },
    },
    w,
};

const WAKE: u32 = WM_APP + 1;
const ICON_ID: u32 = 1;
const ICON_TIMER: usize = 1;
const ICON_LIFETIME: Duration = Duration::from_secs(330);
const ACK_TIMEOUT: Duration = Duration::from_secs(2);
const OFFER_CAPACITY: usize = 8;

struct Content {
    title: [u16; 64],
    body: [u16; 256],
}

struct Offer {
    content: Content,
    completion: oneshot::Sender<io::Result<()>>,
}

#[derive(Default)]
struct Inbox {
    queue: VecDeque<Offer>,
    closed: bool,
}

/// Accepts notification submissions independently of the GPUI window.
/// Success means the Windows Shell accepted the offer, not that the user saw it.
pub struct WindowsNotifier {
    inbox: Arc<Mutex<Inbox>>,
    // HWND is a process-local window identifier and PostMessageW can use it
    // across threads. Only the worker that created it manipulates the window.
    window: usize,
}

impl WindowsNotifier {
    pub fn new() -> io::Result<Self> {
        Self::start(ShellArea::new)
    }

    fn start<B: NotificationArea + 'static>(
        make_area: impl FnOnce(HWND) -> B + Send + 'static,
    ) -> io::Result<Self> {
        let inbox = Arc::new(Mutex::new(Inbox::default()));
        let worker = Arc::clone(&inbox);
        let (initialized, startup) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("workbench-notifications".into())
            .spawn(move || {
                let window = match NotificationWindow::create() {
                    Ok(window) => window,
                    Err(error) => {
                        let _ = initialized.send(Err(error));
                        return;
                    }
                };
                let mut area = make_area(window.0);
                if initialized.send(Ok(window.0 as usize)).is_err() {
                    return;
                }
                let mut message = MSG::default();
                // SAFETY: This thread owns the window and uses a writable MSG.
                while unsafe { GetMessageW(&mut message, window.0, 0, 0) } > 0 {
                    match message.message {
                        WAKE => {
                            let item = {
                                let mut inbox =
                                    worker.lock().expect("notification queue lock poisoned");
                                if inbox.closed {
                                    break;
                                }
                                inbox.queue.pop_front()
                            };
                            if let Some(item) = item.filter(|item| !item.completion.is_closed()) {
                                let result = area.offer(&item.content);
                                let _ = item.completion.send(result);
                            }
                        }
                        WM_TIMER if message.wParam == ICON_TIMER => area.expire(),
                        // SAFETY: The message is initialized by GetMessageW.
                        _ => {
                            unsafe { DispatchMessageW(&message) };
                        }
                    }
                }
            })?;
        let window = startup
            .recv_timeout(ACK_TIMEOUT)
            .map_err(|error| match error {
                mpsc::RecvTimeoutError::Timeout => io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Windows notification window did not initialize",
                ),
                mpsc::RecvTimeoutError::Disconnected => unavailable(),
            })??;
        Ok(Self { inbox, window })
    }

    pub async fn offer(&self, title: &str, body: &str) -> io::Result<()> {
        let content = Content {
            title: shell_text(title),
            body: shell_text(body),
        };
        if content.title[0] == 0 || content.body[0] == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "notification needs a title and body",
            ));
        }
        let (completion, acknowledged) = oneshot::channel();
        {
            let mut inbox = self.inbox.lock().expect("notification queue lock poisoned");
            if inbox.queue.len() >= OFFER_CAPACITY {
                return Err(io::Error::new(
                    io::ErrorKind::WouldBlock,
                    "Windows notification queue is full",
                ));
            }
            inbox.queue.push_back(Offer {
                content,
                completion,
            });
            // Hold the queue lock until Windows accepts the matching wake, so
            // a rejected wake can never leave an offer behind for another wake.
            if !self.wake() {
                inbox.queue.pop_back();
                return Err(unavailable());
            }
        }
        tokio::time::timeout(ACK_TIMEOUT, acknowledged)
            .await
            .map_err(|_| {
                io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Windows notification offer was not confirmed",
                )
            })?
            .map_err(|_| unavailable())?
    }

    fn wake(&self) -> bool {
        // SAFETY: Windows checks the HWND. The message carries no pointers or data.
        (unsafe { PostMessageW(self.window as HWND, WAKE, 0, 0) }) != 0
    }
}

impl Drop for WindowsNotifier {
    fn drop(&mut self) {
        {
            let mut inbox = self.inbox.lock().expect("notification queue lock poisoned");
            inbox.closed = true;
            inbox.queue.clear();
        }
        self.wake();
    }
}

fn unavailable() -> io::Error {
    io::Error::new(
        io::ErrorKind::BrokenPipe,
        "Windows notification worker is unavailable",
    )
}

fn shell_text<const N: usize>(value: &str) -> [u16; N] {
    let mut result = [0; N];
    let mut offset = 0;
    for ch in value.trim().chars().filter(|ch| !ch.is_control()) {
        let len = ch.len_utf16();
        if offset + len >= N {
            break;
        }
        ch.encode_utf16(&mut result[offset..offset + len]);
        offset += len;
    }
    result
}

struct NotificationWindow(HWND);

impl NotificationWindow {
    fn create() -> io::Result<Self> {
        // SAFETY: STATIC is a predefined system class. No WS_VISIBLE flag is
        // set, and the thread owns this hidden top-level window until drop.
        let window = unsafe {
            CreateWindowExW(
                0,
                w!("STATIC"),
                w!("OMP 工作台通知"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            )
        };
        if window.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(window))
    }
}

impl Drop for NotificationWindow {
    fn drop(&mut self) {
        // SAFETY: The original creating thread is destroying its window.
        unsafe { DestroyWindow(self.0) };
    }
}

trait NotificationArea {
    fn offer(&mut self, content: &Content) -> io::Result<()>;
    fn expire(&mut self) {}
}

struct ShellArea {
    window: HWND,
    registered: bool,
    last_offer: Option<Instant>,
}

impl ShellArea {
    fn new(window: HWND) -> Self {
        Self {
            window,
            registered: false,
            last_offer: None,
        }
    }

    fn identity(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.window,
            uID: ICON_ID,
            ..NOTIFYICONDATAW::default()
        }
    }

    fn add_icon(&mut self) -> io::Result<()> {
        let mut data = self.identity();
        data.uFlags = NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        data.szTip = shell_text("OMP 工作台");
        // SAFETY: IDI_APPLICATION is a shared system icon that needs no manual destruction.
        data.hIcon = unsafe { LoadIconW(null_mut(), IDI_APPLICATION) };
        if data.hIcon.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: All requested fields are initialized and the window is live on this thread.
        if unsafe { Shell_NotifyIconW(NIM_ADD, &data) } == 0 {
            return Err(io::Error::other(
                "Windows Shell did not register the temporary notification icon",
            ));
        }
        self.registered = true;
        let mut version = self.identity();
        version.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        // SAFETY: The version call uses the same live window and icon identifier.
        if unsafe { Shell_NotifyIconW(NIM_SETVERSION, &version) } == 0 {
            self.cleanup();
            return Err(io::Error::other(
                "Windows Shell did not accept notification icon version 4",
            ));
        }
        Ok(())
    }

    fn send(&self, content: &Content) -> bool {
        let mut data = self.identity();
        data.uFlags = NIF_INFO | NIF_REALTIME;
        data.dwInfoFlags = NIIF_INFO | NIIF_NOSOUND | NIIF_RESPECT_QUIET_TIME;
        data.szInfoTitle = content.title;
        data.szInfo = content.body;
        // SAFETY: The icon is registered and the UTF-16 strings are terminated.
        (unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) }) != 0
    }

    fn submit(&mut self, content: &Content) -> io::Result<()> {
        if !self.registered {
            self.add_icon()?;
        }
        // SAFETY: The live window is owned by this thread. Arm cleanup before
        // submission so there is never an icon without an expiry after success.
        let timer = unsafe {
            SetTimer(
                self.window,
                ICON_TIMER,
                (ICON_LIFETIME + Duration::from_secs(1)).as_millis() as u32,
                None,
            )
        };
        if timer == 0 {
            return Err(io::Error::other(
                "Windows did not create the notification cleanup timer",
            ));
        }
        if !self.send(content) {
            return Err(rejected());
        }
        self.last_offer = Some(Instant::now());
        Ok(())
    }

    fn cleanup(&mut self) {
        // SAFETY: This is called only by the window's owning thread.
        unsafe { KillTimer(self.window, ICON_TIMER) };
        if self.registered {
            unsafe { Shell_NotifyIconW(NIM_DELETE, &self.identity()) };
            self.registered = false;
        }
        self.last_offer = None;
    }
}

impl NotificationArea for ShellArea {
    fn offer(&mut self, content: &Content) -> io::Result<()> {
        let existing = self.registered;
        let mut result = self.submit(content);
        if result.is_err() && existing {
            // Explorer can restart while the Gateway stays alive. Recreate the
            // missing icon only on the next genuine offer.
            self.cleanup();
            result = self.submit(content);
        }
        if result.is_err() {
            self.cleanup();
        }
        result
    }

    fn expire(&mut self) {
        // An already posted timer message can arrive after the interval resets.
        if self
            .last_offer
            .is_some_and(|last| last.elapsed() >= ICON_LIFETIME)
        {
            self.cleanup();
        }
    }
}

impl Drop for ShellArea {
    fn drop(&mut self) {
        self.cleanup();
    }
}

fn rejected() -> io::Error {
    io::Error::other("Windows Shell did not accept the notification offer")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_text_is_terminated_without_splitting_utf16() {
        assert_eq!(
            shell_text::<5>("甲😀乙丙"),
            [0x7532, 0xd83d, 0xde00, 0x4e59, 0]
        );
        assert_eq!(shell_text::<3>("甲😀"), [0x7532, 0, 0]);
        assert_eq!(shell_text::<4>(" A\0B "), [b'A' as u16, b'B' as u16, 0, 0]);
    }

    struct TestArea {
        submitted: mpsc::Sender<([u16; 64], [u16; 256])>,
        stopped: mpsc::Sender<()>,
    }

    impl NotificationArea for TestArea {
        fn offer(&mut self, content: &Content) -> io::Result<()> {
            self.submitted.send((content.title, content.body)).unwrap();
            Ok(())
        }
    }

    impl Drop for TestArea {
        fn drop(&mut self) {
            let _ = self.stopped.send(());
        }
    }

    #[ignore = "requires an interactive Win32 desktop; the adapter never calls the Shell"]
    #[tokio::test]
    async fn private_window_processes_and_closes_without_shell_emissions() {
        let (submitted, observed) = mpsc::channel();
        let (stopped, exited) = mpsc::channel();
        let notifier = WindowsNotifier::start(move |window| {
            // SAFETY: The adapter observes only its own newly created test HWND.
            assert_eq!(
                unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible(window) },
                0
            );
            TestArea { submitted, stopped }
        })
        .unwrap();
        assert_eq!(
            notifier.offer("工作台", "\0").await.unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        notifier.offer("工作台", "有事项需要你处理").await.unwrap();
        assert_eq!(
            observed.try_recv().unwrap(),
            (shell_text("工作台"), shell_text("有事项需要你处理"))
        );
        assert_eq!(observed.try_recv(), Err(mpsc::TryRecvError::Empty));
        drop(notifier);
        exited.recv_timeout(ACK_TIMEOUT).unwrap();
    }
}
