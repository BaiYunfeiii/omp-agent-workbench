# 本人验收、分派记录与 Worker 工具

2026-12-15 · Windows x64 · v0.1.6 · 数据库 V18 · B085–B089

> 下文记录当时版本。v0.1.10 改为在原终端回复、在卡片点「完成」，并升级到 V19。请先看[新版操作与升级说明](terminal-conversations.md)。

**升级前先备份。** 等受管执行结束，退出托盘和单独启动的后台程序。备份启动文件和 `%LOCALAPPDATA%\OMP-Agent-Workbench\workbench.sqlite` 或自己的数据库。首次启动会升级到 V18。回到 v0.1.5 必须使用升级前的备份。请完整解压并使用本包内的程序与 `app/omp/workbench.ts`。自定义配置按[配置步骤](board-tasks.md#配置-omp)核对，已保存的会话请先在原配置下完成接续。

## 卡片上的下一步

- 任务提交成果后，到「待我处理」点「查看成果」。确认后才算完成。需要修改就在右侧填写意见，保留原卡和提交记录。手开任务只记录意见，由本人回原窗口继续。
- 受管主 Worker 在扩展确认空闲时尝试正常退出。只想释放名额可点「结束会话」。成果稳定且会话空闲时，点「验收并退出」即可一起处理。若等待超时或异常退出，先核对结果，不能仅凭进程消失判定已验收。
- 运行中可等空闲后退出或取消这一安排。「中断会话」只针对当前受管执行。「终止任务」表示不继续，保留成果，不计完成。未知进程的名额继续保留，能确认退出后再检查目录改动。手动打开的终端始终由本人控制。同一张卡上有受管进程时，手动会话不能替它提交成果。
- 在卡面直接去回答、去审批、接入终端、打开回复、归档。多个目标仍须先选对问题或会话。已归档及回收站行直接恢复。右侧可编辑标签、要求修改或移入回收站。停止和中断要原位确认。恢复误建卡不会撤销取消执行的决定。
- 卡片「复制」包括标题、状态、完整要求和可用的问题或成果。标题、状态、摘要、问题、要求、理由和成果可以拖选后按 Ctrl+C。手动复制可能带有私人信息，分享前请检查。

## 分派和工具排查

以下为 v0.1.6 的行为。从 v0.1.8 起主会话不再回退，历史记录仍可查看。请按[修复与记住配置](board-tasks.md#修复与记住配置)处理缺少主 Worker 的提示。

「分派记录」按轮次展示当时的要求、Router 实际返回的简短理由、工作台决定及是否已创建 Worker 进程。展开技术细节查看可选操作、范围、有效决定版本和配置。模型没有返回有效建议时可看「查看错误」。没有历史依据时不猜测模型内部判断。单次查看最多 20 轮。

「对照预期」用于生成一条可以带去调整规则的例子。默认只复制结构化事实和本人写的预期，需另行勾选才附带任务正文和理由。不会自动调参或重跑。草稿只在当前看板进程内保存。确认未启动过执行、无遗留占用、工作目录和项目仍匹配的看板新任务，可以在「检查配置」中明确确认使用当前配置重新分派。旧会话、已运行任务和权限变更要先核实，不能直接重投。

「Worker 工具」显示每个有关联记录的会话所用启动项、工具限制、审批来源、最近采集的 `read / glob / grep / bash`。如果命令通过 `--yolo`、`--auto-approve` 或 `--approval-mode yolo` 指定免审，先核对权限。新建的看板主 Worker 如果显示回退到 `worker`，请检查生成配置是否有 `boardWorker`，并核对托盘实际读取的启动文件。会话没有上报时只能显示未知。即使工具已加载，权限、审批或运行环境仍可能影响调用。

**数据边界。** 升级保留原卡、归档与回收站位置。旧交付记录不补造本人验收。旧分派和工具清单无法恢复。为了按轮次回看，本机 SQLite 库保留要求、理由、成果与反馈。接口只允许本人控制凭据查阅；运行令牌只可向自己的会话报告对应能力。默认排查复制与文件日志不含原始请求。配置与数据库请留在本机。

## 复验

| 证据 | 覆盖 |
| --- | --- |
| [本人验收联测](../../tests/owner_review_e2e.py) | 直接提交、本人权限、退回后再提交、旧版本拒绝、重放、退出后待验收、超时后迟到退出、异常中断、配置切换、分派改判、V17 归档迁移及回退保护 |
| [验证联测](../../tests/verification_e2e.py) | 实施、修复和独立验证后仍需本人验收 |
| [原生看板](../../tests/owner_window_smoke.py) | 隔离桌面拖选、打开分派和工具页、退回意见编辑、等待受管测试进程实际退出后验收。使用合成任务和示例显示数据 |
| [OMP 联测](../../tests/omp-integrated.mjs) | OMP 19.2.1 与本机模拟模型验证新办与接续的实际工具、受限配置对照、提交成果、自动退出、名额释放和本人验收 |
| [卡片](../../tests/card_window_smoke.py)、[终端](../../tests/terminal_window_smoke.py)、[看板](../../tests/board_window_smoke.py)、[托盘](../../tests/tray_gateway_e2e.py) | 归档和恢复、保存和回复、重连、标签、并发及占用提示。托盘的查看占用验证了内部信号，未自动点击真实系统托盘 |

复跑时 `$app` 指向新包的 `app` 目录，`$previous` 指向 v0.1.5 的 Gateway。原生窗口测试使用仓库已有的 Windows 测试环境。OMP 联测需本机隔离测试依赖，PATH 中不含独立 Bun。

~~~powershell
$gateway = Join-Path $app 'omp-workbench-gateway.exe'
python -B tests/owner_review_e2e.py $gateway $previous
python -B tests/owner_window_smoke.py $app
python -B tests/verification_e2e.py $gateway
$modules = (Resolve-Path .runtime/node_modules).Path
$hostExe = Join-Path $modules 'bun/bin/bun.exe'
$package = Split-Path -Parent $app
& $hostExe tests/omp-integrated.mjs $modules "--package=$package" --board-delivery
& $hostExe tests/omp-integrated.mjs $modules "--package=$package" --board-legacy-tools
& $hostExe tests/omp-integrated.mjs $modules "--package=$package" --board-submit
~~~

测试没有替换个人工作台、调用线上模型或改写系统剪贴板。选择和复制文本的生成经过验证，未读取系统剪贴板回验粘贴。旧扩展、自定义 Worker 或无法确认身份的进程可能需要本人接入原终端处理，不能保证自动退出。
