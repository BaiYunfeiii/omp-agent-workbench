use super::*;
use std::io::Write;

#[test]
fn right_click_menu_contains_both_states_and_the_single_exit() {
    for running in [true, false] {
        let state = View {
            gateway: if running {
                "Gateway　运行中 · PID 20"
            } else {
                "Gateway　已停止"
            }
            .into(),
            board: "看板　已关闭".into(),
            gateway_owned: running,
            board_owned: false,
            external_gateway: false,
            occupied: Some(0),
            board_pid: None,
            hold: None,
            launch: false,
            saved: false,
            missing: false,
        };
        let menu = Menu::new(&state, None).unwrap();
        let mut labels = vec![];
        for i in 0..unsafe { GetMenuItemCount(menu.0) } {
            let mut title = [0; 160];
            let count =
                unsafe { GetMenuStringW(menu.0, i as u32, title.as_mut_ptr(), 160, MF_BYPOSITION) };
            labels.push(String::from_utf16_lossy(&title[..count as usize]));
        }
        assert_eq!(labels[0], state.gateway);
        assert!(labels.iter().any(|s| s
            == if running {
                "打开看板"
            } else {
                "启动 Gateway 并打开看板"
            }));
        let busy = Menu::new(
            &View {
                occupied: Some(1),
                ..state.clone()
            },
            None,
        )
        .unwrap();
        if running {
            assert_ne!(
                unsafe { GetMenuState(busy.0, Action::StopGateway as u32, MF_BYCOMMAND) }
                    & MF_GRAYED,
                0
            );
        }
        let pending = Menu::new(&state, Some(Action::Open)).unwrap();
        assert_ne!(
            unsafe { GetMenuState(pending.0, Action::Open as u32, MF_BYCOMMAND) } & MF_GRAYED,
            0
        );
        assert_eq!(labels[1], state.board);
        assert_eq!(labels.iter().filter(|v| v.contains("退出")).count(), 1);
        assert_eq!(labels.last().unwrap(), "退出工作台");
        assert_eq!(labels.iter().any(|v| v == "停止 Gateway"), running);
        assert_eq!(labels.iter().any(|v| v == "启动 Gateway"), !running);
        let flags = unsafe { GetMenuState(menu.0, Action::CloseBoard as u32, MF_BYCOMMAND) };
        assert_ne!(flags & MF_GRAYED, 0);
    }
}

#[test]
#[ignore = "Briefly register a real Shell icon, then remove it; no processes or configuration"]
fn windows_shell_icon() {
    let class = wide(&format!("OMPWorkbench.IconCheck.{}", std::process::id()));
    let window = Window::new(&class).unwrap();
    let mut icon = TrayIcon {
        window: window.0,
        icon: mark().unwrap(),
        registered: false,
        notify,
    };
    assert!(icon.refresh("OMP 工作台 · 图标检查"));
    assert!(icon.refresh("OMP 工作台 · 检查完成"));
    icon.remove();
    assert!(icon.refresh("OMP 工作台 · 重建检查"));
    assert!(notify(NIM_DELETE, &icon.identity()));
    icon.registered = false;
}

// Private test desktops have no Explorer. Stand in only for Shell_NotifyIcon;
// the actual message loop, popup menu, system processes and job are unchanged.
fn private_notify(op: u32, data: &NOTIFYICONDATAW) -> bool {
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open("events.log")
        .unwrap();
    let tip = data.szTip;
    let n = tip.iter().position(|v| *v == 0).unwrap_or(tip.len());
    let tip = String::from_utf16_lossy(&tip[..n]).replace('\n', " / ");
    writeln!(file, "{op} {tip}").unwrap();
    true
}

#[test]
#[ignore = "Only run via tests/tray_window_smoke.py in a dedicated process and temporary directory"]
fn private_desktop() {
    let binaries = env::var_os("OMP_TRAY_TEST_DIR").expect("isolated test binaries");
    assert!(env::var_os("OMP_WORKBENCH_DB").is_some());
    assert!(env::var_os("OMP_WORKBENCH_TOKEN").is_some());
    run_with(binaries.into(), private_notify).unwrap();
}
