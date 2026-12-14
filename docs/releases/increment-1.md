# 增量 1 · 不再传话

2026-12-13 · Windows x64 · Rust 1.100.1 MSVC · GPUI 0.2.2 · Bun 1.4.4 · OMP 19.2.1

第一条产品链路由 Rust Gateway、独立 GPUI 看板和原生 OMP 组成。联测使用回环、隔离配置、合成资料和脚本模型。验收范围跟踪在 [Backlog](../backlog.md#访谈后的新版待验证项) 和 [N1–N10](../verification.md#新版协作验收)。

## 启动与收件

在有 Rust MSVC 工具链和 Windows SDK 的开发终端，从仓库根目录构建。

~~~powershell
cargo build --locked --manifest-path gateway/Cargo.toml
cargo build --locked --manifest-path board/Cargo.toml
~~~

下面用本机新库测试收件与看板。看板和手开 TUI 使用控制凭据，投递方使用单独的来源凭据。

~~~powershell
$workbenchRun = Join-Path $PWD ('.runtime/smoke-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force -Path $workbenchRun | Out-Null
$env:OMP_WORKBENCH_DB = Join-Path $workbenchRun 'workbench.sqlite'
$env:OMP_WORKBENCH_PORT = '0'
$env:OMP_WORKBENCH_LIMIT = '1'
$env:OMP_WORKBENCH_TOKEN = [guid]::NewGuid().ToString('N')
$env:OMP_WORKBENCH_SOURCE_TOKEN = [guid]::NewGuid().ToString('N')
Remove-Item Env:OMP_WORKBENCH_LAUNCH -ErrorAction SilentlyContinue
$gatewayLog = Join-Path $workbenchRun 'gateway.log'
$gateway = Start-Process -PassThru -WindowStyle Hidden -RedirectStandardOutput $gatewayLog -FilePath (Resolve-Path 'gateway/target/debug/omp-workbench-gateway.exe')
try {
    $startup = $null
    for ($attempt = 0; $attempt -lt 40 -and !$gateway.HasExited; $attempt++) {
        $startup = Select-String -LiteralPath $gatewayLog -Pattern '^OMP_WORKBENCH_URL=(.*)$' | Select-Object -First 1
        if ($startup) { break }
        Start-Sleep -Milliseconds 100
    }
    if (!$startup) { throw 'Gateway did not report a listening address' }
    $env:OMP_WORKBENCH_URL = $startup.Matches[0].Groups[1].Value
    $eventBody = @{ eventId = 'synthetic-001'; kind = 'request'; text = '调研合成订单的取消期限'; tags = @('合成') } | ConvertTo-Json
    Invoke-RestMethod "$env:OMP_WORKBENCH_URL/v2/inbox" -Method Post -ContentType 'application/json; charset=utf-8' -Headers @{ Authorization = "Bearer $env:OMP_WORKBENCH_SOURCE_TOKEN" } -Body $eventBody
    Start-Process -Wait -FilePath (Resolve-Path 'board/target/debug/omp-workbench-board.exe')
} finally {
    if (!$gateway.HasExited) { Stop-Process -InputObject $gateway }
}
~~~

Gateway 绑定 IPv4 回环。端口设为 0 时，客户端用 Gateway 打印的实际 URL。未配置 Router 和 Worker 时，来件保存在看板的待分派卡。首次 202，同号同内容重投 200 并返回原回执，同号异文 409。回执确认入库，处置状态见看板。经本人选定，首个入口使用本机独立监听器，真实平台接入后置。

B073 起用 `omp-workbench-gateway.exe listener` 启动独立监听器，读取 `OMP_WORKBENCH_URL` 和 Gateway 的来源凭据 `OMP_WORKBENCH_SOURCE_TOKEN`。调用监听器的进程使用独立的 `OMP_WORKBENCH_LISTENER_TOKEN`，向监听器输出地址的 `/events` 以原事件 ID 投递新办请求。监听器转发回执，Gateway 根据授权与事件 ID 去重。监听器面向的新 PRD 委托最多进入私下调研。

### 原生 TUI 与自动执行

手开隔离配置的 OMP 时，附加 `--extension <绝对路径>/omp/workbench.ts`。用 `/workbench new <委托>` 新办，或用 `/workbench link <工单 ID>` 关联。扩展在选入前不登记聊天。用原生 `ask` 填表，或用 `/workbench question <描述>` 登记需人答复的讨论。Agent 也可调用关联后启用的 `workbench_report`。用 `/workbench pending` 查看当前讨论和版本，再用 `/workbench resolve <问题 ID> <版本> <本人答复>` 写回原生会话。

在未关联的可信手开会话中，操作者可用 `/workbench dispatch research <委托>` 显式委托方案，或用 `/workbench dispatch implement <委托>` 明确提交实施并测试。控制凭据授予本地会话本人操作能力。范围前加 `hold` 可保留原委托并暂缓派工。看板的「暂停新执行」阻止新运行，正在执行的活动继续受原生审批和独立停令约束。「继续原委托」恢复原门槛。

Gateway 通过 `OMP_WORKBENCH_LAUNCH` 读取本机 JSON。预编译包可按 [QUICKSTART](QUICKSTART.md) 生成配置。配置、凭据、个人会话、数据库和工单目录存放于仓库外或忽略目录。

| 字段 | 用途 |
| --- | --- |
| `cwd` | 固定的绝对工作目录 |
| `ompRouter` | OMP 可执行文件绝对路径和可选参数组成的数组。Gateway 追加无工具、无会话的打印模式参数，通过标准输入提供提示 |
| `router` | 自定义 JSON Router 命令数组。与 `ompRouter` 二选一 |
| `worker` | OMP 命令数组，包括 `--extension` 和扩展绝对路径。与 Router 同时配置时开启自动分派 |
| `developmentWorker` | 可选的实施 Worker 命令。本人明确授予实施并测试、Router 选择实施且此命令已配置时才使用 |
| `activation` | 可选。Gateway 的绝对路径和 `activate` 组成的数组。手开 OMP 前设置 `OMP_WORKBENCH_GATEWAY_EXE` 为同一绝对路径，供扩展核对后调用前置助手 |
| `newConsole` | Windows 默认创建自己的原生控制台。无界面测试进程可设为 `false` |
| `ownedConsoleJob` | 可选。隔离的原生 Windows Worker 可启用受管进程树，平台确认原树已退场后可回收重启前的名额。适用于独立运行环境 |

可运行的隔离配置及回环模型见 [原生联测](../../tests/omp-integrated.mjs)。Router 是按需启动的无工具 OMP，读取所选 Harness，在已授予的范围里建议调研、实施或澄清。澄清显示在「待我处理」，收到答复后恢复分派的流程留待实现。合成原生调研 Worker 使用原生 ask 和报告工具。实际工具能力由运行配置提供。实施工单须通过独立验收才可交付。

## 接口与状态

| 接口 | 本轮语义 |
| --- | --- |
| `POST /v2/inbox`、`GET /v2/receipts/{id}` | 来源凭据，事务写入请求、卡片和回执 |
| `POST /v2/owner/inbox`、`GET /v2/owner/receipts/{id}` | 本人控制凭据。原始委托、范围和是否暂缓随回执一起持久化 |
| `GET /v2/snapshot` | 控制凭据，一致快照。GPUI 校验协议版本，异步轮询，断线保留上次数据和时间并禁用控制 |
| `POST /v2/session/bind`、`report`、`questions` | 手开本人使用控制凭据，受管运行使用本次启动凭据。心跳确认活会话。讨论与两种原生交互分别记账 |
| `POST /v2/questions/{id}/open` | 核对问题版本、会话、进程实例和原生分支节点。同一目标的并发请求合并。打开结果与作答独立 |
| `POST /v2/questions/{id}/transfer` | 只转交指定讨论问题，由接收会话建立新版本的分支节点。其他问题和原生交互留在各自当前会话 |
| `POST /v2/tickets/{id}/stop` | 立即入库并禁止新派工。请求结束本 Gateway 持有的受管进程，确认退出后释放名额。手开 TUI 仍由本人控制 |
| `POST /v2/tickets/{id}/execution-gate`、`POST /v2/tickets/{id}/tags` | 暂停与恢复按工单版本校验。标签用独立版本保存，避免执行状态变化干扰编辑 |
| `GET /v2/execution-limit`、`POST /v2/execution-limit` | 读取或更新持久化受管名额。初次启动从 `OMP_WORKBENCH_LIMIT` 设定。降低限额等待现有占用自然退场 |

工单关联多个会话。每个会话可登记多项独立问题。执行和等待按会话保存，卡片分行汇总，标签按完整值做交集筛选。原生表单记为一次交互，字段数与结果另存。超时、取消、无效和审批拒绝不会处理已登记的讨论或改变授权。

## 复验

~~~powershell
python tests/gateway_e2e.py gateway/target/debug/omp-workbench-gateway.exe
python -B tests/commission_e2e.py gateway/target/debug/omp-workbench-gateway.exe
python -B tests/execution_limit_e2e.py gateway/target/debug/omp-workbench-gateway.exe
cargo test --locked --manifest-path gateway/Cargo.toml
cargo test --locked --manifest-path board/Cargo.toml
npm install --prefix .runtime --no-save --package-lock=false @oh-my-pi/pi-coding-agent@19.2.1 bun@1.4.4
.runtime/node_modules/bun/bin/bun.exe tests/omp-native.mjs .runtime/node_modules
.runtime/node_modules/bun/bin/bun.exe tests/omp-integrated.mjs .runtime/node_modules
.runtime/node_modules/bun/bin/bun.exe tests/omp-integrated.mjs .runtime/node_modules --restart-manual
.runtime/node_modules/bun/bin/bun.exe tests/omp-integrated.mjs .runtime/node_modules --restart-owned
.runtime/node_modules/bun/bin/bun.exe tests/omp-integrated.mjs .runtime/node_modules --dispatch-owner
.runtime/node_modules/bun/bin/bun.exe tests/omp-approval-stop.mjs .runtime/node_modules
~~~

给 Gateway 黑盒命令加上 `--legacy-gateway <旧版可执行文件>` 可复验接管实际写入的未版本化数据库并保留回执。装有 Python Pillow、可创建 Win32 私有桌面的 Windows 环境可执行 `python -B tests/board_window_smoke.py`。加上 `--native` 可复验真实 GPUI 到真实 OMP ConPTY 的点击链路。截图写入忽略目录。
加上 `--controls` 可复验 GPUI 暂停与继续、调整名额和标签编辑。

真实手开的 TUI 已验证暂缓时零派工。还用 V1 发布版本实际建库，升级到 V4 后保留原回执、去重结果与历史委托范围。

| 实测 | 结果 |
| --- | --- |
| Gateway 黑盒，12 项通过 | 并发重投只入一单，凭据相互隔离。A 执行与 B 等待分别保留。双击只发一次激活。旧会话和错节点无法处理交接后的问题。满额时继续收件、查询和叫停。强退 Gateway 后保留未答与未知名额。手开会话显式停用后，旧实例心跳在重启后仍返回 409。Refinery 验证覆盖实际旧版数据库接管、重复启动、拒绝未知 schema 和错误迁移历史。Rust 单测确认升级失败时基线登记和 schema 修改一起回滚 |
| 真实 GPUI + 真实 Gateway | Windows 私有桌面验证关窗收件、重开、同目录双会话详情、双击本机入口与界面叫停。同一窗口断线后保留所选工单及待答，遇不兼容协议时禁用操作，夹具未收到控制请求。Gateway 在相同地址恢复后，等待会话验证在线才恢复定位。B 重新绑定后只启用 B 的入口，正确发送当前实例、问题和版本，重投未重新派工。激活目标由合成适配器记录 |
| 真实 GPUI + 真实 Gateway + OMP ConPTY | 同目录 A 有两题，B 有一题。点击 B 后，原生 OMP 入口只收到 B 的准确问题、会话和版本，核对后提示手切窗口。三个问题都保留，两个原生会话仍可使用 |
| 真实 Gateway + OMP | 同一合成原文在修改 Router 的隔离 AGENTS 前后得到调研与澄清两种处置。受管 Worker 在原生 TUI 提问，实际切到经典控制台前台，并在名额为 1 时被叫停。两个同目录手开 ConPTY 验证旧版本 409、B 接收交接并回答、A 原生提交表单后继续且另一讨论仍保留。手开 ConPTY 核验成功后提示手切 |
| Gateway 重启 + 两个真实手开 TUI | 原生 TUI 保持运行。Gateway 在同一地址重启后，两会话通过原实例的心跳自动恢复在线，保留工单、问题及版本。之后直接在原窗口验证了交接、版本检查和原生作答 |
| 原生能力对照 | 普通与受管 OMP 均加载合成 Skill，能查回相同的 Mnemopi 记忆，原生工具清单及写入审批拒绝一致。另验带默认值的原生表单超时不确认业务决定。两组均用同一隔离配置和脚本模型 |
| 原生审批期间叫停 | 真实受管 OMP 的写入审批占用唯一名额，Gateway 仍可收件、重投去重和查询。叫停后，独立进程句柄确认后续 Router 发出模型请求时原 Worker 已退出。待批项保留在停止历史，合成写入未发生 |
| 委托、监听器与限额 | 同一电子钱包验收文本对照调研、实施、暂缓和本人恢复。独立本机监听器验证认证、原号重投与异文冲突。实现测试夹具使用单独 Worker 入口，自报无法交付。限额 4 降为 1 时已有运行继续，调高后排队工单获准，设置跨重启保留 |
| 隔离 Windows 进程树 | 真实 OMP 待答及夹具子进程在同一独立 Job。强退 Gateway，确认两者均退出后在原地址释放唯一名额。旧卡保留待答及未确认结果，重复投递没有再执行原任务 |
| 真实 GPUI 控制 | 同一看板窗口实测暂停与恢复、名额 1→2→1、输入中文字符后新增改名删除标签。原号投递不恢复已删除标签。系统中文输入法候选窗待验证 |

GPUI 实际点击已到达正确的原生 ConPTY 会话。经典控制台切到前台仍由 Gateway 接口单独验证，GPUI 到经典控制台前台的整链结果待工作机验证。当前叫停针对 Gateway 持有的进程，派生进程和已发起工具动作需核对现场。已有讨论与原生表单合并提醒、断线期间完成的原生表单或审批状态同步待复验。

经典控制台在恢复或置前请求后，会短时观察同一原生窗口是否已恢复并处于前台。返回成功前再次核对原待答所在分支。Windows 的跨线程前台切换可异步完成，隐藏 ConPTY 保留手切提示。[Windows 前台切换说明](https://devblogs.microsoft.com/oldnewthing/20161118-00/?p=94745) · [ConPTY 的 GetConsoleWindow 行为](https://learn.microsoft.com/en-us/windows/console/getconsolewindow)

## 本轮取舍

- Minimalist 与 QA 优先验证单一写入者、事务去重和首条可运行链路。Visionary 与 TL 要求先持久预约名额，按实际退出释放，并显式保留未知状态。采用快照轮询及单条默认 Router → Worker 路径，数据允许同单多会话。
- UX 保留三列、一单一卡、详情分会话及原生作答。入口只按当前问题绑定定位。Windows Terminal 和隐藏 ConPTY 可能没有可见的附属控制台， 核验后提示手切，保留原待答。工作机出现可靠跨重启接续需求且身份复核通过后，再引入持久终端宿主。
- 当前还需验证任意手开窗口前置、整机重启、未知执行核销、个人真实能力、真实模型分派、Project Policy 调度和跨分支交接依据。桌面通知、续办事件、多 Worker 自动调度和外部协作流程留待后续增量。
