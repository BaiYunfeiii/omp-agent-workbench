# Gateway 单任务与 OMP 能力对照

> 这是原仓的隔离实验。运行前参考[本仓环境准备](../../README.md#按需复跑历史实验)。限额为 1、只看最后一个标记和限制工具集都是特定样例的条件。[迁移核对](../../examples/harness/README.md#迁移冲突与处理)记录了它们与新版行为的差异。

## 访谈后的两项对照

[PoC 008](../../docs/poc/008-prd-to-test/README.md) · 从仓库根目录执行，只用合成内容。应用基线为 `1af9c13`。

- 已有本地 OMP 19.2.1 运行时下，执行 `.runtime/node_modules/.bin/bun.cmd experiments/gateway-fit/transfer-check.mjs`。比较默认预览和指定原文，见[预览省略反例](../../docs/poc/008-prd-to-test/discovery.md#补证--旧-session-id-到底能带来什么)。不访问个人会话，不评估模型。
- 已安装项目依赖及 Chrome 时，执行 `node experiments/gateway-fit/decision-check.mjs`。可通过 `CHROME_PATH` 指定浏览器，通过 `OSA_BOARD_SHOTS` 指定截图目录。检查离线示例的条件组合和五档宽度，不运行真实调度、限额、崩溃恢复或部署操作。

## 设计图册

三列版本复用上述演练与下方图册检查，覆盖正常等待、转测前请本人协调、待办撤销与标签组合。此处验证合成输入下的显示。实际 Agent 判断、定时复查和原生会话接入另验。[独立窗口测试](../desktop-board/README.md)使用相同分工。

使用本地 Chrome 与项目已有的 playwright-core，从仓库根执行 `node experiments/gateway-fit/design-check.mjs`。可用 `CHROME_PATH` 指定浏览器位置。脚本读取[离线图册](../../docs/poc/008-prd-to-test/design.html)，验证章节与文件链接、标签组合、会话示意、委托范围、订单例外、会话上限及打印前后状态。覆盖 1366、1024、850、768、390、320 像素宽度，输出 `.runtime/design-check/design.pdf` 和两份看板截图。

打印版固定显示完整看板与默认案例。更新[PDF](../../docs/poc/008-prd-to-test/design.pdf)前，核对八页版面、图中文字、连线和页脚。测试只针对文档，不验证 Gateway 业务代码。

## 技术方案的隔离验证

[PoC 009 的技术方案和实测边界](../../docs/poc/009-gateway-architecture/README.md#9-验证记录)。在 Windows 仓库根使用单独安装到 `.runtime` 的 Bun 与 OMP 19.2.1。实验使用独立临时目录，无需真实账号、个人会话或代码平台。

```powershell
.runtime/node_modules/.bin/bun.cmd experiments/gateway-fit/return-check.mjs .runtime/node_modules --empty
.runtime/node_modules/.bin/bun.cmd experiments/gateway-fit/return-check.mjs .runtime/node_modules
.runtime/node_modules/.bin/bun.cmd experiments/gateway-fit/ledger-check.mjs
node experiments/gateway-fit/technical-check.mjs
```

- 前两项复用 [ConPTY 夹具](../terminal/fixture.mjs)。前者只有扩展标记，记录会话文件是否存在。后者使用回环脚本模型，先核实一轮对话已落盘，再退出并按完整 ID 恢复。夹具限制工具并禁用技能，不做等价性结论。
- 第三项用独立的 SQLite 控制库与模拟目标，测试事务回滚、同号冲突、上限 1、版本、令牌和 20 轮顺序重连。没有实际断电、模型派工或外发。
- 最后一项用本机 Chrome 检查技术图册和交互，候选 PDF 写入 `.runtime/technical-check/technical.pdf`。更新仓库 PDF 前检查分页和文字。

**原生提问。** 另用同一个隔离终端夹具执行下列 PowerShell 命令。仅为本探针启用 `ask`，禁用终端通知，超时样例单独设为 2 秒。脚本向测试终端写入合成按键，观察扩展只记录事件类型、调用标识和结果统计。终端文本仅供测试同步按键。见[结果与限制](../../docs/poc/009-gateway-architecture/README.md#原生-ask-与普通对话)。

```powershell
foreach ($sample in 'submit','cancel','timeout','invalid','text') {
  .runtime/node_modules/.bin/bun.cmd experiments/gateway-fit/ask-check.mjs .runtime/node_modules $sample
  if ($LASTEXITCODE -ne 0) { throw "ask probe failed $sample" }
}
```

## 常驻服务的技术栈对照

[Rust、Bun 与 Bun 低内存模式](stack/README.md) · [对比图](stack/comparison.svg) · [六轮数据](stack/windows-sample.json)。原版进程树与这项精简服务实验负载不同，不能相减计算整机收益。
