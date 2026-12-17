# OMP Agent 工作台

让一个人用一张看板跟进多个委托。每张工单可有多个独立 OMP 会话同时工作。需要你决定时，点卡片回到对应的原生 TUI。关窗和重启之后仍能找回进展。

**当前阶段**　已进入本机 MVP 试点。电子钱包示例走通接单、原生作答、独立验证、修复复测、同单并行与 Gateway 进程重启。详见[试用与验收](docs/releases/mvp.md)。

## v0.1.10 本地构建

在原终端直接回答问题、提修改意见或补充要求。收到新成果后，在卡片点「完成」。从「已结束」点「打开会话」可回看原记录，发送新消息才重开原卡。详见[操作和限制](docs/releases/terminal-conversations.md)。

**升级前先备份启动配置和数据库。** 首次运行将升级为 V19，v0.1.9 及更早版本无法打开。请用同一包里的程序和 OMP 扩展。见[新版启动指南](docs/releases/board-tasks.md)。

## Windows x64 · v0.1.9

[下载 Windows x64 压缩包](https://github.com/BaiYunfeiii/omp-agent-workbench/releases/download/v0.1.9/omp-agent-workbench-v0.1.9-windows-x64.zip) · [SHA-256 校验文件](https://github.com/BaiYunfeiii/omp-agent-workbench/releases/download/v0.1.9/omp-agent-workbench-v0.1.9-windows-x64.zip.sha256) · [版本说明](https://github.com/BaiYunfeiii/omp-agent-workbench/releases/tag/v0.1.9)

**托盘更新只需右键一次。** 点「检查更新…」，在同一个[更新小窗](docs/releases/updates.md)里下载并确认重启。遇到 GitHub 请求限制时会显示倒计时，到期后可以重试。

**从 v0.1.7 或 v0.1.8 升级**，可在看板「设置 → 工作台更新」中检查和下载。从 v0.1.6 或更早版本升级，请先手动换包。升级前处理已保存的会话，备份启动配置和数据库。手动备份前等任务结束，退出托盘及单独运行的 Gateway。默认数据库在 `%LOCALAPPDATA%\OMP-Agent-Workbench\workbench.sqlite`。v0.1.6 至 v0.1.9 都使用 V18，更早的程序无法打开升级后的库。

**看板主任务只用 `boardWorker`。** 新建时看到缺少主 Worker，直接点「修复主 Worker」。确认后托盘保留原文件、启用新配置并记住选择。此时可核对草稿再提交。已经保存的任务仍需在原卡点「开始任务」。[配置切换与限制](docs/releases/board-tasks.md#修复与记住配置)

1. 完整解压到新文件夹，保留 `app` 目录。双击顶层 **`omp-workbench.exe`**，托盘会启动 Gateway 和看板。首次未配置时只收件，无需安装 OMP。
2. 在「设置」中选默认工作目录。要自动执行或接续会话，先确认 OMP 能正常对话，再按[配置 OMP](https://github.com/BaiYunfeiii/omp-agent-workbench/blob/v0.1.9/docs/releases/board-tasks.md#配置-omp)生成新文件，点「选择并记住」。手动换包请核对扩展路径。**新配置沿用本机 OMP 的工具和审批策略，包括免审设置。**
3. 点「＋ 新建任务」写下要求，可临时换目录，或选一个已退出的会话继续。未启用自动执行时先保存，配置后回到原卡点「开始任务」。
4. 后台任务可从卡片「接入终端」，按 `Ctrl+]` 断开显示。符合条件的文字讨论可「保存并退出」，释放并发名额，稍后「回复并继续」。审批和表单请在原会话处理。
5. 任务失败时点[「查看错误」](docs/releases/diagnostics.md)，可看原因、建议和本次相关日志，或复制诊断信息。旧版未记录的错误无法找回。
6. 点卡片，在右侧看「分派记录」和「Worker 工具」。拖选文字按 Ctrl+C，或点「复制」复制卡片内容。
7. 成果提交后到「待我处理」验收。点「要求修改」可在原卡继续。点「结束会话」只释放名额，成果保留待验收。只有你验收通过才算完成。
8. 已结束的卡可直接归档，在详情中移入回收站。关闭看板后后台继续运行。托盘选择「退出工作台」并确认会中断本次启动的受管执行。

默认启动会将缺失的两枚凭据保存为 Windows 当前用户环境变量，**同账号程序可以读取明文凭据**。已用 OMP 19.2.1 和本机模拟模型联测。

[启动、配置与升级](https://github.com/BaiYunfeiii/omp-agent-workbench/blob/v0.1.9/docs/releases/board-tasks.md) · [验收与工具检查](docs/releases/owner-review.md) · [查看错误与日志](docs/releases/diagnostics.md) · [后台终端与保存会话](docs/releases/background-sessions.md) · [整理卡片与查看占用](https://github.com/BaiYunfeiii/omp-agent-workbench/blob/v0.1.9/docs/releases/board-tasks.md#整理卡片) · [托盘管理](docs/releases/tray.md) · [分步启动与凭据轮换](docs/releases/QUICKSTART.md)

## 从这里开始

- [检查更新的初版规划](docs/poc/015-update-check/README.md) · [检查交互稿](docs/poc/015-update-check/interaction.html) · [实际用法](docs/releases/updates.md)

- [分派记录、Worker 工具和本人验收](docs/poc/014-routing-review/README.md) · [交付后退出与卡片操作评审](docs/poc/014-routing-review/operations.md) · [试用交互稿](docs/poc/014-routing-review/interaction.html)（设计示例，实际用法见上方 v0.1.9 说明）

- [卡片归档与回收站设计](docs/poc/012-board-review/README.md) · [交互稿](docs/poc/012-board-review/interaction.html) · [53 项操作评审](docs/poc/012-board-review/controls.md) · [为什么 Worker 会打开终端](docs/poc/012-board-review/terminal.md)（历史评审与交互稿，实际用法见上方 v0.1.9 说明）
- [新建任务与工作目录 · 设计稿](docs/poc/011-session-adoption/README.md) · [试设默认目录](docs/poc/011-session-adoption/interaction.html#settings) · [试选会话](docs/poc/011-session-adoption/interaction.html#sessions) · [技术方案](docs/poc/011-session-adoption/technical.md)
- [MVP 试用与验收](docs/releases/mvp.md) · [接单与定位](docs/releases/increment-1.md) · [电子钱包独立验证](docs/releases/increment-2.md) · [并行与恢复](docs/releases/increment-3.md) · [待办](docs/backlog.md)
- [产品设计图册](docs/poc/008-prd-to-test/design.html) · [产品 PDF](docs/poc/008-prd-to-test/design.pdf) · [访谈原意](docs/poc/008-prd-to-test/discovery.md)
- [架构决定](docs/architecture.md) · [技术方案](docs/poc/009-gateway-architecture/README.md) · [技术图册](docs/poc/009-gateway-architecture/technical.html) · [技术 PDF](docs/poc/009-gateway-architecture/technical.pdf)
- [最新并行卡片与详情](docs/poc/010-desktop-board/README.md#同一工单的并行会话) · [看板实验源码](experiments/desktop-board/README.md) · [隔离探针](experiments/gateway-fit/README.md)
- [术语](GLOSSARY.md) · [协作策略](docs/policy.md) · [Harness 参考](examples/harness/README.md) · [项目约定样例](docs/poc/008-prd-to-test/project-policy.md)
- [SQLite schema 迁移约定](docs/architecture.md#sqlite-schema-迁移)

## 试点用法

普通 `omp` 默认独立运行。在附带扩展的 TUI 中显式选入即可建卡或关联，也可以明确授予实施与独立测试。另一入口接收本机独立监听器的可信投递。Gateway 在看板关窗时继续入库、去重及调度。

现有链路覆盖同目录精确待答、不同工作目录并行、单名额接力，以及停令与未知结果恢复。Windows 默认提示确需本人回复、审批或协调的事项。真实平台、整机重启和 GPUI 一次点击前置经典控制台按确认的范围后续推进。见[验收 N1–N10](docs/verification.md)。

## 资料来源

从独立原仓 `omp-super-agent-extension` 的 `ead31ce298ec35bae1266f5d2a67d965ac60fe8a` 选取新版文档、设计图册和可复用实验。文中的原仓路径、过往提交号与测量数据用于追溯，既有测试结论只适用于当时的版本。早期访谈、图册和示例与后续决定不一致时，以本仓最新 MVP、协作策略和架构决定为准。旧产品、仓库历史、个人配置、会话和编译产物未迁移。

迁移时已核对[旧规则与探针的适用范围](examples/harness/README.md#迁移冲突与处理)。原仓代码和旧版限制仅用于回查，不能从实验夹具推断产品能力。

## 按需复跑历史实验

图册可以直接离线查看。下列命令从本仓根目录执行，按需选择。依赖只服务于实验，未纳入正式产品。原生看板已有单独的 Cargo 锁文件。更多命令见[看板实验](experiments/desktop-board/README.md)与[终端实验](experiments/gateway-fit/README.md)。

```powershell
# 离线图册检查和 React 对照版
npm install --prefix experiments --no-save --package-lock=false playwright-core@1.65.2 react@19.3.1 react-dom@19.3.1 vite@8.4.2
# 隔离终端、原生 ask 与 SQLite 探针
npm install --prefix .runtime --no-save --package-lock=false @oh-my-pi/pi-coding-agent@19.2.1 bun@1.4.4
# 仅复跑旧服务对照时，在上面第一条命令末尾加 hono@5.0.0
```

以上固定直接依赖的历史版本，没有迁入旧产品的 Node 依赖树。新仓未重新测量历史实验。
