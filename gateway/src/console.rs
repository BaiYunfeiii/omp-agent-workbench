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
        CREATE_NEW_CONSOLE, CREATE_UNICODE_ENVIRONMENT, CreateProcessW,
        EXTENDED_STARTUPINFO_PRESENT, GetExitCodeProcess, PROCESS_INFORMATION, STARTUPINFOEXW,
        STARTUPINFOW, TerminateProcess, WaitForSingleObject,
    },
};

use crate::windows_job::ConsoleJob;

pub struct ConsoleChild {
    process: OwnedHandle,
    job: Option<ConsoleJob>,
    _terminal: Option<crate::terminal::Registration>,
}

impl ConsoleChild {
    pub fn spawn(
        args: &[String],
        cwd: &Path,
        omit: &[&str],
        settings: &[(&str, &str)],
        console_job: Option<&str>,
        terminal: Option<&str>,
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
        let job = console_job.map(ConsoleJob::create).transpose()?;
        let host = terminal
            .map(crate::terminal::Registration::create)
            .transpose()?;
        let pty = host.as_ref().map(|h| h.handle());
        if pty.is_some() && job.is_none() {
            return Err(io::Error::other("Terminal requires a supervised job"));
        }
        let mut attributes = job.as_ref().map(|job| job.attributes(pty)).transpose()?;
        let mut startup = STARTUPINFOEXW::default();
        let mut flags = CREATE_UNICODE_ENVIRONMENT;
        if pty.is_none() {
            flags |= CREATE_NEW_CONSOLE;
        } else {
            // Null startup handles request the ConPTY streams instead of copying
            // redirected supervisor pipes. Never mutate the Gateway's own handles.
            startup.StartupInfo.dwFlags |=
                windows_sys::Win32::System::Threading::STARTF_USESTDHANDLES;
        }
        if let Some(attributes) = attributes.as_mut() {
            // Membership at creation prevents work before tree supervision.
            startup.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
            startup.lpAttributeList = attributes.as_ptr();
            flags |= EXTENDED_STARTUPINFO_PRESENT;
        } else {
            startup.StartupInfo.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
        }
        let mut process = PROCESS_INFORMATION::default();
        let started = unsafe {
            CreateProcessW(
                executable.as_ptr(),
                line.as_mut_ptr(),
                null(),
                null(),
                0,
                flags,
                environment.as_ptr().cast(),
                cwd.as_ptr(),
                (&startup as *const STARTUPINFOEXW).cast::<STARTUPINFOW>(),
                &mut process,
            )
        };
        if started == 0 {
            return Err(io::Error::last_os_error());
        }
        let _thread = unsafe { OwnedHandle::from_raw_handle(process.hThread) };
        let process = unsafe { OwnedHandle::from_raw_handle(process.hProcess) };
        drop(attributes);
        Ok(Self {
            process,
            job,
            _terminal: host,
        })
    }

    pub fn exited(&self) -> io::Result<bool> {
        if let Some(job) = &self.job {
            if !job.empty()? {
                return Ok(false);
            }
        }
        match unsafe { WaitForSingleObject(self.process.as_raw_handle(), 0) } {
            WAIT_OBJECT_0 => Ok(true),
            WAIT_TIMEOUT => Ok(false),
            _ => Err(io::Error::last_os_error()),
        }
    }

    pub fn exit_code(&self) -> io::Result<u32> {
        if !self.exited()? {
            return Err(io::Error::other("process still running"));
        }
        let mut code = 0;
        if unsafe { GetExitCodeProcess(self.process.as_raw_handle(), &mut code) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(code)
    }

    pub fn terminate(&self) -> io::Result<()> {
        if let Some(job) = &self.job {
            return job.terminate();
        }
        if unsafe { TerminateProcess(self.process.as_raw_handle(), 1) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        os::windows::process::CommandExt,
        process::{Command, Stdio},
    };
    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

    const EXIT_FIXTURE: &str = "OMP_WORKBENCH_TEST_CONSOLE_EXIT";

    #[test]
    #[ignore = "only run in the spawned exit fixture"]
    fn exit_fixture() {
        if let Ok(code) = std::env::var(EXIT_FIXTURE) {
            std::process::exit(code.parse().unwrap());
        }
    }

    #[test]
    fn confirmed_process_exit_can_be_unclean() {
        for (exit, clean) in [("0", true), ("7", false)] {
            let process = Command::new(std::env::current_exe().unwrap())
                .args(["--ignored", "--exact", "console::tests::exit_fixture"])
                .env(EXIT_FIXTURE, exit)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW)
                .spawn()
                .unwrap();
            let child = ConsoleChild {
                process: process.into(),
                job: None,
                _terminal: None,
            };
            assert_eq!(
                unsafe { WaitForSingleObject(child.process.as_raw_handle(), 5_000) },
                WAIT_OBJECT_0
            );
            assert!(child.exited().unwrap());
            assert_eq!(child.exit_code().unwrap() == 0, clean);
        }
    }
}
