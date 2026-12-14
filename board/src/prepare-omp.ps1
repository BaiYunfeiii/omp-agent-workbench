& {
    $ErrorActionPreference = 'Stop'
    $gateway = (Resolve-Path -LiteralPath '.\app\omp-workbench-gateway.exe').Path
    $work = (Resolve-Path -LiteralPath (Read-Host 'Trusted working directory')).Path
    $omp = Get-Command omp -CommandType Application -ErrorAction SilentlyContinue |
        Where-Object { $_.Extension -in '.exe', '.cmd' } |
        Select-Object -First 1 -ExpandProperty Source
    if (!$omp) { $omp = (Resolve-Path -LiteralPath (Read-Host 'Full path to omp.exe or npm omp.cmd')).Path }
    $state = Join-Path $env:LOCALAPPDATA 'OMP-Agent-Workbench'
    New-Item -ItemType Directory -Force -Path $state | Out-Null
    $config = Join-Path $state ('board-' + [guid]::NewGuid().ToString('N') + '.json')
    & $gateway configure $config $work $omp
    if ($LASTEXITCODE) { throw 'Could not generate launch configuration' }
    $env:OMP_WORKBENCH_LAUNCH = $config
    Write-Output $config
}
