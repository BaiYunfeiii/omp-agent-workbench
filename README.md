# OMP Agent 工作台

让一个人用一张看板跟进多个委托。每张工单可有多个独立 OMP 会话同时工作。需要你决定时，点卡片回到对应的原生 TUI。关窗和重启之后仍能找回进展。

**当前阶段**　新版仓库已建立，准备实施第一个增量。Rust Gateway、Rust + GPUI 看板、OMP 原生交互分别有实验记录，完整产品尚未联测。

## 从这里开始

- [MVP 与三个增量](docs/mvp.md) · [待办](docs/backlog.md) · [验收 N1–N10](docs/verification.md)
- [产品设计图册](docs/poc/008-prd-to-test/design.html) · [产品 PDF](docs/poc/008-prd-to-test/design.pdf) · [访谈原意](docs/poc/008-prd-to-test/discovery.md)
- [架构决定 D29–D34](docs/architecture.md) · [技术方案](docs/poc/009-gateway-architecture/README.md) · [技术图册](docs/poc/009-gateway-architecture/technical.html) · [技术 PDF](docs/poc/009-gateway-architecture/technical.pdf)
- [最新并行卡片与详情](docs/poc/010-desktop-board/README.md#同一工单的并行会话) · [看板实验源码](experiments/desktop-board/README.md) · [隔离探针](experiments/gateway-fit/README.md)
- [术语](GLOSSARY.md) · [协作策略](docs/policy.md) · [Harness 参考](examples/harness/README.md) · [项目约定样例](docs/poc/008-prd-to-test/project-policy.md)

## 第一迭代

以 B059、B062、B066、B070、B071 为起点。普通 `omp` 默认独立运行，显式选入后才建卡或关联已有工单。另一路由监听器通过可信 HTTP 接口投递。看板关闭期间 Gateway 仍能收件、去重、按需启动可调教的 Router，安排 Worker 在原生 OMP 内执行。重新打开看板，能定位待答，回到正确的 TUI 作答并继续。先在本机隔离环境用合成数据验证。

同一工作目录下同时开两个会话，检查双击、转交、旧问题和重启时都不会回错会话或重复执行。比较受管与手开 OMP 的技能、记忆、工具和审批行为。上限为 1 时仍能接单和叫停。独立测试与修复复测、完整并行恢复和工作机资源验证在后续增量推进。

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
