# OMP Agent 工作台 · Windows x64 · v0.1.1

完整解压，在解压目录打开 PowerShell。只看卡片或本机收件可直接做第 1 步。已有 OMP 就沿用它的模型、登录和审批设置。工作台无需另装 Rust、Bun 或 Node.js。请保留 OMP 自己使用的运行环境。

## 1. 选择启动方式

先确认旧 Gateway 已退出，默认端口 41741 空闲。若已有在途工作，请先确认工作已经结束。不要同时运行两个 Gateway 操作同一个数据库。

~~~powershell
$app = (Get-Location).Path
$exe = (Resolve-Path '.\omp-workbench-gateway.exe').Path
$extension = (Resolve-Path '.\omp\workbench.ts').Path
$env:OMP_WORKBENCH_GATEWAY_EXE = $exe
$state = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'OMP-Agent-Workbench'
New-Item -ItemType Directory -Force $state | Out-Null
$env:OMP_WORKBENCH_DB = Join-Path $state 'workbench.sqlite'
$env:OMP_WORKBENCH_PORT = '41741'
$env:OMP_WORKBENCH_URL = 'http://127.0.0.1:41741'
$env:OMP_WORKBENCH_TOKEN = [Guid]::NewGuid().ToString('N')
$sourceToken = [Guid]::NewGuid().ToString('N')
$env:OMP_WORKBENCH_LAUNCH = Join-Path $state 'b073-manual.json'
~~~

**只用看板或从 OMP 手动建卡**，执行下面一段，随后跳到第 2 步。此配置只开启窗口定位，来件在看板等待分派。

~~~powershell
if (!(Test-Path -LiteralPath $env:OMP_WORKBENCH_LAUNCH)) {
    & $exe configure $env:OMP_WORKBENCH_LAUNCH $app
    if ($LASTEXITCODE) { throw 'Cannot create manual configuration' }
}
~~~

**自动派工**，改为执行下面一段。选择可信项目目录和已安装的 OMP。默认沿用 OMP 的模型，也可在 configure 命令末尾追加模型 ID。此示例只允许调研，启用后会处理队列中符合条件的委托并可能产生模型费用。

~~~powershell
$env:OMP_WORKBENCH_LAUNCH = Join-Path $state 'b073-research.json'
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

## 2. 启动 Gateway 和看板

~~~powershell
$env:OMP_WORKBENCH_SOURCE_TOKEN = $sourceToken
try {
    $gateway = Start-Process -FilePath $exe -WorkingDirectory $app -WindowStyle Hidden -PassThru
} finally {
    Remove-Item Env:OMP_WORKBENCH_SOURCE_TOKEN
}
Start-Sleep -Milliseconds 750
if ($gateway.HasExited) { throw 'Check the port, database and launch configuration' }
Start-Process -FilePath (Join-Path $app 'omp-workbench-board.exe') -WorkingDirectory $app
~~~

看板显示已连接后可关窗，Gateway 会继续运行。保留这个 PowerShell 窗口，重新打开看板只需执行最后一行。Windows 通知默认开启，可在启动 Gateway 前设置 `$env:OMP_WORKBENCH_NOTIFICATIONS = 'off'`。如需退出，先确认所有受管工作已结束，再在原窗口执行 `Stop-Process -InputObject $gateway`。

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
