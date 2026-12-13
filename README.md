# OMP Agent 工作台

让一个人用一张看板跟进多个委托。每张工单可有多个独立 OMP 会话同时工作。需要你决定时，点卡片回到对应的原生 TUI。关窗和重启之后仍能找回进展。

**当前阶段**　增量 1 已有可运行的本机链路。隔离环境中，关窗可收件，原生 OMP Router 可派出 Worker，GPUI 可找回原生待答。受管经典控制台已测前置，手开 ConPTY 已测身份核对、交接和原生答复。详见[启动、复验与当前限制](docs/releases/increment-1.md)。

## 从这里开始

- [本机接单与定位](docs/releases/increment-1.md) · [电子钱包独立验证](docs/releases/increment-2.md) · [并行与恢复](docs/releases/increment-3.md) · [MVP](docs/mvp.md) · [待办](docs/backlog.md) · [验收 N1–N10](docs/verification.md)
- [产品设计图册](docs/poc/008-prd-to-test/design.html) · [产品 PDF](docs/poc/008-prd-to-test/design.pdf) · [访谈原意](docs/poc/008-prd-to-test/discovery.md)
- [架构决定 D29–D34](docs/architecture.md) · [技术方案](docs/poc/009-gateway-architecture/README.md) · [技术图册](docs/poc/009-gateway-architecture/technical.html) · [技术 PDF](docs/poc/009-gateway-architecture/technical.pdf)
- [最新并行卡片与详情](docs/poc/010-desktop-board/README.md#同一工单的并行会话) · [看板实验源码](experiments/desktop-board/README.md) · [隔离探针](experiments/gateway-fit/README.md)
- [术语](GLOSSARY.md) · [协作策略](docs/policy.md) · [Harness 参考](examples/harness/README.md) · [项目约定样例](docs/poc/008-prd-to-test/project-policy.md)
- [SQLite schema 迁移约定](docs/architecture.md#sqlite-schema-迁移)

## 增量 1

普通 `omp` 默认独立运行。在附带扩展的 TUI 中显式选入即可建卡或关联。另一入口接受带独立来源凭据的本机 HTTP 投递。Gateway 在看板关窗时继续入库和去重，根据配置按需启动 OMP Router，再分派私下调研。

现有链路覆盖同目录手开双会话、按问题版本转交、并发打开、单名额时继续收件查询和叫停。重启时保留待答与未知名额。能力对照使用合成 Skill、Memory 和原生工具审批。真实个人环境、跨整机重启恢复、独立测试与修复复测见[后续验收](docs/verification.md)。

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
