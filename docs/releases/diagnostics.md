# 任务失败时怎么排查

2026-12-15 · B084 · Windows x64 · v0.1.5

**先备份再升级。** 等受管任务结束，退出托盘及单独运行的 Gateway，备份数据库。默认文件是 `%LOCALAPPDATA%\OMP-Agent-Workbench\workbench.sqlite`。首次启动会将旧库升级至 V17。回退 v0.1.4 需要原版程序、原配置和升级前的备份。

## 打开会话失败

**v0.1.15 起公开提供。** 直接看弹出的本次错误。需要排查时展开「技术细节」，点「复制诊断信息」带走当前这一条。打开失败不会把已有成果改成执行失败。任务本身出错时，仍可在详情的错误记录里切换。

| 打开错误码 | 下一步 |
| --- | --- |
| `ticket_changed` | 刷新，看工单是否已换轮次，重新选择那一行 |
| `environment_busy`、`integration_busy` | 从 `ownerTicket` 定位占用指定环境的任务。`uncertain` 表示需要先核对占用 |
| `worktree_busy` | 旧版的目录占用记录。v0.1.16 起看板主会话支持[同目录并行](board-tasks.md#同目录并行)。若新开会话仍报这个错误，请核对正在运行的 Gateway 版本 |
| `journal_missing`、`journal_denied`、`journal_io` | 看本次弹窗里的原文件位置和 `osError`，检查移动、删除和读权限 |
| `journal_changed`、`journal_identity` | 无法确认原记录完整或会话身份不符。保留原件，核对是否换过文件或还原过备份 |
| `journal_branch`、`journal_reset` | 当前分支已变化或上下文已清空。先核对分支，避免把后续答复发到另一段对话 |
| `journal_json`、`journal_incomplete`、`journal_writing` | 等文件写完再试。若仍失败，请先备份再检查，有损坏时不要直接改写原件 |
| `question_changed` | 保存后出现其他工作台问题、答复或保存标记，先核对原会话 |
| `exit_unverified`、`pending_tools`、`checkpoint_missing` | 检查上次退出、未完成的工具和保存点，避免重发原委托 |
| `config_changed`、`directory_changed` | 核对原配置和工作目录 |
| `viewer_timeout`、`launch_incomplete` | 检查是否已有对应执行。若有关联启动诊断，可按 `launchDiagnosticId` 继续查日志 |

文件日志以 `diagnosticId` 关联，单独的打开记录使用 `component=session_open`。校验原日志失败时，个人文件路径仅显示在当次本机技术细节中，不进入复制内容、历史或文件日志。已登录本地控制端才可读取。旧版在创建进程前可能只返回 `409 Conflict`，不会留下诊断。不能根据同一张卡的其他失败推断当次原因。

### 核对会话文件变化

**v0.1.19** 支持直接接回在工作台外继续过的 OMP 会话。原记录完整、同一分支并已正常退出时，点「打开会话」即可。自动标题变了也会尝试核对。保存的普通文字问题之后有新消息时，接入成功才将原问题标为过期。若还存在独立验证要求、分支变化、未完工具或无法还原的历史，按当次错误核对。工作台代发任务或旧答复时仍严格比较记录。

点「复制会话 ID」只复制本次对应的完整 ID。「复制诊断信息」不带会话 ID。历史诊断没有保存会话 ID，可从任务详情的会话行复制。

v0.1.17 恢复前会核查正常退出及待处理工具，再比较整份 JSONL 的 SHA-256。仅文件内容发生字节变化就可能触发 `journal_changed`，包括追加空行或标题记录。此时尚未启动这次会话。文件修改时间变化本身不会触发这条错误。以下脚本可用于排查旧版的拦截，不能用它判断活动分支或放行会话。

从 v0.1.17 Release 单独下载 [check_omp_session.py](https://github.com/BaiYunfeiii/omp-agent-workbench/releases/download/v0.1.17/check_omp_session.py)，在出错电脑用启动工作台的同一账户执行。无需重装工作台或安装第三方包。[脚本源码](../../experiments/terminal/check_omp_session.py)默认使用 `OMP_WORKBENCH_DB` 或当前账户的默认库，查最近一次此类错误。先保留现场，不要覆盖日志、补写校验值或重新派工。

```powershell
python -B .\check_omp_session.py
```

- 自定义库可加 `--db "D:\example\workbench.sqlite"`。多次报错可用 `--diagnostic` 指定「技术细节」里的诊断编号。工单版本已变时，可用 `--session 1234abcd` 按会话 ID 末 8 位查当前记录，结果可能与报错时不同。
- 默认只需分享最后一行 JSON。脚本核对文件头的会话身份，比较保存时的摘要，在内存中检查追加记录、换行和 OMP 19.2.1 标题行。可用 `--id-only` 单独显示完整 ID，留作本机使用。脚本以 SQLite 只读模式查询，不联网、不启动 OMP、不修复文件。工作台运行时 SQLite 可能更新临时共享内存的读锁信息。
- `appended` 表示原文件是当前文件的完整前段，`added` 列出后续记录类型和数量。`title_slot_and_append` 表示还原标题行并去除新增尾部后匹配。`not_reconstructed` 表示尚未找到能匹配旧校验值的内容，不能据此判断会话损坏或断定写入来源。

在真实 OMP 生成的临时会话和隔离工作库中模拟末尾空行、标题行更新加追加记录，均能重现报错并识别变化。另用合成记录检查空行、重复退出、追加消息、换行转换、无法还原、身份不符、诊断编号选择和仅输出 ID。只读查询前后会话文件、主库和 WAL 内容不变。未接触实际报错的工作库。

## 图文任务没有启动

- `image_input` 表示主 Worker 未确认能接收图片。确认启动配置指向本包扩展，并让 OMP 使用支持图片输入的模型。
- `image_file` 表示工作台读不到这次任务的本机图片，或无法用当前账户解密。检查原 Windows 账户和本机备份，必要时重新附图。
- 如果模型没有看到图片，且交接阶段没有报错，请检查 OMP 的 `images.blockImages`、模型服务及路由是否忽略图片。工作台日志不记录图片内容。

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
