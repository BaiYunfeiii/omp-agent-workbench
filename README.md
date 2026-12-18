# OMP Agent 工作台

让一个人用一张看板跟进多个委托。每张工单可有多个独立 OMP 会话同时工作。需要你决定时，点卡片回到对应的原生 TUI。关窗和重启之后仍能找回进展。

**当前阶段**　已进入本机 MVP 试点。电子钱包示例走通接单、原生作答、独立验证、修复复测、同单并行与 Gateway 进程重启。详见[试用与验收](docs/releases/mvp.md)。

## Windows x64 · v0.1.19

[下载 Windows x64 压缩包](https://github.com/BaiYunfeiii/omp-agent-workbench/releases/download/v0.1.19/omp-agent-workbench-v0.1.19-windows-x64.zip) · [SHA-256 校验文件](https://github.com/BaiYunfeiii/omp-agent-workbench/releases/download/v0.1.19/omp-agent-workbench-v0.1.19-windows-x64.zip.sha256) · [版本说明](https://github.com/BaiYunfeiii/omp-agent-workbench/releases/tag/v0.1.19)

**工作台管调度，OMP 管对话。** 追问、评审、改要求都在原会话说，点「完成」才结束这张卡。普通任务的实现和自测由 Agent 安排。同卡还有下一项时，Agent 明确让出执行权后才能自动接上。若当前只是普通回复，可以继续聊，或在进程退出后点「让下一项排队」。[操作指南](docs/releases/board-tasks.md#同卡排队和对话) · [联测](docs/verification.md#对话和调度)

**打开原会话。** 在工作台外用 OMP 继续聊，正常退出后可以回到原卡打开最新对话。支持能核实的自动标题变化。重新接入后，已有外部新消息的普通待答会过期，不会自动补发。详情里每行会话都能「复制 ID」，包括历史会话。本次打开失败时也能直接复制对应的完整会话 ID。[使用说明](docs/releases/board-tasks.md#打开会话) · [恢复与排错](docs/releases/diagnostics.md#核对会话文件变化)

**贴图和拖文件。** 在「新建任务」或「另开会话」中用 Ctrl+V 粘贴截图，也能拖入图片和文件。点缩略图预览，点 × 移除。图片随任务交给支持看图的 OMP 主会话，其他文件和文件夹只插入完整路径。[操作与限制](docs/releases/board-tasks.md#贴图和拖文件) · [联测](docs/verification.md#图文任务)

**同目录并行。** 不同卡的主会话可以从同一目录启动和恢复。需要独立工作区时，Agent 按任务和项目约定决定是否拆 Git worktree。会话上限与项目明确配置的环境占用仍有效。同一卡的追加请求仍按顺序处理。[使用说明](docs/releases/board-tasks.md#同目录并行) · [验证范围](docs/verification.md#同目录并行与恢复)

**卡片自动摘要。** 先看短标题，再看本轮问题、进展或结果。原生 Router 首次分派时可顺带优化长标题，不额外调用模型。点开卡片仍能读到原始委托。

**草稿留在本机。** 新任务和每张卡的「另开会话」分别保存。点「收起」，从顶部「草稿」或原卡「继续写」回来。默认使用 Windows 当前用户加密保护。工作目录和自动休眠时间共用一次「保存」，托盘统一点「打开看板」。

**会话行和排错。** 在任务标题下点对应行的「打开会话」，工作台自动接回或恢复。失败时看本次原因，展开「技术细节」或复制诊断。[操作指南](docs/releases/board-tasks.md) · [排错](docs/releases/diagnostics.md#打开会话失败) · [实现与验证](docs/verification.md#卡片摘要与日常操作联测目标)

**四列看板。** 从 Backlog 拖动排序，进行中可放回。暂时答不了的问题，拖回 Backlog 后仍等你回复。任何阶段点「完成」都能结束本轮，日后在原卡点「打开会话」或「另开会话」。手动打开会话满额时可以选择「仍然打开」，只对本次有效。

- 受管主会话仅剩一个可保存的文字问题时，断开查看器、连续空闲 10 分钟后会自动保存退出。按 `Ctrl+]` 只断开查看器。在「设置」修改分钟数并点「保存」，填 0 关闭自动休眠。回到原卡点「打开会话」即可继续。审批、草稿、异步任务和多项待答不自动休眠。
- Router 需要你补充信息时，点「打开会话」直接在 OMP 里回答。新任务也可以加入已有工单的卡片。
- [操作指南](docs/releases/board-tasks.md#排队放回和完成) · [实现及验证范围](docs/verification.md#四列看板联测目标) · [设计取舍](docs/architecture.md#d59-四列看板与可继续的任务) · [早期离线交互稿](docs/poc/017-backlog/board.html)

**升级前先备份数据库和启动配置。** v0.1.19 首次启动会升级到 V22，v0.1.18 及更早版本无法打开升级后的库。手动备份前先处理已保存的会话，等任务结束，退出托盘和单独启动的 Gateway。默认数据库在 `%LOCALAPPDATA%\OMP-Agent-Workbench\workbench.sqlite`。回退时请保留新增数据，用旧版配合升级前的备份。

v0.1.9 至 v0.1.18 用户可在托盘右键点「检查更新…」。v0.1.7 和 v0.1.8 可在看板「设置 → 工作台更新」中升级。v0.1.6 及更早版本请[手动换包](docs/releases/board-tasks.md#从这里开始)。请使用同一包的程序和 `app/omp/workbench.ts`。

**看板主任务只用 `boardWorker`。** 新建时看到缺少主 Worker，直接点「修复主 Worker」。确认后托盘保留原文件、启用新配置并记住选择。此时可核对草稿再提交。已经保存的任务仍需在原卡点「加入排队」。[配置切换与限制](docs/releases/board-tasks.md#修复与记住配置)

1. 完整解压到新文件夹，保留 `app` 目录。双击顶层 **`omp-workbench.exe`**，托盘会启动 Gateway 和看板。首次未配置时只收件，无需安装 OMP。
2. 在「设置」中选默认工作目录。要自动执行或接续会话，先确认 OMP 能正常对话，再按[配置 OMP](https://github.com/BaiYunfeiii/omp-agent-workbench/blob/v0.1.19/docs/releases/board-tasks.md#配置-omp)生成新文件，点「选择并记住」。手动换包请核对扩展路径。**新配置沿用本机 OMP 的工具和审批策略，包括免审设置。**
3. 点「＋ 新建任务」写下要求，可临时换目录，或选一个已退出的会话继续。希望稍后再做时，取消勾选「按顺序自动执行」。未启用自动执行时先保存，配置后回到原卡点「加入排队」。
4. 在卡片点「打开会话」，回到原终端回答，按 `Ctrl+]` 断开显示。符合条件的普通讨论可以「保存并退出」，稍后从原卡打开会话继续。审批和表单在 OMP 中处理。
5. 任务失败时点[「查看错误」](docs/releases/diagnostics.md)，可看原因、建议和本次相关日志，或复制诊断信息。旧版未记录的错误无法找回。
6. 点卡片，在右侧看「分派记录」和「Worker 工具」。拖选文字按 Ctrl+C，或点「复制」复制卡片内容。
7. 成果交回后出现在「待我处理」。直接在终端提修改意见，原会话收到消息后卡片自动回到「进行中」。其他问题或审批未处理时，卡片仍在「待我处理」。
8. 不用再做时点「完成」。已结束的卡可在详情中归档或移入回收站。关闭看板后后台继续运行。托盘选择「退出工作台」并确认会中断本次启动的受管执行。

默认启动会将缺失的两枚凭据保存为 Windows 当前用户环境变量，**同账号程序可以读取明文凭据**。已用 OMP 19.2.1 和本机模拟模型联测。

[启动、配置与升级](https://github.com/BaiYunfeiii/omp-agent-workbench/blob/v0.1.19/docs/releases/board-tasks.md) · [四列看板与自动休眠](docs/releases/board-tasks.md#自动休眠和名额) · [查看错误与日志](docs/releases/diagnostics.md) · [后台终端与保存会话](docs/releases/background-sessions.md) · [整理卡片与查看占用](https://github.com/BaiYunfeiii/omp-agent-workbench/blob/v0.1.19/docs/releases/board-tasks.md#整理卡片) · [托盘管理](docs/releases/tray.md) · [分步启动与凭据轮换](docs/releases/QUICKSTART.md)

## 从这里开始

- [统一 Router 与一单一卡](docs/architecture.md#d57-统一路由与一单一卡) · [试用加入原卡或新建工单](docs/poc/016-attention-feedback/one-ticket.html)（交互示意，实际操作见上方 v0.1.19 说明）
- [终端回复与重开会话](docs/releases/terminal-conversations.md) · [待我处理的交互走查](docs/poc/016-attention-feedback/README.md) · [试用交互稿](docs/poc/016-attention-feedback/feedback.html)
- [检查更新的初版规划](docs/poc/015-update-check/README.md) · [检查交互稿](docs/poc/015-update-check/interaction.html) · [实际用法](docs/releases/updates.md)

- [分派记录、Worker 工具和本人验收](docs/poc/014-routing-review/README.md) · [交付后退出与卡片操作评审](docs/poc/014-routing-review/operations.md) · [试用交互稿](docs/poc/014-routing-review/interaction.html)（设计示例，实际用法见上方 v0.1.19 说明）

- [卡片归档与回收站设计](docs/poc/012-board-review/README.md) · [交互稿](docs/poc/012-board-review/interaction.html) · [53 项操作评审](docs/poc/012-board-review/controls.md) · [为什么 Worker 会打开终端](docs/poc/012-board-review/terminal.md)（历史评审与交互稿，实际用法见上方 v0.1.19 说明）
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
