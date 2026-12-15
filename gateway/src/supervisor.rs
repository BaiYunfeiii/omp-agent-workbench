//! A tray-launched Gateway speaks only to its parent on inherited anonymous
//! pipes. No credentials, task text, or process-control routes on the HTTP API.
use super::App;
use std::{
    io::{self, BufRead, Write},
    os::windows::io::{FromRawHandle, OwnedHandle},
    ptr::null,
    sync::Arc,
    time::Duration,
};
use windows_sys::Win32::System::Threading::CreateEventW;

// Read-only discovery hint for a separately launched copy of this version.
// The tray never grants management rights on the basis of a marker.
pub fn online_marker(port: u16) -> Option<OwnedHandle> {
    let name: Vec<_> = format!("Local\\OMPWorkbench.Gateway.Ready.{port}\0")
        .encode_utf16()
        .collect();
    let event = unsafe { CreateEventW(null(), 1, 1, name.as_ptr()) };
    if event.is_null() {
        None
    } else {
        Some(unsafe { OwnedHandle::from_raw_handle(event) })
    }
}

pub async fn shutdown(supervised: bool, app: Arc<App>) {
    if !supervised {
        return super::shutdown().await;
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    let server = app.clone();
    std::thread::spawn(move || {
        let mut out = io::stdout();
        for command in io::stdin().lock().lines().map_while(Result::ok) {
            let reply = match command.as_str() {
                "occupied" => {
                    server.db().show_occupied();
                    "ok".into()
                }
                "status" => match server.db().execution_limit() {
                    Ok(l) => format!("status {} {} {}", l.occupied, l.limit, l.uncertain),
                    Err(_) => "error".into(),
                },
                "update-check" | "update-stop" => {
                    let commit = command == "update-stop";
                    let result = server.db().upgrade_gate(commit);
                    match result {
                        Ok("ready") if commit => {
                            let _ = writeln!(out, "stopping");
                            let _ = out.flush();
                            let _ = tx.send(());
                            return;
                        }
                        Ok(reason) => reason.to_string(),
                        Err(_) => "error".into(),
                    }
                }
                "stop" | "exit" => match server.db().begin_tray_shutdown(command == "exit") {
                    Ok(true) => {
                        let _ = writeln!(out, "stopping");
                        let _ = out.flush();
                        let _ = tx.send(());
                        return;
                    }
                    Ok(false) => "busy".into(),
                    Err(_) => "error".into(),
                },
                _ => "error".into(),
            };
            if writeln!(out, "{reply}").and_then(|_| out.flush()).is_err() {
                break;
            }
        }
    });
    if rx.await.is_err() {
        // Loss of a pipe is not a stop command. The parent's job owns the
        // lifetime of all processes, even on an unexpected launcher exit.
        return super::shutdown().await;
    }
    // Existing monitors observe the drain gate and finish their own runs.
    // An unknown run cannot become active again. Never wait on it forever.
    let _ = tokio::time::timeout(Duration::from_secs(4), async {
        loop {
            if app
                .db()
                .execution_limit()
                .is_ok_and(|l| l.occupied == l.uncertain)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(80)).await;
        }
    })
    .await;
}
