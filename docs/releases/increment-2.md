# 增量 2 · 电子钱包独立验证

2026-12-13 · 使用本人选定的电子钱包背景，环境与数据为本机隔离夹具。用例取自既有钱包演练中的预付款、折扣余额占用、失败出库、资金单入金与出库重试。

## 操作

- 手开的可信 OMP 会话关联到工单后，可以用 `/workbench decide <主题>` 将当前分支最近一条本人的文本消息标记为生效决定。工作台保存完整文本、会话、原始节点和决定版本。同主题后续显式登记替换当前依据，历史仍可追溯。
- 本人明确委托实施并测试，且项目配置了 `developmentWorker` 和 `verifier` 时，实施 Worker 用 `workbench_verify` 交接它实际使用的集成、环境、部署、前端资源、用例和本人决定版本。成功交接后原生 Worker 结束本轮，使上限为 1 时也能交给另一次独立运行。
- 固定配置的独立验证命令读取 stdin JSON 的 `ticketId`、`basis` 和 `ownerEvidence`。它在开始、实际用例和结束时分别观察运行目标，将 JSON 报告写至 stdout。实现者只负责交接，无法提交独立验证结论。报告缺证、依据变化或环境错版时保留待核对状态。
- 当前版本的明确缺陷带着用例和原因交回实现者。不同的集成版本才能再次验证。若同一套件和同一决定范围内重复出现完全相同的缺陷证据，转为待核对。看板展示当前基线、候检或结果，以及本人原话和来源节点。

项目约定仍决定 worktree、集成和交付动作。验证命令来自操作者配置，应独立于实施 Worker 可任意修改的工作树。报告与操作者授权绑定，报告内容只用于核对事实。使用真实平台的演练另行授权。

## 复验

~~~powershell
cargo test --locked --manifest-path gateway/Cargo.toml
cargo test --locked --manifest-path board/Cargo.toml
python -B tests/verification_e2e.py gateway/target/debug/omp-workbench-gateway.exe
python -B tests/verification_window_smoke.py gateway/target/debug/omp-workbench-gateway.exe
.runtime/node_modules/bun/bin/bun.exe tests/omp-integrated.mjs .runtime/node_modules --verify-native
.runtime/node_modules/bun/bin/bun.exe tests/omp-integrated.mjs .runtime/node_modules --decision-owner
.runtime/node_modules/bun/bin/bun.exe tests/omp-worktree-parity.mjs .runtime/node_modules
.runtime/node_modules/bun/bin/bun.exe tests/omp-worktree-parity.mjs .runtime/node_modules --branch-proof
~~~

装有 Node、Chrome 和隔离的 `puppeteer-core@25.3.0` 时，用 `node tests/fixtures/wallet-ac06.mjs` 跑浏览器业务用例。给 Python 验证命令加 `--browser`，由真实 Gateway 启动的独立验证进程运行 Chrome。安装 Puppeteer 时可与本仓 Bun 和 OMP 版本一起安装到 `.runtime`。在需要批准创建 Chrome 进程的环境，仅给此隔离检查授予启动权限。

| 验证 | 实际结果 |
| --- | --- |
| 电子钱包 AC-06 | 实际 Chrome 驱动隔离应用。检查 400/50 的双余额、500/100 的占用、禁止负余额时整单出库失败、两笔 100/50 入金、重试出库及重复资金单的流水。独立观察到缺陷，再换到新的集成版本，复验通过才交付 |
| 版本反例 | 过期部署、模拟旧前端资源、用例中途换版或缺少观测均未记作通过。真实 Gateway 配合隔离夹具还覆盖测试中途本人登记新决定和重复相同缺陷 |
| 原生 OMP | 真实实施 Worker 用原生工具交接，退场后唯一受管名额让给独立验证，再回原卡交付。真实手开 TUI 可标记一条长消息的原话，同会话未标记的假设不改变有效决定 |
| 原生能力与分叉 | 普通与受管 OMP 在主 checkout 和真实 Git worktree 中分别读到各自 Skill 正文，查回本目录 Mnemopi 记忆，跨目录查询为空。实际原生分叉未标记的推测和只属于另一工单的决定没有进入接手者上下文。接手 Worker 通过原生工具取得完整原话和来源节点 |
| GPUI | 私有 Windows 桌面显示受新决定影响而失效的测试基线，并保留决定原话及定位信息。另一条复验成功场景在原工单上显示已交付 |

本轮证据覆盖隔离钱包应用和固定本机验证器。项目级实际集成路径、不同项目约定的自动执行、跨分叉的完整交接以及整机重启验收在 [Backlog](../backlog.md) 继续跟踪。

Windows 规范化会改变目录大小写，原生 Mnemopi 将目录拼写用于记忆隔离。工作台使用规范路径判定项目和资源，启动时保留对同一实际目录的已配置拼写，并复核目录仍指向已选目标。别名路径继续使用核对后的实际目录。
