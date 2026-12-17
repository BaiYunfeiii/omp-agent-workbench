# 待我处理 · 直接和 Agent 说，卡片跟着走

2026-12-17 · B094 · v0.1.9 UX 走查与交互提案 · 后续已在 v0.1.10 实现，见[实际操作和边界](../../releases/terminal-conversations.md)

**[试用交互稿](feedback.html)**　先在模拟终端发一条评审意见，等 Agent 交回新版后点「完成」。从已结束的卡片打开会话，先看看记录，再发一个新要求。演示把终端与看板放在一起便于观察，实际建议继续使用原生 OMP TUI。演示中的消息和处理时间均为模拟。

**v0.1.10 后续走查**　[从提交到重开，哪些事还在由工作台决定](workflow-audit.md)。包括提问被当作交付、追问被记作退改、暂停后无法重开，以及部署回执和故障恢复。结论与原交互稿分开记录。

## 一件事，一张卡，一段对话

本人希望直接在 Agent 终端里回答、追问、评审或要求返工。**说什么交给 Agent 理解，卡片根据会话实际进展移动，完成由本人决定。** 不再为每一种反馈设计不同的输入框。

- **打开会话**　在线就聚焦原终端，进程已退出就按原 session ID 恢复到等待输入。人已在 TUI 时直接说，无须先点卡片。
- **完成**　有可验收的本轮成果时，卡片提供这个按钮。本人点击后进入「已结束」，保留任务、对话关联和本次验收记录。受管进程安全退出，释放名额。若未能正常退出，显示实际占用和处理入口。

| 发生了什么 | 原卡怎么变 |
| --- | --- |
| Agent 提问、需要本人审批、交回成果或遇到需要本人解决的问题 | 待我处理，显示当前问题或本轮成果 |
| 在终端里查看记录、打草稿、取消输入或仅关闭查看窗口 | 列保持不变。不会提交、验收、重开或重放旧任务 |
| 原会话接纳了本人发给 Agent 的新消息 | 本轮普通待答或待评审让位给新一轮，原卡自动进「进行中」。若消息还在队列，显示「等待处理」，真正开始后显示「正在执行」 |
| Agent 发来新版结果 | 回到「待我处理」。上一版和历史评审留在同一任务里，再由本人决定是否完成 |
| 本人点「完成」 | 进入「已结束」。Agent 的完成声明、验证通过和终端退出都不能代替这次决定 |
| 从已完成卡打开原会话 | 保持「已结束」。**发送新要求后**才重开原卡，沿用原会话并保留上次完成记录。新一轮仍需本人点「完成」 |

如果还有别的会话、别的问题或原生审批明确等本人处理，只解除本次能确定的待办。卡片显示「此会话已继续，另有待处理事项」。多目标时才让人选。原生表单和审批仍在 OMP 里完成。说一句「好」不会代替点击完成。终止、归档和移入回收站不按已完成处理。

## 为什么 v0.1.9 会感觉不顺

UX 独立走查后，用 Windows x64 发布包、临时项目和测试库复验。涉及模型的测试只用本机模拟服务，未读取个人会话。

| 实际发现 | 对使用者的影响 |
| --- | --- |
| **点「去回答」，Agent 看见了，卡却还在等。** 在受管主会话登记一个文字讨论，按[终端测试](https://github.com/BaiYunfeiii/omp-agent-workbench/blob/v0.1.9/tests/terminal_window_smoke.py#L118)的方式接入，直接在真实 OMP 19.2.1 中输入样例答复。回环模型收到后约两秒，同一题仍待答。显式关联问题和版本后，待答数才降为零 | [打开接口](https://github.com/BaiYunfeiii/omp-agent-workbench/blob/v0.1.9/gateway/src/api.rs#L970)只定位。[当前命令](https://github.com/BaiYunfeiii/omp-agent-workbench/blob/v0.1.9/omp/workbench.ts#L772)先登记已答再调用发送，不能用问题消失证明消息送达。另一个[已保存会话的回复入口](https://github.com/BaiYunfeiii/omp-agent-workbench/blob/v0.1.9/board/src/library.rs#L543)却需要在看板输入。相同意图有两套用法 |
| **发回修改可以成功，但会重新派工。** 在[验收窗口联测](https://github.com/BaiYunfeiii/omp-agent-workbench/blob/v0.1.9/tests/owner_window_smoke.py#L15)的临时变体中，分别在写意见之前和写意见期间允许测试 Worker 自行退出，再实际点击提交。两次都保留了旧版，意见都进入了新一轮请求，同一工单有两个会话 | [看板任务会重新排队，手开任务只记录意见](https://github.com/BaiYunfeiii/omp-agent-workbench/blob/v0.1.9/gateway/src/store/review.rs#L389)。用户想接着聊时很难预料上下文由谁接手 |
| **点「只结束会话」会清掉没发的意见。** 实测按 Esc 再打开仍有原稿，但中间点过「只结束会话」后再打开，原稿变空，提交时被要求重新填写。正常自行退出未复现这个问题 | [成功的 Review 操作](https://github.com/BaiYunfeiii/omp-agent-workbench/blob/v0.1.9/board/src/main.rs#L832)调用[整卡清理](https://github.com/BaiYunfeiii/omp-agent-workbench/blob/v0.1.9/board/src/workflow.rs#L62)。另有[已保存会话共用输入框](https://github.com/BaiYunfeiii/omp-agent-workbench/blob/v0.1.9/board/src/workflow.rs#L350)的切卡丢稿风险，后者只做代码核对 |
| **卡片状态不足以表示对话进度。** 已保存问题的回复先[进入队列](https://github.com/BaiYunfeiii/omp-agent-workbench/blob/v0.1.9/gateway/src/store/handoff.rs#L225)，[确认入会话](https://github.com/BaiYunfeiii/omp-agent-workbench/blob/v0.1.9/gateway/src/store/handoff.rs#L342)才结清原题。界面[清除临时提示](https://github.com/BaiYunfeiii/omp-agent-workbench/blob/v0.1.9/board/src/main.rs#L846)后依赖快照，可能同时显示原问题、已断开和正在恢复 | 区分「已排队」「正在执行」「待核对」。送达不明时保留线索，查同一次回复，不自动重发 |

**v0.1.9 临时用法。** 已登记且在线的普通文字讨论，可在目标终端输入 `/workbench pending`，核对具体问题后使用 `/workbench resolve <问题ID> <版本号> <答复>`。该命令会把答复再发到会话中，已经说过的操作要求不要重复发送。原生表单和审批照常在 OMP 处理。v0.1.9 已保存会话仍用「回复并继续」。若已写修改意见，请先提交再结束会话。

## 技术可行性和边界

**已实测的底层能力。** 临时观察扩展只记事件种类与样例标志。独立版 OMP 19.2.1 在用户直接发送时出现 `input(interactive)`、`before_agent_start`、`agent_start`、用户消息的 `message_end`。工作台自动发出的首条委托显示为 agent 来源。另用 npm 版 OMP 19.2.1 的[隔离终端](https://github.com/BaiYunfeiii/omp-agent-workbench/blob/v0.1.9/experiments/terminal/fixture.mjs#L68)退出后，按原 ID 启动新进程。只打开和输入未发送草稿期间都没有新模型请求。按回车后，新请求包含原要求和此前答复。**这验证了 OMP 能恢复历史，v0.1.9 正式工作台还没有完成后重开的流程。**

**建议的实现。** UX 和两位技术评审均建议由终端接收自然语言，由工作台记录状态。早先的卡内回复表单方案不再推进。让模型猜测是否完成可能误判评审意见，直接根据 busy 或 idle 挪卡也会把工具活动、短暂停顿误认成人的决定。

1. 只把确切绑定到本人此次交互、当前会话实例与分支的新用户消息作为继续处理的依据。输入意图可能被改写、取消或排队。结合入流回执、当前轮次和待答版本更新原卡。过滤草稿、命令、RPC、扩展注入、旧历史与工具结果。对已输入的消息不再调用第二次发送，也不额外派一个 Worker。只记录必要的事件引用，按同一事件去重，断线重连后核对。
2. 卡片跟随需要谁处理的事实。工作台已实现[等待优先的列判断](https://github.com/BaiYunfeiii/omp-agent-workbench/blob/v0.1.9/board/src/gateway.rs#L311)。新消息到达时要同步处理对应旧待办，避免刷新又弹回。提交新成果前仍保留未解决事项与[验证条件](https://github.com/BaiYunfeiii/omp-agent-workbench/blob/v0.1.9/gateway/src/store.rs#L1487)。仅有工具运行、一般等待或一轮短暂停顿不自动要求本人处理。
3. 已交付会话目前会[空闲后退出](https://github.com/BaiYunfeiii/omp-agent-workbench/blob/v0.1.9/omp/workbench.ts#L174)，且[交付后限制一般上报](https://github.com/BaiYunfeiii/omp-agent-workbench/blob/v0.1.9/gateway/src/store.rs#L1378)。建议在本人接入评审时暂停本轮自动退出，避免打字时关闭。已经退出则按需恢复，接入时只等本人输入，避开现有[认领后自动注入委托](https://github.com/BaiYunfeiii/omp-agent-workbench/blob/v0.1.9/omp/workbench.ts#L807)的路径。查看结束可再释放空闲进程，不要求整个会话常驻。
4. 本人完成绑定当时的成果版本。新一轮沿用原卡并独立记录，不反写旧验收。恢复前核实工作目录、原会话文件、分支、绑定、占用和配置。原会话无法核实，不静默新开或清掉完成记录。尚无 Worker 的分派澄清可保留「补充说明」作为例外。

**交互稿验证。** 在 335、390、770、900 和 1260 像素宽度检查布局，走过输入草稿、回答、评审、发出后移卡、再次交付、本人完成、重开原会话和保留完成记录。演示只表现单任务主路径。多会话、并发审批、换分支、断线、恢复失败和旧库兼容仍需在正式开发时分别验证。
