# OMP Agent 工作台

让一个人用一张看板跟进多个委托。每张工单可有多个独立 OMP 会话同时工作。需要你决定时，点卡片回到对应的原生 TUI。关窗和重启之后仍能找回进展。

**当前阶段**　已进入本机 MVP 试点。电子钱包示例走通接单、原生作答、独立验证、修复复测、同单并行与 Gateway 进程重启。详见[试用与验收](docs/releases/mvp.md)。

**2026-12-15 本地构建。** [后台终端与保存会话](docs/releases/background-sessions.md)已通过本机联测。点「接入终端」查看现场，按 Ctrl+] 断开。符合条件的文字讨论可以保存并退出，稍后在原卡回复。旧版程序与旧扩展不具备这些入口。

 [整理卡片与查看占用](docs/releases/card-cleanup.md)已实现。任务可归档、撤销和移入回收站，未启动的任务可直接查看配置步骤。升级前请先退出托盘并备份数据库。新版本会迁移到 V16，旧程序无法直接打开升级后的库。[长时间等答复时怎样释放资源](docs/poc/012-board-review/sessions.md)。

**看板工具更新（本地构建）。** 新版生成的派工配置让看板新建和接续的主 Worker 使用本机 OMP 的工具与审批设置，包括免审。旧启动文件保持原行为。启用前请阅读[配置与切换说明](docs/releases/board-tasks.md#配置-omp)。以下 v0.1.3 下载包未包含这项更新。

## Windows x64 · v0.1.3

[下载 Windows x64 压缩包](https://github.com/BaiYunfeiii/omp-agent-workbench/releases/download/v0.1.3/omp-agent-workbench-v0.1.3-windows-x64.zip) · [SHA-256 校验文件](https://github.com/BaiYunfeiii/omp-agent-workbench/releases/download/v0.1.3/omp-agent-workbench-v0.1.3-windows-x64.zip.sha256) · [版本说明](https://github.com/BaiYunfeiii/omp-agent-workbench/releases/tag/v0.1.3)

**从旧版升级时，请先备份。** 等受管任务结束，退出旧版 Gateway 和看板，备份数据库（默认在 `%LOCALAPPDATA%\OMP-Agent-Workbench\workbench.sqlite`）。下方 v0.1.3 包使用 V14。当前本地构建使用 V16。升级至 V16 后若需回退，必须用升级前的备份。

1. 完整解压到新文件夹，保留 `app` 目录。双击顶层的 **`omp-workbench.exe`**，托盘会启动 Gateway 和看板。
2. 在「设置」里选择默认工作目录，点「＋ 新建任务」写下要求。可临时换目录。启用 OMP 自动派工后，也能从「已有会话」搜索并选择已退出的会话，沿用原目录。任务类型由 Agent 判断。
3. 左键点托盘图标打开看板，右键查看两个进程的状态并管理。关掉看板仍可收件。点「退出工作台」并确认会结束本次启动的全部进程，中断运行中的工作。

默认只收件，无需安装 OMP。默认启动会将缺失的两枚凭据保存为 Windows 当前用户环境变量，**同账号程序可以读取明文凭据**。要自动派工或接续会话，请先确认 OMP 可正常对话，再按[v0.1.3 配置说明](https://github.com/BaiYunfeiii/omp-agent-workbench/blob/v0.1.3/docs/releases/board-tasks.md#配置-omp)指定可信目录。v0.1.3 生成的配置默认只支持受限调研。工作台已用官方独立版 OMP 19.2.1 和本机模拟模型联测。

[启动、会话接续与升级指南](docs/releases/board-tasks.md) · [托盘操作与验收](docs/releases/tray.md) · [分步启动、凭据轮换和独立监听器](docs/releases/QUICKSTART.md)

## 从这里开始

- [卡片归档与回收站设计](docs/poc/012-board-review/README.md) · [交互稿](docs/poc/012-board-review/interaction.html) · [53 项操作评审](docs/poc/012-board-review/controls.md) · [为什么 Worker 会打开终端](docs/poc/012-board-review/terminal.md)（历史评审与交互稿，实际用法见上方本地构建）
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
