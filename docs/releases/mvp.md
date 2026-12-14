# OMP Agent 工作台 MVP 验收

试点使用电子钱包项目背景、本机独立监听器、隔离 OMP 配置和可重放数据。真实平台接入、Windows 整机重启和从 GPUI 一次点击把经典控制台前置，按本人选择安排在本次 MVP 之后。

## 启动与操作

1. 在 Windows MSVC 开发终端构建 Gateway 与 GPUI。按[本机启动](increment-1.md#启动与收件)设置数据库、固定回环地址和分开的控制、来源凭据，从本机监听器或 OMP 原生 TUI 接单。
2. 在未关联的可信手开 OMP 中，用 `/workbench dispatch research <委托>` 只委托方案，或用 `/workbench dispatch implement <委托>` 显式交办实现并测试。范围前加 `hold` 保留委托并暂缓。正常的 `omp` 仍可独立使用。已有原生会话可用 `/workbench new` 新办或用 `/workbench link <工单 ID>` 选入。
3. 受管工作按原项目约定分工作树、集成、转测和复测。可参考[项目运行配置与资源](increment-3.md#项目待验版本和资源)和[独立验证操作](increment-2.md#操作)。
4. 看板保留三列和一单一卡。回复与审批仍在原生 OMP。Windows 默认仅为明确需要本人回复、审批或协调的待办提交通知。普通进度与等待在看板。以 `OMP_WORKBENCH_NOTIFICATIONS=off` 启动 Gateway 可关闭系统通知。

## 证据索引

| 验收 | 当前试点证据 |
| --- | --- |
| N1 原生能力 | 实际主 checkout 和链接 worktree 中，普通与受管 OMP 匹配各自 Skill 正文、Mnemopi 召回和原生工具行为。真实写入审批拒绝及表单超时经过隔离验证。 |
| N2 委托范围 | 同一钱包输入分别走计划、明确实施和暂缓。来源凭据不能提交实施授权，旧版本续办被拒绝。本人续办保持原卡和原范围。 |
| N3 交接 | 实际原生长消息按原话及节点登记。实际 OMP 分叉的未选推测、同目录另一个工单的明确决定都没有混入接手者的原话。新会话在同工单读取已登记的依据和子工作结果。 |
| N4 独立测试判断 | 钱包 AC-06 在真实 Chromium 触达失败扣款、多明细入金、幂等与不同账户占用。缺陷由独立验证发现。用户明确修订会改变当前基线。 |
| N5 项目约定 | 两个实际临时 Git 项目覆盖 worktree、合入 feature、模拟转测与另一个项目本地验证。只有命中原候检项的本机部署证据才会唤醒验证，等资源的同项目写入不阻塞另一个项目。 |
| N6 结果失效与复测 | 旧部署、旧资产、测试中换版、证据缺失与本人改口均有反例。真实浏览器发现缺陷后，修复使用新集成版本，再由独立流程复测交付。重复相同缺陷转为待核对。 |
| N7 并行与限额 | 真实 OMP 在同卡的不同目录并行，并且上限为 1 时主会话让位、同一工作树串行接续、最终独立复验。限额写入持久化，降低时现有会话自然退出。 |
| N8 进程恢复与提醒 | 真 Gateway 在原地址重启后保留已交方案、等待部署、本人待答、落盘后中断四种状态。另验原生交互断线补报、准确复查和提醒去重。实际 Windows Shell 接收了一次验收通知。 |
| N9 接单与定位 | 原生显式选入、本机监听器、去重、停令、迟到回复与错误凭据均实测。真实 GPUI 点击命中同目录的准确 OMP 会话和问题。ConPTY 确认身份后提示手切。 |
| N10 标签与本机资源 | 真实 GPUI 验证中文标签新增、改名、删除、精确筛选及旧事件重投。工作机记录静置、流式、等待及退场的 CPU 与私有提交。长期或更重的负载作为后续测量。 |

- [原生接单、定位与审批](increment-1.md#复验)
- [电子钱包独立验证与复测](increment-2.md#复验)
- [同单并行、工作机资源及四单恢复](increment-3.md#复验)

完成标准采用已确认的隔离本机试点。需要写入真实项目、部署或外发时，由实际委托和对应项目约定授权。

在本次 Windows 构建上通过了 Gateway Rust 32 项、GPUI Rust 5 项和产品黑盒 35 项。产品黑盒包含真实 Chrome 的六项电子钱包用例。另跑真实原生 OMP 的未关联入口、主目录和 worktree、分叉证据、断线补报、同单并行、单名额接力和受管进程树恢复。允许显示一次本机验收通知时，可执行 `python -B tests/windows_notification_smoke.py gateway/target/debug/omp-workbench-gateway.exe --send-interactive`。

## B073 预编译包

2026-12-14，Windows x64，本机 B073 试用构建。Gateway 使用 Rust 1.100.1、静态 CRT，沿用 v0.1.0 的 GPUI 看板。按 [QUICKSTART](QUICKSTART.md) 选择手动或自动模式。旧版脚本路径需要重新生成，原有自定义 JSON Router 仍可用。

- 在含中文和空格的解压路径，用标准 npm 安装的 OMP 19.2.1 和同安装目录内的 Bun 1.4.4，移除 PATH 中的 Bun。配置命令只接收项目、OMP 入口和测试模型 ID。真实 OMP 加载包内扩展，独立监听器同号重投只产生一次调研，项目 Harness 变化后改判澄清。验证同目录双会话建卡、关联、移交、旧版本拒绝、讨论答复和原生 ask。
- GPUI 私有桌面联测点击到正确的 ConPTY 会话、问题和版本，界面提示手动切回。受管控制台曾观察到成功前置，也观察到未能确认的回退。系统不保证每次都能抢到前台。
- 独立联测验证审批占位、停令后退出才派下一单、受管进程树重启不重放、主目录与关联工作树隔离。用原 v0.1.0 Gateway 创建临时数据库，换用 B073 重投相同请求返回原回执。
- 使用隔离的本机模型响应，未调用个人模型。手动 TUI 由夹具直接启动，未验证移除 OMP 自身运行依赖后 npm 包装器能否启动。独立 exe 入口只验证配置生成，未用独立发行版完成真实会话。未复跑早于版本化迁移的旧二进制用例。

复验需要开发测试夹具的 npm 模块。将 $package 设为解压目录的绝对路径，在仓库根目录另开 PowerShell，先从本次进程的 PATH 中移除 Bun，再运行以下命令。测试宿主显式调用夹具运行时。

~~~powershell
$modules = (Resolve-Path .runtime/node_modules).Path
$testHost = Join-Path $modules 'bun/bin/bun.exe'
$gateway = Join-Path $package 'omp-workbench-gateway.exe'
& $testHost tests/omp-integrated.mjs $modules "--package=$package"
& $testHost tests/omp-approval-stop.mjs $modules "--gateway=$gateway"
& $testHost tests/omp-integrated.mjs $modules "--gateway=$gateway" --restart-owned
python tests/commission_e2e.py $gateway
python tests/board_window_smoke.py --gateway $gateway --board (Join-Path $package 'omp-workbench-board.exe') --native
~~~
