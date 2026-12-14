# OMP Agent 工作台 v0.1.0 · Windows x64

压缩包包含工作台 Gateway、GPUI 看板和 OMP 扩展脚本。解压后可直接打开看板和使用本机收件。启用原生 OMP 接续或自动派工时，另备 Bun 和 OMP 运行环境。

## 1. 启动本机工作台

打开 PowerShell，进入解压后的目录。以下凭据仅供这个本地 Gateway 配置使用。

~~~powershell
$app = (Get-Location).Path
$state = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'OMP-Agent-Workbench'
New-Item -ItemType Directory -Force $state | Out-Null

$env:OMP_WORKBENCH_DB = Join-Path $state 'workbench.sqlite'
$env:OMP_WORKBENCH_PORT = '41741'
$env:OMP_WORKBENCH_URL = 'http://127.0.0.1:41741'
$env:OMP_WORKBENCH_TOKEN = [Guid]::NewGuid().ToString('N')
$sourceToken = [Guid]::NewGuid().ToString('N')
$env:OMP_WORKBENCH_SOURCE_TOKEN = $sourceToken

$gateway = Start-Process -FilePath (Join-Path $app 'omp-workbench-gateway.exe') -WorkingDirectory $app -WindowStyle Hidden -PassThru
Remove-Item Env:OMP_WORKBENCH_SOURCE_TOKEN

Start-Process -FilePath (Join-Path $app 'omp-workbench-board.exe') -WorkingDirectory $app
~~~

看板显示已连接后，可用下列命令投递一件本机演示事项。

~~~powershell
$event = @{ eventId = 'sample-v0-1'; kind = 'request'; text = 'Review the sample wallet workflow' } | ConvertTo-Json
Invoke-RestMethod "$env:OMP_WORKBENCH_URL/v2/inbox" -Method Post -ContentType 'application/json; charset=utf-8' -Headers @{ Authorization = "Bearer $sourceToken" } -Body $event
~~~

关掉看板时，已启动的 Gateway 可继续收件。启动另一个本机客户端时，使用同一个 Gateway 地址及对应凭据。Windows 通知默认开启，仅适用于已显式登记的回复、审批或协调。需要关闭时在启动 Gateway 前设置 `$env:OMP_WORKBENCH_NOTIFICATIONS = 'off'`。

## 2. 接入原生 OMP

本版联测版本为 Bun 1.4.4 和 OMP 19.2.1。若还没有可用安装，可在解压目录选择安装这两个版本。

~~~powershell
npm.cmd install --prefix .runtime --no-save --package-lock=false '@oh-my-pi/pi-coding-agent@19.2.1' 'bun@1.4.4'

$bun = (Resolve-Path '.runtime\node_modules\bun\bin\bun.exe').Path
$omp = (Resolve-Path '.runtime\node_modules\@oh-my-pi\pi-coding-agent\dist\cli.js').Path
$extension = Join-Path $app 'omp\workbench.ts'
& $bun $omp --extension $extension
~~~

在带扩展的 OMP TUI 中使用 `/workbench new <委托>` 新办，或用 `/workbench link <工单 ID>` 关联。原生窗口继续处理答复与审批。已装好并正常使用 OMP 的用户也可直接以 `omp --extension <workbench.ts 的绝对路径>` 启动。

## 3. 选配自动分派

Router 使用你已经在 OMP 配置的模型。以下定义一个本机调研 Worker；实施与独立验证所需的配置参见同版本源码中的 `docs/releases/increment-1.md` 至 `increment-3.md`。

先在看板停止要中止的在途任务，确认受管工作已退场，再结束原 Gateway。保留本 PowerShell 会话中的原控制和来源凭据。然后选择要使用的本机工作目录和模型。

~~~powershell
$cwd = (Resolve-Path -LiteralPath (Read-Host 'Local project directory')).Path
$env:OMP_ROUTER_BUN = $bun
$env:OMP_ROUTER_CLI = $omp
$env:OMP_ROUTER_MODEL = Read-Host 'OMP model ID'

$env:OMP_WORKBENCH_LAUNCH = Join-Path $state 'launch.json'
$launch = @{
    cwd = $cwd
    router = @($bun, (Join-Path $app 'omp\router.mjs'))
    worker = @($bun, $omp, '--model', $env:OMP_ROUTER_MODEL, '--tools', 'ask,workbench_report', '--extension', $extension)
    activation = @($bun, (Join-Path $app 'omp\activate.mjs'))
}
[System.IO.File]::WriteAllText($env:OMP_WORKBENCH_LAUNCH, ($launch | ConvertTo-Json -Depth 4), [System.Text.UTF8Encoding]::new($false))

$env:OMP_WORKBENCH_SOURCE_TOKEN = $sourceToken
$gateway = Start-Process -FilePath (Join-Path $app 'omp-workbench-gateway.exe') -WorkingDirectory $app -WindowStyle Hidden -PassThru
Remove-Item Env:OMP_WORKBENCH_SOURCE_TOKEN
~~~

如需独立本机监听器，用 Bun 运行 `omp/listener.mjs`。监听器进程接收 `OMP_WORKBENCH_URL`、`OMP_WORKBENCH_SOURCE_TOKEN` 和它自己的 `OMP_WORKBENCH_LISTENER_TOKEN`。客户端以监听器凭据向其输出地址的 `/events` 投递。
