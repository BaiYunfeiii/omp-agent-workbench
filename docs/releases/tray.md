# Windows 托盘入口 · B078

2026-12-18 · Windows x64 · v0.1.19 · [启动和升级](board-tasks.md) · [D45](../architecture.md#d45-windows-托盘入口)

双击顶层的 `omp-workbench.exe`。完整的 `app` 文件夹跟它放在一起。入口先向 Windows 注册常驻图标，再启动隐藏的 Gateway。收到预期的本机监听地址后才启动看板。默认端口为 41741。已运行的同端口入口会收到打开看板的请求。

| 操作 | 结果 |
| --- | --- |
| 左键图标或右键「打开看板」 | 显示或恢复看板。看板已关闭时重新启动。若 Gateway 已停止，会先确认是否启动服务。取消则保持停止 |
| 右键点图标 | 前两行分别显示 Gateway 和看板的状态，运行时显示 PID。Gateway 还会显示端口、受管名额和待核对占用。状态约每两秒刷新一次，重新打开菜单可查看最新状态 |
| 关闭或重启看板 | 向本次启动的 GPUI 主窗口发送正常关闭请求，确认退出后才可重启。看板先完成草稿补写，保存失败将取消关闭。此操作不改变 Gateway 状态。Gateway 已停时禁用「重启看板」 |
| 停止或重启 Gateway | 保留看板。运行或结果不明的占用会阻止单独停止。空闲时，Gateway 先关闭预约入口，再完成 HTTP 收尾，重启仍用原地址 |
| 检查更新… | 打开独立更新窗口并检查。已有新版或下载时，菜单文字随进度变化。重复打开会聚焦同一个窗口。每日检查开关在窗口内，默认关闭 |
| 更新小窗 | 「下载新版」后可收起。点击窗内「安装并重启」即确认安装。仅手动检查或下载不会启动已停止的进程。见[更新说明](updates.md) |
| 选择启动配置 / 修复主 Worker | 选择可信 JSON 或修复当前配置。先核对再切换。任务占用时不强停，成功后记住选择。见[修复与记住配置](board-tasks.md#修复与记住配置) |
| 记住当前配置 / 忘记启动配置 | 只改变后续启动选择，不重启当前任务，不删除文件 |
| 退出工作台 | 确认后先请看板保存并正常退出，再停止 Gateway 和本次启动的受管执行。看板拒关或超时时保留后台，不提供强退绕过草稿保护。初次取消也不会停止任何组件 |

v0.1.6 新增「查看占用任务」。受管名额忙时可以从托盘打开看板，筛选运行中或退出状态未知的工单。看板已有未提交操作时，先完成或退出编辑，再用看板「查看占用」。这个入口不会停止任务。

Windows 可能先把新图标放到任务栏的[隐藏图标区域](https://learn.microsoft.com/en-us/windows/win32/shell/notification-area)。资源管理器发出 `TaskbarCreated` 时，入口重新注册图标。原有待答提醒仍由 Gateway 负责，提醒期间可能另有临时通知图标。

## 进程边界

- [托盘](../../gateway/src/bin/tray/mod.rs)在启动子进程之前加入独立的 Windows Job。本次入口退出时，系统回收仍在组内的进程。托盘崩溃或被强制结束也会中断它启动的运行。其他终端的 OMP、独立监听器、其他工作台实例不在组内。
- [管理线程](../../gateway/src/bin/tray/manager.rs)只从安装目录启动组件。通过持有的子进程句柄和实际窗口 PID 核对状态。发现独立 Gateway 时会提示先将其正常退出，不抢占端口。没有按程序名批量结束进程的操作。
- [Gateway 管道](../../gateway/src/supervisor.rs)只在启动器的子进程模式下接收状态、空闲停止和整组退出指令。普通独立 Gateway 仍可按 Ctrl+C 退出。本机 HTTP 端口没有新增进程控制路由。
- 退出会保留 SQLite 中的委托、目录和排队记录。中断不能撤销已经写入的文件或外部操作。重开后请先核对中断工单。默认启动不改变原有的自动派工配置，不注册开机自启。

## 验收记录

- 在正常 Windows 桌面短暂注册、修改、移除、重新注册并移除真实 Shell 图标，单独验证 Shell 接受了调用。未验证用户是否把图标固定在任务栏。
- [隔离桌面测试](../../tests/tray_window_smoke.py)使用临时数据库和随机端口。专用桌面没有 Explorer，只替代 `Shell_NotifyIconW`，向隐藏窗口注入通知区回调。真实 Win32 右键菜单显示两个 PID，真实看板关闭后可重开，能分别重启看板和 Gateway。重启中再次打开菜单、发送任务栏重建消息、取消退出、带一个运行中的模拟 Worker 确认退出均通过。最终测试 Job 活动进程为零。测试不切换当前用户桌面。
- [管道测试](../../tests/tray_gateway_e2e.py)覆盖空闲关闭、拒绝中断运行和待核对占用、整组退出后保留排队任务。未使用个人配置或真实模型。未验证 Windows 注销、Explorer 实际崩溃或特定终端宿主的所有异常情况。

### 从源码复验

在 Windows 上从仓库根目录运行，使用与[原有窗口验证](increment-1.md)相同的 Python 环境。两个 Cargo 项目需共享目标目录，以让入口定位组件。私有桌面测试会自动创建和清理自己的工作目录。

~~~powershell
$env:CARGO_TARGET_DIR = Join-Path $PWD '.runtime\tray-test'
$target = 'x86_64-pc-windows-msvc'
cargo build --locked --release --target $target --manifest-path board/Cargo.toml
cargo build --locked --release --target $target --manifest-path gateway/Cargo.toml --bins
$bin = Join-Path $env:CARGO_TARGET_DIR "$target\release"
$driver = cargo test --locked --release --target $target --manifest-path gateway/Cargo.toml --bin omp-workbench --no-run --message-format=json |
    ForEach-Object { $_ | ConvertFrom-Json } |
    Where-Object { $_.executable } | Select-Object -ExpandProperty executable -First 1
python -B tests/tray_gateway_e2e.py (Join-Path $bin 'omp-workbench-gateway.exe')
python -B tests/tray_window_smoke.py $driver $bin
& $driver --ignored --exact tray::tests::windows_shell_icon
~~~

最后一项会在真实 Windows 通知区短暂显示测试图标。
