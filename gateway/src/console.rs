use std::{
    collections::BTreeMap,
    env,
    ffi::OsStr,
    io,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr::null,
};

use windows_sys::Win32::{
    Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::Threading::{
        CREATE_NEW_CONSOLE, CREATE_UNICODE_ENVIRONMENT, CreateProcessW, PROCESS_INFORMATION,
        STARTUPINFOW, TerminateProcess, WaitForSingleObject,
    },
};

pub struct ConsoleChild(OwnedHandle);

impl ConsoleChild {
    pub fn spawn(
        args: &[String],
        cwd: &Path,
        omit: &[&str],
        settings: &[(&str, &str)],
    ) -> io::Result<Self> {
        let executable = wide(OsStr::new(&args[0]));
        let cwd = wide(cwd.as_os_str());
        let mut line = Vec::new();
        for arg in args {
            if !line.is_empty() {
                line.push(u16::from(b' '));
            }
            quote(OsStr::new(arg), &mut line);
        }
        line.push(0);

        let mut entries = BTreeMap::new();
        for (name, value) in env::vars_os() {
            let key = name.to_string_lossy().to_uppercase();
            if !omit.iter().any(|omitted| &key == omitted) {
                entries.insert(key, (name, value));
            }
        }
        for (name, value) in settings {
            entries.insert((*name).into(), ((*name).into(), (*value).into()));
        }
        let mut environment = Vec::new();
        for (name, value) in entries.values() {
            environment.extend(name.encode_wide());
            environment.push(u16::from(b'='));
            environment.extend(wide(value));
        }
        environment.push(0);

        // With a fresh console, Windows must supply the child standard handles.
        // Passing the Gateway's inherited pipes prevents OMP from detecting a TTY.
        let mut startup: STARTUPINFOW = unsafe { std::mem::zeroed() };
        startup.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
        let mut process: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
        let started = unsafe {
            CreateProcessW(
                executable.as_ptr(),
                line.as_mut_ptr(),
                null(),
                null(),
                0,
                CREATE_NEW_CONSOLE | CREATE_UNICODE_ENVIRONMENT,
                environment.as_ptr().cast(),
                cwd.as_ptr(),
                &startup,
                &mut process,
            )
        };
        if started == 0 {
            return Err(io::Error::last_os_error());
        }
        // Successful CreateProcessW transfers ownership of both handles.
        let thread = unsafe { OwnedHandle::from_raw_handle(process.hThread.cast()) };
        drop(thread);
        Ok(Self(unsafe {
            OwnedHandle::from_raw_handle(process.hProcess.cast())
        }))
    }

    pub fn exited(&self) -> io::Result<bool> {
        match unsafe { WaitForSingleObject(self.0.as_raw_handle().cast(), 0) } {
            WAIT_OBJECT_0 => Ok(true),
            WAIT_TIMEOUT => Ok(false),
            _ => Err(io::Error::last_os_error()),
        }
    }

    pub fn terminate(&self) {
        unsafe { TerminateProcess(self.0.as_raw_handle().cast(), 1) };
    }
}

fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain(Some(0)).collect()
}

// Quote every argument, doubling backslashes before a literal quote or the closing quote.
fn quote(arg: &OsStr, line: &mut Vec<u16>) {
    const QUOTE: u16 = b'"' as u16;
    const BACKSLASH: u16 = b'\\' as u16;
    line.push(QUOTE);
    let mut slashes = 0;
    for character in arg.encode_wide() {
        if character == BACKSLASH {
            slashes += 1;
            continue;
        }
        let escapes = if character == QUOTE {
            slashes * 2 + 1
        } else {
            slashes
        };
        line.extend(std::iter::repeat_n(BACKSLASH, escapes));
        line.push(character);
        slashes = 0;
    }
    line.extend(std::iter::repeat_n(BACKSLASH, slashes * 2));
    line.push(QUOTE);
}
