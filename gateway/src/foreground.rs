//! Invoked synchronously by the OMP extension after it validates the question.
//! Only the parent process's console is eligible. Never accept a PID or HWND.
use std::time::{Duration, Instant};
use windows_sys::Win32::{
    System::Console::{ATTACH_PARENT_PROCESS, AttachConsole, FreeConsole, GetConsoleWindow},
    UI::WindowsAndMessaging::{
        GetForegroundWindow, IsIconic, IsWindowVisible, SW_RESTORE, SetForegroundWindow,
        ShowWindowAsync,
    },
};

pub fn activate() {
    let result = unsafe {
        FreeConsole();
        if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
            "hidden"
        } else {
            restore()
        }
    };
    println!("{result}");
}

unsafe fn restore() -> &'static str {
    unsafe {
        let handle = GetConsoleWindow();
        if handle.is_null() || IsWindowVisible(handle) == 0 {
            return "hidden";
        }
        if IsIconic(handle) != 0 {
            ShowWindowAsync(handle, SW_RESTORE);
        } else if GetForegroundWindow() != handle {
            SetForegroundWindow(handle);
        }
        let deadline = Instant::now() + Duration::from_millis(240);
        loop {
            if GetConsoleWindow() != handle || IsWindowVisible(handle) == 0 {
                return "hidden";
            }
            if GetForegroundWindow() == handle && IsIconic(handle) == 0 {
                return "attached";
            }
            if Instant::now() >= deadline {
                return "unconfirmed";
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
