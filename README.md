# OMP Agent 工作台

让一个人用一张看板跟进多个委托。每张工单可有多个独立 OMP 会话同时工作。需要你决定时，点卡片回到对应的原生 TUI。关窗和重启之后仍能找回进展。

**当前阶段**　已进入本机 MVP 试点。电子钱包示例走通接单、原生作答、独立验证、修复复测、同单并行与 Gateway 进程重启。详见[试用与验收](docs/releases/mvp.md)。

**Windows 本机预览**　解压到新目录，只需双击 `omp-workbench.exe`，托盘会启动 Gateway 和看板。左键打开看板，右键查看两个进程的状态及管理操作。关掉看板仍可收件，点「退出工作台」并确认会结束本次启动的全部进程。见[单入口试用说明与升级注意事项](docs/releases/board-tasks.md)和[托盘验收](docs/releases/tray.md)。下方公开的 v0.1.2 不含这些改动。

## 使用旧版 v0.1.2 Windows x64 预编译包

下载 [v0.1.2 Windows x64 预编译包](https://github.com/BaiYunfeiii/omp-agent-workbench/releases/download/v0.1.2/omp-agent-workbench-v0.1.2-windows-x64.zip)，完整解压后按顺序启动。

1. 双击 `omp-workbench-gateway.exe`，等窗口显示监听地址，保留该窗口。
2. 双击 `omp-workbench-board.exe`。关掉看板后 Gateway 仍可收件。

默认启动会自动创建数据库，并将缺失的两枚凭据保存为 Windows 当前用户环境变量。**同账号程序可读取这些明文凭据。** 详见[启动、配置与轮换](docs/releases/QUICKSTART.md)。

已有 OMP 的用户可以沿用模型、登录和审批设置。工作台无需另装 Bun、Rust 或 Node.js。[官方独立版 OMP 19.2.1 已通过联测](docs/releases/mvp.md#独立版-omp-联测)。如果使用 npm 版，请保留 OMP 自身的运行依赖。

| 想做什么 | 需要准备什么 |
| --- | --- |
| 只用看板和本机收件 | 无需 OMP。按上方顺序启动即可，默认回环端口 41741。 |
| 用现有 OMP 建卡、关联或答复 | 按启动指南第 1 至 3 步配置手动模式并加载扩展。窗口无法前置时，按提示手动切回。 |
| 自动派工 | 按启动指南第 1 步选择调研模式，指定可信项目。配置工具识别 `omp.exe` 或标准 npm `omp.cmd`，默认使用 OMP 已配置的模型。 |
| 从其他本机程序投递 | 在同一 PowerShell 窗口按启动指南第 1、2、4 步启动独立监听器。可跳过第 3 步。给客户端单独的监听器凭据。 |

首次使用 OMP 请先安装并确认能正常对话。若使用旧版工作台，请按对应版本包内的启动说明操作。

## 从这里开始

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
