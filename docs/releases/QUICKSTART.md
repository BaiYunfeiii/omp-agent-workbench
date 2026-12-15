# OMP Agent 工作台 · Windows x64 · v0.1.2

> **新版用户**请看[单入口启动指南](board-tasks.md)或 [v0.1.3 随包说明](https://github.com/BaiYunfeiii/omp-agent-workbench/blob/v0.1.3/docs/releases/board-tasks.md)。以下保留 v0.1.2 分步启动方式。v0.1.4 的配置生成器会让看板主 Worker 继承 OMP 工具和审批，包含免审设置。若需单独运行 v0.1.3 组件，请在解压目录下的 `app` 文件夹操作，且不要同时启动托盘。

## 本机直接启动

1. 完整解压，双击 `omp-workbench-gateway.exe`，等窗口显示 `OMP_WORKBENCH_URL=http://127.0.0.1:41741`。保留该窗口。
2. 双击 `omp-workbench-board.exe`。关掉看板后 Gateway 仍可收件，再打开看板即可重连。
3. 需要退出时先等受管工作结束，在 Gateway 窗口按 Ctrl+C。若提示地址被占用，请检查旧 Gateway 是否仍在运行。

首次启动会创建 `%LOCALAPPDATA%\OMP-Agent-Workbench\workbench.sqlite` 所在目录和数据库。已有同路径数据库继续使用。默认不启用自动派工，无需安装 OMP。以下步骤只在需要原生会话、自动调研或独立监听器时使用。

### 凭据与隐私

默认端口和默认数据库下，Gateway 自动生成缺失的 `OMP_WORKBENCH_TOKEN`（控制）和 `OMP_WORKBENCH_SOURCE_TOKEN`（收件），保存为当前 Windows 用户环境变量。**同一账号运行的其他程序也能读取这些明文值**。不要分享环境变量清单。已运行的终端可能未刷新环境，默认看板和 Gateway 会在进程缺值时读取用户环境。手动 OMP 请使用新终端，或按下方命令刷新。

进程中显式提供的凭据优先，临时值不会写回用户环境。自定义端口或数据库时请成对提供。已有值无效时会报错，两个值必须不同，分别至少 24 个可打印 ASCII 字符且无空格。需要轮换时，先退出工作台和相关客户端，在 Windows 用户环境变量中移除这两项，再从已刷新环境启动 Gateway。它会重新生成，使用旧凭据的客户端也需重启。

## 1. 可选的原生会话与自动调研

需要窗口定位或自动派工时，在启动 Gateway 前选择下列配置。若已双击启动，请先正常退出 Gateway。在解压目录打开 PowerShell，执行公共准备命令。

~~~powershell
$app = (Get-Location).Path
$exe = (Resolve-Path '.\omp-workbench-gateway.exe').Path
$extension = (Resolve-Path '.\omp\workbench.ts').Path
$env:OMP_WORKBENCH_GATEWAY_EXE = $exe
$state = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'OMP-Agent-Workbench'
New-Item -ItemType Directory -Force $state | Out-Null
$env:OMP_WORKBENCH_LAUNCH = Join-Path $state 'manual.json'
~~~

**手动建卡和窗口定位**，执行下面一段，随后跳到第 2 步。此配置只开启窗口定位，来件在看板等待分派。

~~~powershell
if (!(Test-Path -LiteralPath $env:OMP_WORKBENCH_LAUNCH)) {
    & $exe configure $env:OMP_WORKBENCH_LAUNCH $app
    if ($LASTEXITCODE) { throw 'Cannot create manual configuration' }
}
~~~

**自动派工**，改为执行下面一段。选择可信项目目录和已安装的 OMP。默认沿用 OMP 的模型，也可在 configure 命令末尾追加模型 ID。此示例只允许调研，启用后会处理队列中符合条件的委托并可能产生模型费用。

~~~powershell
$env:OMP_WORKBENCH_LAUNCH = Join-Path $state 'research.json'
if (!(Test-Path -LiteralPath $env:OMP_WORKBENCH_LAUNCH)) {
    $project = (Resolve-Path -LiteralPath (Read-Host 'Local project directory') -ErrorAction Stop).Path
    $omp = Get-Command omp -CommandType Application -ErrorAction Stop |
        Where-Object { $_.Extension -in '.exe', '.cmd' } |
        Select-Object -First 1 -ExpandProperty Source
    if (!$omp) { throw 'Expected omp.exe or npm omp.cmd' }
    & $exe configure $env:OMP_WORKBENCH_LAUNCH $project $omp
    if ($LASTEXITCODE) { throw 'Cannot create research configuration' }
}
Get-Content -LiteralPath $env:OMP_WORKBENCH_LAUNCH -Encoding UTF8
~~~

检查输出中的项目和程序路径。配置会复用原文件。移动解压目录、更换项目或 OMP 安装后，请选用新文件名重新生成。自定义实施和独立验证可参考源码中的 docs/releases/increment-1.md 至 increment-3.md。旧版引用 router.mjs、activate.mjs 的配置需要迁移，不要直接复制。

支持绝对路径的 omp.exe 和标准 npm omp.cmd。若 OMP 没在 PATH 中，可把上面的 $omp 设为已知入口的绝对路径。配置工具从 npm 安装中识别 OMP 使用的运行时和入口，不执行任意 shell 包装器。

## 2. 使用所选配置启动

~~~powershell
$gateway = Start-Process -FilePath $exe -WorkingDirectory $app -PassThru
~~~

等 Gateway 窗口显示监听地址，再回到原 PowerShell 窗口执行以下命令。它们只刷新当前会话，不会显示凭据。

~~~powershell
if (!$env:OMP_WORKBENCH_TOKEN) {
    $env:OMP_WORKBENCH_TOKEN = [Environment]::GetEnvironmentVariable('OMP_WORKBENCH_TOKEN', 'User')
}
$sourceToken = $env:OMP_WORKBENCH_SOURCE_TOKEN
if (!$sourceToken) {
    $sourceToken = [Environment]::GetEnvironmentVariable('OMP_WORKBENCH_SOURCE_TOKEN', 'User')
}
$env:OMP_WORKBENCH_URL = 'http://127.0.0.1:41741'
Remove-Item Env:OMP_WORKBENCH_SOURCE_TOKEN -ErrorAction SilentlyContinue
Start-Process -FilePath (Join-Path $app 'omp-workbench-board.exe') -WorkingDirectory $app
~~~

保留这个 PowerShell 窗口，重新打开看板只需执行最后一行。Windows 通知默认开启，启动 Gateway 前可设置 `$env:OMP_WORKBENCH_NOTIFICATIONS = 'off'`。

## 3. 接入已有 OMP

在同一个 PowerShell 窗口切换到可信项目，沿用平时的启动命令并加载扩展。

~~~powershell
Set-Location -LiteralPath (Read-Host 'Local project directory') -ErrorAction Stop
omp --extension $extension
~~~

在 OMP 中用 `/workbench new 核对订单取消期限` 建卡，或用 `/workbench link <工单 ID>` 关联。在已关联会话中用 `/workbench question 需要确认哪些订单？` 登记待答。从看板点回该会话。若终端隐藏或 Windows 没有允许前置，按提示手动切回。原生答复和审批仍在 OMP 中完成。

**首次使用 OMP**，请先按 [OMP 安装说明](https://github.com/can1357/oh-my-pi) 安装并完成模型配置，在项目目录确认普通 omp 能正常对话，再接入扩展。已联测 OMP 19.2.1 的 Windows x64 独立版和 npm 版。独立版可把官方的 `omp-windows-x64.exe` 改名为 `omp.exe`，放到 PATH 中的目录，无需另外安装 Bun。若原安装需要 Bun，请保留它。

## 4. 可选的独立监听器

确认 41742 端口空闲后，在原 PowerShell 窗口运行以下命令。使用独立的监听器凭据，客户端只需监听器地址和这枚凭据。不要把控制或来源凭据交给客户端。

~~~powershell
$listenerToken = [Guid]::NewGuid().ToString('N')
$control = $env:OMP_WORKBENCH_TOKEN
Remove-Item Env:OMP_WORKBENCH_TOKEN
$env:OMP_WORKBENCH_SOURCE_TOKEN = $sourceToken
$env:OMP_WORKBENCH_LISTENER_TOKEN = $listenerToken
$env:OMP_WORKBENCH_LISTENER_PORT = '41742'
try {
    $listener = Start-Process -FilePath $exe -ArgumentList 'listener' -WindowStyle Hidden -PassThru
} finally {
    $env:OMP_WORKBENCH_TOKEN = $control
    Remove-Item Env:OMP_WORKBENCH_SOURCE_TOKEN, Env:OMP_WORKBENCH_LISTENER_TOKEN
}
~~~

用下列示例投递本机事件。同一事件重试时保留 eventId 和正文。自动派工模式下会触发调研。退出监听器用 `Stop-Process -InputObject $listener`。

~~~powershell
$event = @{ eventId = 'sample-b073'; kind = 'request'; text = 'Review the sample wallet workflow' } | ConvertTo-Json
Invoke-RestMethod 'http://127.0.0.1:41742/events' -Method Post -ContentType 'application/json' -Headers @{ Authorization = "Bearer $listenerToken" } -Body $event
~~~
