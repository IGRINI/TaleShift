[CmdletBinding()]
param(
    [Parameter(Position = 0)]
    [ValidateSet("Start", "Stop", "Restart", "Status")]
    [string]$Action = "Start",
    [switch]$Lan
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
if ($Lan -and $Action -notin @("Start", "Restart")) {
    throw "Use -Lan with start or restart."
}
$RepoRoot = Split-Path -Parent $PSScriptRoot
. (Join-Path $RepoRoot "scripts\install_state.ps1")
$Executable = Get-GmlExecutablePath $RepoRoot (Get-GmlActiveProfile (Get-GmlBuildState $RepoRoot))
$ServerPaths = @("fast", "release") | ForEach-Object { Get-GmlExecutablePath $RepoRoot $_ }
$ControlDir = Join-Path $RepoRoot "target\server"
$OutputLog = Join-Path $ControlDir "stdout.log"
$ErrorLog = Join-Path $ControlDir "stderr.log"
$StopFile = Join-Path $ControlDir "stop"
$ProcessFile = Join-Path $ControlDir "process.json"
$RepoKey = [System.IO.Path]::GetFullPath($RepoRoot).ToLowerInvariant()

function Test-RestrictedServer($Process, $Record) {
    if ($Process.ProcessName -ne 'gml-app' -or ($Process.Path -and $Process.Path -notin $ServerPaths)) {
        return $false
    }
    try {
        $info = Get-CimInstance Win32_Process -Filter "ProcessId=$($Process.Id)" -ErrorAction Stop
        if ($info -and $info.CreationDate) {
            return [Math]::Abs($info.CreationDate.ToFileTimeUtc() - [long]$Record.started) -lt 10
        }
    } catch [Microsoft.Management.Infrastructure.CimException] {
    }
    $url = (Get-TaleShiftServerEndpoints).Local
    if ($url -notmatch '^http://(?:127\.0\.0\.1|\[::1\]):(\d+)$') { return $false }
    $port = $Matches[1]
    $listener = & "$env:SystemRoot\System32\netstat.exe" -ano |
        Select-String "^\s*TCP\s+\S+:$port\s+\S+:0\s+\S+\s+$($Process.Id)\s*$"
    return $listener -and (Test-ServerReady $url)
}

function Get-TaleShiftServer {
    if (Test-Path -LiteralPath $ProcessFile -PathType Leaf) {
        try {
            $record = Get-Content -LiteralPath $ProcessFile -Raw | ConvertFrom-Json
            $process = Get-Process -Id $record.pid -ErrorAction Stop
            if ($process.Path -and $process.StartTime) {
                if ($process.Path -in $ServerPaths -and $process.StartTime.ToFileTimeUtc() -eq $record.started) {
                    return $process
                }
            } elseif (Test-RestrictedServer $process $record) {
                return $process
            }
        } catch {
        }
    }
    try {
        $legacy = Get-CimInstance Win32_Process -Filter "Name='gml-app.exe'" -ErrorAction Stop |
            Where-Object {
                $_.ExecutablePath -in $ServerPaths -and
                $_.CommandLine -match '(?:^|\s)"?(?:--server|--headless|serve)"?(?:\s|$)'
            }
        foreach ($server in $legacy) {
            $process = Get-Process -Id $server.ProcessId -ErrorAction SilentlyContinue
            if ($process -and $process.Path -eq $server.ExecutablePath -and
                [Math]::Abs(($process.StartTime - $server.CreationDate).TotalMilliseconds) -lt 1) {
                $process
            }
        }
    } catch [Microsoft.Management.Infrastructure.CimException] {
    }
}

function Get-TaleShiftServerEndpoints {
    $endpoints = [PSCustomObject]@{ Local = $null; Lan = $null; Telegram = $null }
    if (Test-Path -LiteralPath $OutputLog -PathType Leaf) {
        foreach ($line in Get-Content -LiteralPath $OutputLog -TotalCount 25) {
            if ($line -match '^TaleShift web UI: (http://[^\s]+)') {
                $endpoints.Local = $Matches[1]
            } elseif ($line -match '^TaleShift LAN: (.+)') {
                $endpoints.Lan = $Matches[1]
            } elseif ($line -match '^Telegram Mini App: (.+)') {
                $endpoints.Telegram = $Matches[1]
            }
        }
    }
    return $endpoints
}

function Test-ServerReady([string]$Url) {
    try {
        $response = Invoke-RestMethod -Uri "$Url/settings" -TimeoutSec 2
        return $response.ok -eq $true
    } catch {
        return $false
    }
}

function Start-TaleShiftServer {
    $existing = @(Get-TaleShiftServer)
    if ($existing.Count -gt 0) {
        $endpoints = Get-TaleShiftServerEndpoints
        if ($Lan -and -not $endpoints.Lan) {
            Write-Host "Restarting TaleShift to enable LAN access."
            Stop-TaleShiftServer
        } else {
            Write-Host "TaleShift server is already running (PID $($existing.Id -join ', '))."
            if ($endpoints.Lan) { Write-Host "LAN: $($endpoints.Lan)" }
            if ($endpoints.Telegram) { Write-Host "Telegram Mini App: $($endpoints.Telegram)" }
            return
        }
    }

    New-Item -ItemType Directory -Path $ControlDir -Force | Out-Null
    if (Test-Path -LiteralPath $StopFile) {
        Remove-Item -LiteralPath $StopFile
    }
    $previousStopFile = $env:GM_SERVER_STOP_FILE
    try {
        $env:GM_SERVER_STOP_FILE = $StopFile
        $serverArgs = if ($Lan) { @("--server", "--lan") } else { "--server" }
        $process = Start-Process -FilePath $Executable -ArgumentList $serverArgs -WorkingDirectory $RepoRoot -WindowStyle Hidden -PassThru -RedirectStandardOutput $OutputLog -RedirectStandardError $ErrorLog
        if ($process.HasExited) { throw "TaleShift exited during startup. See $ErrorLog." }
        $record = @{ pid = $process.Id; started = $process.StartTime.ToFileTimeUtc() } | ConvertTo-Json -Compress
        Write-Utf8FileAtomically $ProcessFile $record
    } finally {
        $env:GM_SERVER_STOP_FILE = $previousStopFile
    }

    $deadline = [DateTime]::UtcNow.AddSeconds(20)
    do {
        if ($process.HasExited) {
            throw "TaleShift exited during startup. See $ErrorLog."
        }
        $endpoints = Get-TaleShiftServerEndpoints
        if ($endpoints.Local -and (Test-ServerReady $endpoints.Local) -and -not $process.HasExited) {
            if ($Lan -and -not $endpoints.Lan) {
                Stop-TaleShiftServer
                throw "TaleShift did not report a LAN endpoint. See $OutputLog."
            }
            Write-Host "TaleShift server is running at $($endpoints.Local) (PID $($process.Id))."
            if ($endpoints.Lan) { Write-Host "LAN: $($endpoints.Lan)" }
            if ($endpoints.Telegram) { Write-Host "Telegram Mini App: $($endpoints.Telegram)" }
            return
        }
        Start-Sleep -Milliseconds 250
    } while ([DateTime]::UtcNow -lt $deadline)

    throw "TaleShift server PID $($process.Id) is still starting. Check .\server.cmd status and $ErrorLog."
}

function Stop-TaleShiftServer {
    $servers = @(Get-TaleShiftServer)
    if ($servers.Count -eq 0) {
        Write-Host "TaleShift server is stopped."
        return
    }
    New-Item -ItemType Directory -Path $ControlDir -Force | Out-Null
    New-Item -ItemType File -Path $StopFile -Force | Out-Null
    try {
        foreach ($process in $servers) {
            if (-not $process.Path -or -not $process.StartTime) {
                $deadline = [DateTime]::UtcNow.AddSeconds(5)
                while (Get-Process -Id $process.Id -ErrorAction SilentlyContinue) {
                    if ([DateTime]::UtcNow -ge $deadline) {
                        throw "TaleShift PID $($process.Id) did not stop. Retry from the account that started it."
                    }
                    Start-Sleep -Milliseconds 100
                }
            } elseif (-not $process.WaitForExit(5000)) {
                & (Join-Path $env:SystemRoot "System32\taskkill.exe") /PID $process.Id /T /F | Out-Null
                if (-not $process.WaitForExit(5000)) {
                    throw "TaleShift server PID $($process.Id) did not stop."
                }
            }
        }
    } finally {
        Remove-Item -LiteralPath $StopFile -ErrorAction SilentlyContinue
    }
    if (@(Get-TaleShiftServer).Count -gt 0) {
        throw "A TaleShift server process is still running."
    }
    Remove-Item -LiteralPath $ProcessFile -ErrorAction SilentlyContinue
    Write-Host "TaleShift server stopped."
}

$hasher = [System.Security.Cryptography.SHA256]::Create()
try {
    $repoHash = [BitConverter]::ToString($hasher.ComputeHash([System.Text.Encoding]::UTF8.GetBytes($RepoKey))).Replace("-", "")
} finally {
    $hasher.Dispose()
}
$lock = [System.Threading.Mutex]::new($false, "Local\TaleShift.Server.$repoHash")
$locked = $false
try {
    try {
        $locked = $lock.WaitOne(30000)
    } catch [System.Threading.AbandonedMutexException] {
        $locked = $true
    }
    if (-not $locked) { throw "Another TaleShift server command is still running." }
    if ($Action -in @("Start", "Restart")) {
        Assert-GmlLaunchable $Executable
    }
    if ($Lan) {
        $helpText = & $Executable --help
        if ($LASTEXITCODE -ne 0 -or -not ($helpText -match '^\s*--lan\s')) {
            throw "This TaleShift build does not support LAN access. Run .\setup.cmd -BuildOnly."
        }
    }
    switch ($Action) {
        "Start" { Start-TaleShiftServer }
        "Stop" { Stop-TaleShiftServer }
        "Restart" {
            Stop-TaleShiftServer
            Start-TaleShiftServer
        }
        "Status" {
            $servers = @(Get-TaleShiftServer)
            if ($servers.Count -eq 0) {
                Write-Host "TaleShift server is stopped."
            } else {
                Write-Host "TaleShift server is running (PID $($servers.Id -join ', '))."
                $endpoints = Get-TaleShiftServerEndpoints
                if ($endpoints.Local -and (Test-ServerReady $endpoints.Local)) {
                    Write-Host $endpoints.Local
                    if ($endpoints.Lan) { Write-Host "LAN: $($endpoints.Lan)" }
                    if ($endpoints.Telegram) { Write-Host "Telegram Mini App: $($endpoints.Telegram)" }
                }
            }
        }
    }
} finally {
    if ($locked) { $lock.ReleaseMutex() }
    $lock.Dispose()
}
