# 增量 3 · 并行与恢复

2026-12-13 · 采用本人选定的电子钱包隔离项目和本机独立监听器。恢复验收包括 Gateway 进程重启和原窗口找回。整机重启及通过 GPUI 一次点击把经典控制台切到活动桌面前台安排在 MVP 之后。

## 项目、待验版本和资源

默认启动配置可直接服务一个工作目录。需要支持多个目标或共享转测资源时，可以在启动 JSON 的 `projects` 下为相应目标设置受信任的 `cwd`、`developmentWorker`、`verifier`，和可选的 `integrationClaim`、`environmentClaim`。本人通过 `projectId` 指定已配置项目，或从原生 OMP 的实际目录委托。Gateway 固定已选目录和启动配置指纹。配置变化时只让对应事项待核对。标签和来源正文不授予新权限。

实施占用实际工作树和已配置的集成目标。独立验证可占用已配置的共享环境。有效独立证据可以释放该次已完成的资源占用。未知结果的资源和进程容量分别处理。可信操作者核对实际效果后，可通过 `POST /v2/tickets/{id}/reconcile-effects` 提交当前工单 `revision` 及核对依据 `evidence`，释放已确认退场运行的未知占用。无冲突工单可以继续。

实施交接可以选择 `waitForDeployment`。本机独立监听器接收 `kind: "deployment"`、工单 ID、集成、环境和部署版本。精确匹配当前待验依据时原卡进入候检。过期或停令后的结果只记录事实。暂停保留到本人恢复，同号重投返回原回执。对需要补充或核对的现有委托，可在可信手开 TUI 使用 `/workbench continue <补充>`。Gateway 校验原工单、原会话实例、工单版本和决定版本，保留原范围并重新交给 Router。在途未知效果仍须核对。

## 复查与通知

实施交接等待部署时，可以通过 `reviewAtMs` 指定一次复查时间。Gateway 只核对该次候检已有的本机证据，复查结果随工单保存。日期到期不转成待答、派工或通知。匹配当时版本的部署证据才解除等待。验收覆盖不同复查日期、重启、过期与重复事件。

Windows 默认提示明确需要本人回复、审批或协调的事项。Gateway 在通知尝试前核对会话、待答版本和停令，归并同一会话的提示。实际通知只显示类别和待办数量。原语句、答复正文及工具参数保存在相应原生会话。Shell 接收一次验收通知已实测，最终展示由 Windows 通知设置控制。设置 `OMP_WORKBENCH_NOTIFICATIONS=off` 后启动 Gateway 可关闭弹出。[Windows 通知区文档](https://learn.microsoft.com/en-us/windows/win32/shell/notification-area)

原生表单或工具审批的结果在连接中断时可由仍在线的原 OMP 会话补报。同一版本、原分支及心跳都匹配时重试。事后同步已完成的工具交互会直接记为关闭状态。原会话切换、拒绝和新版问题不会收到旧结果。显式的业务答复继续在原生 TUI 由本人提交。

## 复验

~~~powershell
python -B tests/project_policy_fixture.py
python -B tests/project_profiles_e2e.py gateway/target/debug/omp-workbench-gateway.exe
python -B tests/deployment_e2e.py gateway/target/debug/omp-workbench-gateway.exe
python -B tests/deployment_review_e2e.py gateway/target/debug/omp-workbench-gateway.exe
python -B tests/same_ticket_work_e2e.py gateway/target/debug/omp-workbench-gateway.exe
python -B tests/same_ticket_window_smoke.py gateway/target/debug/omp-workbench-gateway.exe
python -B tests/mvp_gate.py gateway/target/debug/omp-workbench-gateway.exe
python -B tests/mvp_resource_smoke.py --gateway gateway/target/debug/omp-workbench-gateway.exe
.runtime/node_modules/bun/bin/bun.exe tests/omp-integrated.mjs .runtime/node_modules --native-child
.runtime/node_modules/bun/bin/bun.exe tests/omp-integrated.mjs .runtime/node_modules --native-parallel
.runtime/node_modules/bun/bin/bun.exe tests/omp-offline-result.mjs .runtime/node_modules --gateway=gateway/target/debug/omp-workbench-gateway.exe
~~~

项目 A 在临时 Git 仓库用实际 worktree 和 cherry-pick 集成，模拟维护者把 feature 转测。A 等待时，项目 B 按本地验证约定完成独立验证。同项目另一写入等待确切资源释放。配置变化后原卡没有切换目标，B 可以继续。Git 远端和维护者均为本机夹具，真实平台接入后置。

可信的项目配置可用 `childProfiles` 声明主 Worker 可以协作的其他工作目录。主 Worker 以 `workbench_child` 报告子工作目标和决定版本，也可用同一个工具显式让位。子 Worker 继承原范围，只有自己的结果上报权限。已报告的子结果要等会话正常退场才可用于自动接续。退出异常保留为待核对，并释放已确认退场的进程名额。

真实 OMP 已验两条路径。一条在名额为 1 时传递同工作树的占用，另一条在名额为 2 时让同一工单的两个 OMP 在不同目录同时执行。原工单上自动汇集子任务结果并交给独立验证。Gateway 的进程夹具另验非零退出、同资源等待、停令和迟到报告。真实 GPUI 私有窗口验证父卡一直只有一张，详情分开排队、已报告待退场和已完成。

四单混合重启门禁保留已交方案、等待部署、本人待答和落盘后中断的卡片状态。原地址和回执继续可查，错误凭据和旧执行结果不能排新工作。另一个工单凭匹配版本的本机事件继续独立验证，原先落盘的文件未改变。

普通 OMP 与工作台的短窗对照使用相同的原生 ConPTY 及回环脚本模型。工作台组额外运行 Gateway、GPUI 和四张工单。Win32 私有桌面中反序跑了两轮，每个主要阶段采样 4 秒。下表是自有 Job 内的私有提交和按单逻辑核计的 CPU 占用中位数。

| 阶段 | 普通 OMP MiB | 工作台 MiB | 普通 OMP CPU % | 工作台 CPU % |
| --- | ---: | ---: | ---: | ---: |
| 静置 | 932.7 | 1121.6 | 2.52 | 3.85 |
| 流式输出 | 960.7 | 1132.5 | 8.68 | 9.84 |
| 原生表单等待 | 975.1 | 1148.9 | 2.31 | 5.59 |
| OMP 结束 | 0 | 152.6 | 0 | 0.97 |

关看板且 OMP 退场后 Gateway 约 4.5 MiB，短窗未观测到 CPU 增量，仍可接件。两轮流式 CPU 波动明显。该对照覆盖当前工作机的 Debug 构建、手开 OMP 接入增量及看板短时负载。长期常驻、满负荷的多个受管 Worker、云模型和 GPU 需要独立核对。
