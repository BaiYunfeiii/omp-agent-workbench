# 任务失败时怎么排查

2026-12-15 · B084 · Windows x64 本地预览 · 尚未发布

**先备份再升级。** 等受管任务结束，退出托盘及单独运行的 Gateway，备份数据库。默认文件是 `%LOCALAPPDATA%\OMP-Agent-Workbench\workbench.sqlite`。首次启动会将旧库升级至 V17。回退 v0.1.4 需要原版程序、原配置和升级前的备份。

## 在看板上查

失败卡片或任务详情 → **查看错误**。先看第一行和下面的建议，再看红色的错误行。比如「分派结果缺少 action 字段」说明本次尚未到执行阶段。若显示「执行进程退出，退出码 17」，先检查会话和项目里已有的文件变更。数字本身不能说明账号或网络出了问题。

- 默认显示最近一次失败，通常有 3～5 行相关日志。多次失败时点右上角时间，最多可选最近 20 次。任务状态变化后，可从详情点「历史错误」。
- 展开「技术细节」查看完整编号、组件、耗时和已取得的错误码、行列号等。点「复制诊断信息」只带上当前所选记录，不包含任务标题、正文或其他失败。查看和复制都不会重跑任务。
- 旧任务没有详细记录时，只能显示最后记录的阶段。本次写入未成功时，需点「历史错误」才会显示旧记录。并行执行时这个阶段未必就是出错的进程。旧版丢弃的原始原因无法找回。

## 页面看不到时

Gateway 的本机日志在 `%LOCALAPPDATA%\OMP-Agent-Workbench\logs\workbench.jsonl`。自定义数据库请看库旁的 `logs` 子目录，非默认库名会附加短哈希。最多留四份，每份 5 MiB，最近一份旧日志为 `workbench.1.jsonl`。文件轮换不影响数据库中已保存的失败信息。

用弹窗里的诊断编号搜索。短号便于定位，请用完整编号核对。同一任务的不同执行有不同的编号。如果服务没能启动，按时间看 `component=gateway` 的记录。下面的 PowerShell 只读默认位置最近的 10 条错误。

~~~powershell
$folder = Join-Path $env:LOCALAPPDATA 'OMP-Agent-Workbench\logs'
Get-ChildItem -LiteralPath $folder -Filter 'workbench*.jsonl' -File |
    Select-String -SimpleMatch '"level":"ERROR"' |
    ForEach-Object { $_.Line | ConvertFrom-Json -ErrorAction SilentlyContinue } |
    Sort-Object timeMs -Descending |
    Select-Object -First 10 @{Name='Time';Expression={[DateTimeOffset]::FromUnixTimeMilliseconds($_.timeMs).LocalDateTime}},
        component, event, code, message, diagnosticId
~~~

文件只记固定事件和技术字段，不保存命令行、原始输出、路径、密钥、问答或终端画面。通过管道读取到的常见错误可归为认证、限流、网络等线索。交互式 OMP 异常退出时可能只有退出码。日志写入遇到目录不可写、队列满或进程被强制结束时可能缺行。数据库自己不可写时也无法保证保存状态。详见 [D49](../architecture.md#d49-按任务查看失败记录)。

## 验收证据

- [Gateway 回归](../../tests/run_diagnostics_e2e.py)覆盖启动配置无效、扩展旁缺少 `independent.yml`、启动文件消失、进程退出、超时、无输出、格式和字段错误、输出超限、执行未认领和未交付、主动停止、历史隔离、重启、文件不可写和数据库拒绝写入单条诊断。V16 旧任务可查最后阶段。旧版拒绝打开升级后的库。
- 任务正文、命令参数、返回值和标准错误放入合成标记，对照接口、诊断表和文件。来源凭据或无效凭据不能读诊断。轮换测试用小文件上限实际跨越四份文件。[看板单测](../../board/src/diagnostics.rs)核对切换记录后只生成当次复制文本，未改写系统剪贴板。
- [原生桌面](../../tests/diagnostics_window_smoke.py)在 1366 × 768 的隔离桌面验证卡片、详情、较早记录、重新打开、技术细节、执行中断、旧任务和返回原位置。[子任务](../../tests/same_ticket_work_e2e.py)退出码 7 和[验证进程](../../tests/verification_e2e.py)退出码 23 均保留为独立记录。
- 本机 OMP 与模拟模型完成正常保存和恢复。在独立测试副本中，让扩展认领恢复任务后、确认回复前异常退出。原问题保留，记录为 `resume / reply`，退出码为 0，提示先查看原会话。没有使用个人会话和线上模型，不能据此推断本人旧任务的实际原因。

在仓库根目录复跑时令 `$app` 指向新解压包里的 `app` 目录，`$previous` 指向 v0.1.4 的 Gateway 可执行文件。桌面测试需要仓库的 Windows 窗口测试环境和 Pillow。

~~~powershell
$gateway = Join-Path $app 'omp-workbench-gateway.exe'
python -B tests/run_diagnostics_e2e.py $gateway $previous --timeout
python -B tests/diagnostics_window_smoke.py $app
python -B tests/same_ticket_work_e2e.py $gateway
python -B tests/verification_e2e.py $gateway
~~~
