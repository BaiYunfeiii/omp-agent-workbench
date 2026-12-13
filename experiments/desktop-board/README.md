# 独立看板实验

[PoC 010 结论及限制](../../docs/poc/010-desktop-board/README.md) · [共享场景](board.json) · [Rust](src/main.rs) · [React](web/main.jsx)

这是一组 Windows x64 的离线实验。两个窗口都显示同一份合成数据，没有登录、外部监听器、真实终端、模型调用和持久化。首版的实际答复路径仍以[原生 TUI 方案](../../docs/mvp.md#在哪里答复)为准。

## 两分钟试用

1. 双击原生版 `omp-board.exe`，或用浏览器打开 `board.html`。初始暂停。「待我处理」5 件、「进行中」10 件（含 5 件等待）、「已交付」5 件。在 1366 × 768 逻辑内容区内，初始每列完整显示五张，滚动中列可看其余五张。
2. 点击首卡「支付回调去重与异常金额复核」。P1、P2 分别有待答入口，P3 执行中，P4 等 CI。依次点「去会话 P1」和「模拟已回复」，P1 回到执行中，P2 仍待答。两项都处理后卡片移到「进行中」。可按任意顺序体验。单纯预览不改变状态。点「重置」后，点击第二张卡的「ID-001」标签，剩下 3 张相关卡。再选「订单」，只剩 1 张。点击「清空」。
3. 打开「订单取消时限」，点 B 看试验结果。C 已创建，当前按钮仍是「去会话 A」。按「演示交接」原地进入 02/09，选中 C 查看收到的材料。再点 A 或 B，顶部「去会话 C」始终预览 C。到 07/09 时回到同一张卡，可看到 D 的独立复测。
4. 想看过期提示，先重置，再按「自动演示」，3 秒内打开同一张卡及「去会话 A」。等待转交发生，旧预览提示失效。返回详情核对新目标。也可以保持预览跨过一整轮。
5. 自动演示期间最小化，稍后恢复，核对筛选和最新状态。自动演示每 3 秒前进，9 帧循环。手动下一步会暂停播放。「重置」清除选择并返回首帧。

**演练 MR !42。** 关注「进行中」第一张「退款状态同步」，按三次下一步到第 4 帧，卡片因临近转测需要协调而进入「待我处理」第三张。第 5 帧本人已协调，卡回到「进行中」等待合并，第 6 帧等部署，第 7 帧核对版本后解除等待。场景数据预先提供 Agent 的判断。两端只展示结果，不能由此推断已接入真实判断或后台定时器。

**交互约定。** 桌面列头固定，每列单独滚动。重置时三列回到顶部。并行卡片从上到下展示标题、待定事项、执行与等待状态、标签与会话数。两项都回复后收起待定事项行。状态和会话数不参与标签筛选。原生和网页共享 `icons/` 的本地图标及同一份场景数据。网页宽度 720px 及以下按列依次堆叠。

**详情直达。** 网页地址尾部添加 `#parallel` 直达「支付回调去重与异常金额复核」，`#handover` 或 `#fork` 直达 02/09 的 C 或 B。普通入口仍显示首帧看板。两端共用 `sessions` 演示数据，最多四个会话。重置、重新启动或重新加载恢复初始状态。

- [并行示例](../../docs/poc/010-desktop-board/README.md#同一工单的并行会话)用 `parallel` 选择固定分组布局。每个会话分别记录 `status`、`summary` 和可选的版本化 `question`。演练只更新匹配工单、会话和问题版本的条目。一次回复模拟该会话本次待办已经解决，跨帧保留。没有真实 TUI 输入。
- [交接示例](../../docs/poc/010-desktop-board/README.md#同一工单的会话脉络)使用单一当前入口 `session`，`from` 和 `kind` 描述来源，`status` 说明交接或采纳情况。两个示例还未合在同一张卡里。

## 构建

仓库根目录运行，使用 Rust MSVC 工具链、Visual Studio C++ 工具和 Windows SDK、Node.js 22 及已安装的项目依赖。锁定普通 GPUI 0.2.2，未引入 Jcode 的自定义分支。首次构建需下载 Cargo 依赖。

```powershell
$env:CARGO_TARGET_DIR = Join-Path $PWD '.runtime/gui-lab/target'
cargo build --release --locked --manifest-path experiments/desktop-board/Cargo.toml
cargo test --release --locked --manifest-path experiments/desktop-board/Cargo.toml
node experiments/desktop-board/web/build.mjs
python -B experiments/desktop-board/package.py --demo-only
```

可执行文件在 `.runtime/gui-lab/target/release/omp-board.exe`，已嵌入样本数据。React 单文件在 `.runtime/gui-lab/board.html`，使用项目 Vite 与 React 生产构建。无需启动开发服务器。窗口由用户直接启动，关闭后退出。

## 验证与采样

要求本机 Chrome、64 位 Python 3.9+ 和允许创建私有 Win32 桌面的交互式登录环境。React 自检支持 `CHROME_PATH`；进程组测量允许 `--chrome`。不要在受限服务会话里将启动失败记成零占用。

```powershell
node experiments/desktop-board/web/check.mjs
python -B experiments/desktop-board/native-check.py --small
```

如需对当前版本重新采集性能，再独立执行以下命令。三列演练包写入 `dist/OMP-Board-3col-win-x64.zip`，不混入旧版性能记录。省略 `--demo-only` 的实测打包仍要求本地两组样本的哈希匹配当前构建。

```powershell
python -B experiments/desktop-board/measure.py --rounds 4 --gpu --screenshot
python -B experiments/desktop-board/measure.py --rounds 2 --idle-seconds 30 --settle-seconds 60 --gpu
python -B experiments/desktop-board/summarize.py .runtime/gui-lab
python -B experiments/desktop-board/package.py
```

- Rust 单测覆盖数据、精确标签交集、循环转交失效。原生点击脚本向测试进程自己的窗口发消息，读取测试专用标题及截图。坐标按 1366 × 768 逻辑像素、当前显示缩放换算。Web 自检用无头 Chrome 和虚拟时钟，另用有窗口的进程组实验检查真正的最小化与恢复。
- 进程组实验不切换用户的输入桌面。每次新建私有桌面和 Job，Chrome 使用独立临时配置。测试结束先正常关窗，再清理该 Job 残留的测试进程。脚本只将合成界面与测量结果写入 `.runtime/gui-lab`。
- `OMP_BOARD_CHECK=1` 仅供原生点击自检。Rust 的 `OMP_BOARD_BENCH=1` 和网页的 `#bench` 用于加速回放，先预留 4 秒，再每 500 ms 推进一次。标题序号用于验证同一负载和恢复后的追平。无更新长窗使用普通暂停状态，不启用这些标记。
- 可用 `--only gpui` 或 `--only react` 单独诊断。字段 `matched`、活动阶段标记与恢复序号不合预期时不能混入同屏对照。`--gpu` 计数器不可用时记录原因，不能填零。

- `summarize.py` 省略目录时核对仓库中本次样本。校验两端窗口尺寸、构建指纹、活动序号和恢复后的进度。`package.py` 核对实测构建哈希后，将两端产物、演练说明、可离线查看的结果、原始样本与校验清单打包到 `dist/OMP-Board-PoC-win-x64.zip`。生成目录与 ZIP 作为本机交付物，不向仓库提交编译器或依赖缓存。

**运行环境。** 本机构建使用 Windows x64、Rust 1.100.1 MSVC、GPUI 0.2.2。Rust 编译器报告间接依赖 `proc-macro-error2 2.0.1` 有未来兼容性警告，本次构建和验证通过。EXE 未签名，依赖 Windows 图形支持及 VC 运行库，尚未在干净系统验证。源码只用于可行性验证，未集成真实 OMP。
