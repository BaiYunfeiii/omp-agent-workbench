# v0.1.10 工作流走查的复验依据

2026-12-17 · [走查结论](../../docs/poc/016-attention-feedback/workflow-audit.md) · 基线 [v0.1.10](https://github.com/BaiYunfeiii/omp-agent-workbench/releases/tag/v0.1.10)（`21e43f8`）。下列行号指向这一版。

**环境**　Windows x64 正式发布包，隔离项目、临时数据库及启动配置。终端组使用真实独立版 OMP 19.2.1、受管 PTY 和回环模拟模型，操作者输入测试使用独立桌面。接口组使用真实 Gateway 和测试用 Router、Worker、验证器。没有访问真实项目、个人会话或线上模型。采用临时测试副本；下文记录改动和观察值，未将旧行为固化为产品验收要求。

## 终端复验

以 [终端夹具](fixture.mjs) 和 [原生联测](../../tests/omp-integrated.mjs#L334) 为基础。用 `--package=<发布包目录> --omp=<独立版路径> --board-delivery`，保持原生扩展和 Gateway 不变。每组使用新的临时目录。只改模拟模型的响应和断言，在测试脚本调用验收接口之前读取快照。

| 用例 | 复跑时的改动 | 实际结果 |
| --- | --- | --- |
| 正常交付 | 原样返回 `workbench_report(deliver)`。后台空闲退出后验收 | 未暂停，验收前后都有 `reopen` |
| 运行中暂停 | 收到首个 Worker 模型请求后先暂不返回。以当前版本发送 `POST /v2/tickets/{id}/execution-gate`，令 `paused=true`。收到 204 再返回正常交付 | 退出后 `delivered`、`paused=true`，无 `reopen`。用当前版本取消暂停返回 409。验收成功后再试仍为 409，仍无 `reopen` |
| 直接提问 | 把[明确交付](../../tests/omp-integrated.mjs#L176)换成 `Which format do you prefer, PDF or HTML?` 的普通最终文本，结束原因 `stop` | 问句原样成为 `delivery.summary`，`decision=null`，待答 0，运行进程 0，可重开 |
| 先登记等待 | 调 `workbench_report(waiting)`，摘要为 `Awaiting format choice`，再答相同英文问句 | 最终文本返回约 2.9 秒后，`working`，待答 0，活动会话 1，`canSave=false`，无交付 |
| 先登记讨论 | 调 `workbench_report(discussion)`，摘要为同一问句，再答同一句 | 同一观察窗口内 `working`，待答 1，活动会话 1，`canSave=true`，无交付。按待答优先进入「待我处理」 |
| 只追问原因 | 用[隔离窗口驱动](../../tests/terminal_window_smoke.py#L271)的 `--follow`，把测试模型和驱动中的 `myreview` 换成 `why`，完成第二版，再打开并发一条新要求 | 历史从新到旧为 `null / accept / revise`。第一版无显式修改意见。模型只收到一次追问，上一次验收未被改写 |

[普通最终文本的上报](../../omp/workbench.ts#L299)和[显式等待](../../omp/workbench.ts#L812)决定交付与否。[分列](../../board/src/gateway.rs#L378)和[标题](../../board/src/gateway.rs#L531)由快照推导，以上结果不代表逐个截图验证了所有按钮。早期的“已交付，等待会话退出”仍在底层字符串中，正常待验收卡有更优先的标题，没有把它计作当前界面复现。

[暂停开关](../../gateway/src/store.rs#L687)拒绝已交付状态，[恢复资格](../../gateway/src/store/conversation.rs#L52)又要求未暂停。确认过的用户消息会将旧版未验收成果[统一写为退改](../../gateway/src/store/conversation.rs#L494)，[历史页](../../board/src/workflow.rs#L1195)再显示「已要求修改」。

## 接口复验

使用 [BoardTasks](../../tests/board_tasks_e2e.py#L40) 和 [Review](../../tests/owner_review_e2e.py#L55) 创建临时任务。表中涉及界面文字的地方以按钮源码核对，执行相应后台操作。未操作日常使用的看板。

| 条件 | 观察结果与原因 |
| --- | --- |
| 只保留 `boardWorker`，移除 `router` 和通用 `worker`，设置好目录再提交 | `dispatch=false`、`sessions=false`，卡为 `queued + paused`。主 Worker 本身并未回退到旧 Worker。[启用条件及 CLI 来源](../../gateway/src/launch.rs#L293)和[终端托管条件](../../gateway/src/launch.rs#L254)仍依赖旧配置 |
| 同样两张未启动的独立卡，两端都可取消 | [卡面](../../board/src/workflow.rs#L461)确认后向 `visibility` 提交 `cancel`，结果 `stopped + trash`。[详情](../../board/src/main.rs#L1909)调 `stop`，结果 `stopped + board`。两者均未运行 |
| [测试 Worker 保持在线](../../tests/owner_review_e2e.py#L35)，先暂停再继续 | 同一 Worker 读取 `/v2/session/context` 依次为 200、409、200。[上下文查询](../../gateway/src/store.rs#L845)与[初次认领](../../gateway/src/store/board.rs#L118)都检查暂停。启动时恰好暂停的竞态只做了代码核对 |
| 初次 Router 建议实施，未配置验证器；再从原卡补充 | 首次 `implement → clarify`。用[固定匹配测试 Router](../../tests/board_tasks_e2e.py#L15)追加明确要求验证的文字，再分派变成 `dispatch`，普通提交获准，`verified=false`，仍未本人验收。第二次分类由测试替身刻意改变，只证明系统没有独立保留这次被拦下的验证意图，不能推断真实模型发生频率。[转换逻辑](../../gateway/src/launch.rs#L982) |
| 不提供可恢复的会话文件，正常交付退出后从旧入口提交 `revise` | 同一工单 2 次分派、2 个不同的会话 ID，均未传 `--resume`。手动关联的任务走另一条分支，仅在原卡记录意见。[入口](../../board/src/workflow.rs#L955)和[处理](../../gateway/src/store/review.rs#L402) |
| 测试 Worker 成功认领后以退出码 9 退出，检查目录后提交核对 | 核对返回 204，卡仍为 `failed`。后台写入“已核对在途资源，等待明确续办”，`canRetry=false`，无 `reopen`。并非所有启动前失败都不可重试。[核对](../../gateway/src/store.rs#L736)和[重试条件](../../gateway/src/store/review.rs#L173) |

### 验证与部署

在看板测试配置加入[测试实施与验证命令](../../tests/verification_e2e.py#L140)，提交 `Implement and verify`。测试 Worker 仍经 `/v2/board/claim` 认领。验证交接用 `basis(1)`；发生修复时换成 `basis(2)`。记录交接状态、会话 ID、启动参数、验证次数与部署回执。

- **修复**　使用 `repair` 场景，不等待部署。首次发现可修复缺陷，第二次通过。收到两次交接 204，运行两次验证。Router 1 次，主会话 2 个，均未传 `--resume`。最终交付待验收。[分支](../../gateway/src/store.rs#L2691)回到 `ready`，此前的[接续标识](../../gateway/src/store/board.rs#L138)已清空。
- **等待部署**　设置 `waitForDeployment=true`，附一分钟后的 `reviewAtMs` 得到 409。去掉复查时间重新交接得到 204。进程退出后，用测试来源凭据提交[完全匹配的部署事件](../../tests/deployment_e2e.py#L27)。回执为 `observed`，卡仍为 `waiting_deployment`，未发起验证。检查[看板存储](../../gateway/src/store/board.rs#L472)、[交接](../../gateway/src/store.rs#L1099)、[复查](../../gateway/src/deployment_review.rs#L32)和[部署回执](../../gateway/src/deployment_events.rs#L136)，看板单落库是 `manual`，前者允许看板验证标记，后两者只认 `implement`。原有明确实施委托的对照用例通过。
- **验证范围**　看板任务[写入验证要求](../../gateway/src/store.rs#L2340)后，[重新打开仍会读取](../../gateway/src/store/board.rs#L152)。后续新一轮是否应当继续验证取决于原授权和项目约定。这一点只核对了代码，未更改任何规则。

## 其余代码核对

- 新建和指定会话都[先入队](../../gateway/src/store/board.rs#L423)，[取队列时分派](../../gateway/src/store.rs#L1881)，[补充也重新排队](../../gateway/src/store/board.rs#L448)。接管未完成时，[唯一关联](../../gateway/migrations/V14__board_tasks.sql#L24)可能与[再次选择的限制](../../gateway/src/store/board.rs#L358)共同阻塞。需要专门复验启动前退出，不能据此判定出现过数据丢失。
- [子任务让位后汇合](../../gateway/src/store.rs#L2572)会重新调度。工作台安排的[看板子任务](../../gateway/src/child_work.rs#L67)仍限调研，和 OMP 主会话的工具、原生子 Agent 分开。不要把旧通用 Worker 的能力直接套到主会话，也不要默认扩大外部或子任务授权。
- [旧回复路径](../../gateway/src/api.rs#L161)、[手动委托命令](../../omp/workbench.ts#L898)、[显式答复](../../omp/workbench.ts#L976)仍有代码。没有以此断言当前默认界面仍提供这些入口。[只结束会话等操作](../../board/src/workflow.rs#L849)与[升级前排队保护](../../gateway/src/store.rs#L426)需分别处理。
- 对照测试使用发布版 Gateway，8 组共 47 个用例通过，涵盖 `board_tasks` 9、`owner_review` 11、`conversation` 6、`verification` 7、`same_ticket_work` 4、`commission` 5、`deployment` 4、`deployment_review` 1。测试脚本位于 [tests](../../tests/)，文件名以 `_e2e.py` 结尾。旧库对照分别使用 v0.1.5 和 v0.1.9。既有测试覆盖原定行为，不能据此排除上述组合问题。

## 工单归属对照

2026-12-17 · [B063 交互稿](../../docs/poc/016-attention-feedback/README.md#统一路由与一单一卡)。用 v0.1.10 正式 Gateway 和隔离临时库对照现状。以下三组操作分别用新的临时目录，不需要个人配置。代派工的测试入口使用固定响应。

| 对照 | 复跑方法 | v0.1.10 实测 |
| --- | --- | --- |
| 两个已绑定会话 | 在 [GatewayE2E](../../tests/gateway_e2e.py#L242) 临时库中先 `bind()`，再 `bind(ticket_id=第一张工单的编号)`。两个会话分别上报一个不同节点的 `discussion` 问题。通过 `/v2/session/turn` 只回答第一题，再重启 Gateway | 起初 1 张卡、2 个会话、2 个待答。回复后 1 张卡、2 个会话、1 个待答。重启后这三个数保持不变。这里只检查归属和数量，没有模拟进程接回 |
| 两次从看板发起 | 使用 [BoardTasks](../../tests/board_tasks_e2e.py#L40) 启动测试 Router 和 Worker。向 `/v2/board/submit` 提交 `WK-482: check order export`，原样重投，再用新 `eventId` 发送相同文字 | 原样重投得到原回执。两次不同投递共 2 张卡，Router 和 Worker 各运行 2 次。正文相同不构成可信工单关联 |
| 外部来件 | 在未启动派工的 Gateway 上通过 [inbox](../../tests/gateway_e2e.py#L236) 发送相同文字、标签与引用。重复第一条，再以不同投递编号发送一次 | 相同编号同文复用回执，换编号后得到第 2 张卡。说明仅靠投递去重无法判断跨消息的工单归属 |

另复跑 [单题与验收保护](../../tests/conversation_e2e.py#L17) 两例、[原卡澄清](../../tests/board_tasks_e2e.py#L210) 一例和[同单子工作](../../tests/same_ticket_work_e2e.py) 四例，均通过。上面三组与这七例共十项。这些测试不证明正式版已具备跨请求推荐能力。
