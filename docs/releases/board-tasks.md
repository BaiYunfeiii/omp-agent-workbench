# OMP 工作台 · Windows x64 · 本地构建

2026-12-14 · B075–B079 · 托盘统一启动、看板交办、接续会话、默认工作目录与 OMP 原生工具。

## 从这里开始

1. 从旧版升级时，等受管任务结束，退出旧版 Gateway 和看板，**备份数据库**（默认在 `%LOCALAPPDATA%\OMP-Agent-Workbench\workbench.sqlite`）。v0.1.3 和本次构建同用 V14，只有更早的数据库才会升级。完整解压到新文件夹，保留 `app` 目录。
2. 双击顶层的 **`omp-workbench.exe`**。右下角出现工作台图标，Gateway 在后台启动，确认监听成功后自动打开看板。重复双击会打开已有实例的看板。
3. 左键图标可打开或恢复看板。右键图标可看 Gateway 和看板的状态、进程号、监听端口及受管名额，并可单独启停或重启。找不到图标时展开任务栏的隐藏图标。

**关看板**只关窗口和看板进程，Gateway 继续收件。**右键 → 退出工作台**并确认后，托盘、Gateway、看板和本次启动的受管进程都会结束。未提交的草稿会丢失，运行中的工作会被中断，请先保存。已收件的排队工单保留，已执行的操作不会撤销。单独停止或重启 Gateway 时，如果有受管运行或占用仍待核对，会拒绝该操作。独立启动的其他程序不受托盘控制。

## 目录与提交

工作台默认只收件。配置过自动派工的终端请先检查 `OMP_WORKBENCH_LAUNCH`。

- 在「设置」中点「选择文件夹」，保存一个默认工作目录。可以是仓库，也可以是多个仓库的共同父目录。单独保存目录不会启用派工。
- 点「＋ 新建任务」，写下要求，可换行、粘贴，按 Ctrl+Enter 或点「提交任务」。工作目录旁可选「仅本次更换」和「恢复默认」。目录和任务类型无需逐单填写。
- 如未开启派工，新单暂缓。稍后用可信派工配置启动同一个 Gateway 数据库，核对工单目录后点「继续原委托」。目录不在允许范围时不启动。设置变化不会迁移已受理的工作。
- 已开启 OMP 派工时，点「已有会话」选择最近的对话。在搜索框输入标题、路径或 ID，用方向键和 Enter 选取。也可粘贴完整 ID，再点「查找完整 ID」。选中后显示原目录并锁定。清除选择可恢复这次新办的目录。继续之前应在原窗口完成表单或审批，保存并正常退出。
- 已有一个可续的手开工单时沿用原卡。无关联时自动建单。正在执行、占用不明、已叫停或存在多张候选卡时先核对。Router 要求澄清时在原卡点「补充委托」。原生审批和问答仍在 OMP 中完成。

## 配置 OMP

**从 v0.1.3 切换时，需要生成新的启动文件。** 只替换程序会继续使用原配置。等任务结束，在托盘选择「退出工作台」，保留旧配置和数据库备份。在新版解压目录打开 PowerShell，执行以下命令。选择你信任的启动根目录，允许的子目录也能作为本次工作位置。不要把整个磁盘作为可信根。

~~~powershell
$exe = (Resolve-Path '.\app\omp-workbench-gateway.exe').Path
$root = (Resolve-Path -LiteralPath (Read-Host 'Trusted working directory')).Path
$omp = Get-Command omp -CommandType Application -ErrorAction SilentlyContinue |
    Where-Object { $_.Extension -in '.exe', '.cmd' } |
    Select-Object -First 1 -ExpandProperty Source
if (!$omp) { $omp = (Resolve-Path -LiteralPath (Read-Host 'Full path to omp.exe or npm omp.cmd')).Path }
$state = Join-Path $env:LOCALAPPDATA 'OMP-Agent-Workbench'
New-Item -ItemType Directory -Force -Path $state | Out-Null
$config = Join-Path $state ('board-' + [guid]::NewGuid().ToString('N') + '.json')
& $exe configure $config $root $omp
if ($LASTEXITCODE) { throw 'Could not generate launch configuration' }
$config
~~~

核对生成文件中的程序、目录和扩展位置。**新配置会继承本机 OMP 的审批策略。若本机允许免审，写文件或运行命令也可能直接执行。** 使用自定义项目或独立验证器时，先核对并保留自己的设置。下次沿用该文件时将 `$config` 设为其绝对路径。若托盘已运行，先「退出工作台」，再在同一终端运行以下命令。启动自动派工可能处理队列中已放行的委托，产生模型费用。

~~~powershell
$env:OMP_WORKBENCH_LAUNCH = $config
& .\omp-workbench.exe
~~~

入口会自动打开看板。启动配置从启动托盘的环境继承，托盘内重启 Gateway 会沿用该环境。原有启动文件若指向老版扩展，请重新生成。自动派工下，看板默认目录和临时目录必须在启动根目录或明确配置的项目内。用户设置仅指定进程起点，不能用来扩大工具权限。

## 看板工具与审批

- 新配置的 `boardWorker` 只在本人从看板发起的新建和接续主会话中使用。工作台不指定 `--tools`，也不追加 `--approval-mode`。实际工具取决于本机 OMP、目录、项目规则和当前环境。受限工具不会被强行启用。无需在看板逐项选择工具。
- 外部投递的调研 Worker 和看板派出的子工作仍使用原来的 `worker`。Router 只作判断。若 Router 判定需要实施和验证，仍须配置独立验证程序。配置不足会要求核对。普通任务的工具可用性不能代替本人的委托范围或验证结论。
- 旧文件未配置 `boardWorker` 时仍沿用旧 `worker`，v0.1.3 生成的默认命令会限制工具。旧自定义 `boardWorker` 继续追加 `always-ask`。自定义配置如需与本机一致，可将 `boardWorker` 设为原 `ompRouter` 命令数组加 `--extension` 和本包 `app/omp/workbench.ts` 的绝对路径，并在同一层加 `"boardInheritApproval": true`。保留原 `worker`。旧版 Gateway 无法读取新增字段。
- 配置切换不会自动更新已经启动的进程。绑定旧配置的排队任务需核对，切勿直接重复投递。会话被强制叫停后，若卡片显示工作树「占用待核对」，同一工作树的后续任务会等待。请先核查残留执行和文件变更。

## 本地数据

- 默认数据库为 `%LOCALAPPDATA%\OMP-Agent-Workbench\workbench.sqlite`。使用旧库前请在 Gateway 退出时备份数据库。本次没有新增迁移。回退到 v0.1.3 时退出工作台，切回该版程序和兼容的启动文件，继续使用当前 V14 库。回退到不支持 V14 的版本时才需要升级前的备份，另存当前数据库以免丢失新工单。
- 默认启动会将缺失的控制和来源凭据保存到当前 Windows 用户环境。同账号程序可以读取它们。看板对未确认的请求在同一用户目录的 `pending` 子目录临时保留明文委托和目标信息。请勿分享。异常退出后重新点「新建任务」核对原请求。若原请求未送达，核对会完成投递。
- 选取会话时查询本机 OMP 的元数据，不把历史对话全文存进工作台。启动时核对实际会话、目录、上次退出及写入结果。无法证明时保留待核对状态。已有会话应使用兼容的本机 OMP 配置与可持久化的原生日志。

## 验证范围

在临时数据库与独立 Windows 桌面验证了系统文件夹选择、默认设置、单次覆盖、中文输入、原卡路径和暂缓收件。对照目录变更、重启、路径消失、同号重投、澄清后同卡继续和 v0.1.2 数据库升级。真实 OMP 19.2.1 配合回环模拟模型验证了开启自动恢复时独立新办、按原会话接续、原历史保留和重投去重。没有改动个人设置或使用真实模型服务。未覆盖所有终端宿主、实际项目的独立验证服务和线上模型判断。

B079 用临时配置和本机模拟模型对照同目录会话。v0.1.3 生成的命令在新建和接续时都缺少 `read`、`glob`、`grep`、`bash`。新配置下，npm 版和官方独立版 OMP 19.2.1 的看板主 Worker 都在新建和接续两条路径实际读取样例、列出文件、搜索内容并执行 `echo`。首轮还核对了 `workbench_report` 和 `workbench_child`。切换到本机逐次审批后，两条路径均在写入前出现审批，未批准的文件没有创建。强制叫停的测试核对了占用和临时文件再续办，未关闭占用保护。独立版 OMP 19.2.1 另验了手开会话、监听器派工、原生审批和独立验证。受限调研入口未获得这四项工具。
