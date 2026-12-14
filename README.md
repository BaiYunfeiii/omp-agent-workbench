# OMP Agent 工作台

让一个人用一张看板跟进多个委托。每张工单可有多个独立 OMP 会话同时工作。需要你决定时，点卡片回到对应的原生 TUI。关窗和重启之后仍能找回进展。

**当前阶段**　已进入本机 MVP 试点。电子钱包示例走通接单、原生作答、独立验证、修复复测、同单并行与 Gateway 进程重启。详见[试用与验收](docs/releases/mvp.md)。

## 使用 Windows x64 预编译包

**v0.1.2-preview 本机试用**　解压后先双击 `omp-workbench-gateway.exe`，显示监听地址后再双击 `omp-workbench-board.exe`。默认本机会自动创建数据库，将缺少的两枚凭据保存为 Windows 当前用户环境变量。同账号程序可以读取这些明文凭据。详见[启动、配置与轮换](docs/releases/QUICKSTART.md)。

**已有 OMP 的用户可以沿用原有模型、登录和审批设置。** 下载 [v0.1.1 Windows x64 预编译包](https://github.com/BaiYunfeiii/omp-agent-workbench/releases/download/v0.1.1/omp-agent-workbench-v0.1.1-windows-x64.zip) 并完整解压，用 PowerShell 打开解压目录，按 [v0.1.1 启动说明](https://github.com/BaiYunfeiii/omp-agent-workbench/blob/v0.1.1/docs/releases/QUICKSTART.md) 选择启动方式。无需为工作台另装 Bun、Rust 或 Node.js。[官方独立版 OMP 19.2.1 已通过联测](docs/releases/mvp.md#独立版-omp-联测)。如果你用的是 npm 版，请保留 OMP 自身的运行依赖。

| 想做什么 | v0.1.1 需要准备什么 |
| --- | --- |
| 只用看板和本机收件 | 无需 OMP。第 1 步选手动模式，第 2 步启动 Gateway 和看板。默认回环端口 41741。 |
| 用现有 OMP 建卡、关联或答复 | 同一 PowerShell 窗口切到项目目录，运行 `omp --extension $extension`。会话核对成功但窗口无法前置时，按提示手动切回。 |
| 自动派工 | 第 1 步选择调研模式，指定可信项目。配置工具识别 `omp.exe` 或标准 npm `omp.cmd`，默认使用 OMP 已配置的模型。 |
| 从其他本机程序投递 | 第 4 步启动独立监听器，给客户端单独的监听器凭据。 |

首次使用 OMP 请先安装并确认能正常对话。若下载的是 [GitHub Releases](https://github.com/BaiYunfeiii/omp-agent-workbench/releases) 中的 v0.1.0，请按旧包自带的说明操作。v0.1.1 新增的 `configure` 和 `listener` 命令仅适用于新版 Gateway。

## 从这里开始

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
