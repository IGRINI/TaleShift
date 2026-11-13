[CmdletBinding()]
param(
    [Parameter(Position = 0)]
    [ValidateSet("Start", "Stop", "Restart", "Status")]
    [string]$Action = "Start"
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
. (Join-Path $RepoRoot "scripts\install_state.ps1")
$Executable = Get-GmlReleaseExecutablePath $RepoRoot
$ControlDir = Join-Path $RepoRoot "target\server"
$OutputLog = Join-Path $ControlDir "stdout.log"
$ErrorLog = Join-Path $ControlDir "stderr.log"
$StopFile = Join-Path $ControlDir "stop"
$ProcessFile = Join-Path $ControlDir "process.json"
$RepoKey = [System.IO.Path]::GetFullPath($RepoRoot).ToLowerInvariant()

function Get-TaleShiftServer {
    if (Test-Path -LiteralPath $ProcessFile -PathType Leaf) {
        try {
            $record = Get-Content -LiteralPath $ProcessFile -Raw | ConvertFrom-Json
            $process = Get-Process -Id $record.pid -ErrorAction Stop
            if ($process.Path -eq $Executable -and $process.StartTime.ToFileTimeUtc() -eq $record.started) {
                return $process
            }
        } catch {
        }
    }
    try {
        $legacy = Get-CimInstance Win32_Process -Filter "Name='gml-app.exe'" -ErrorAction Stop |
            Where-Object {
                $_.ExecutablePath -eq $Executable -and
                $_.CommandLine -match '(?:^|\s)"?(?:--server|--headless|serve)"?(?:\s|$)'
            }
        foreach ($server in $legacy) {
            $process = Get-Process -Id $server.ProcessId -ErrorAction SilentlyContinue
            if ($process -and $process.Path -eq $Executable -and
                [Math]::Abs(($process.StartTime - $server.CreationDate).TotalMilliseconds) -lt 1) {
                $process
            }
        }
    } catch [Microsoft.Management.Infrastructure.CimException] {
    }
}

function Get-TaleShiftServerUrl([string]$LogPath) {
    if (Test-Path -LiteralPath $LogPath -PathType Leaf) {
        foreach ($line in Get-Content -LiteralPath $LogPath -TotalCount 25) {
            if ($line -match '^TaleShift web UI: (http://[^\s]+)') {
                return $Matches[1]
            }
        }
    }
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
        Write-Host "TaleShift server is already running (PID $($existing.Id -join ', '))."
        return
    }

    New-Item -ItemType Directory -Path $ControlDir -Force | Out-Null
    if (Test-Path -LiteralPath $StopFile) {
        Remove-Item -LiteralPath $StopFile
    }
    $previousStopFile = $env:GM_SERVER_STOP_FILE
    try {
        $env:GM_SERVER_STOP_FILE = $StopFile
        $process = Start-Process -FilePath $Executable -ArgumentList "--server" -WorkingDirectory $RepoRoot -WindowStyle Hidden -PassThru -RedirectStandardOutput $OutputLog -RedirectStandardError $ErrorLog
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
        $url = Get-TaleShiftServerUrl $OutputLog
        if ($url -and (Test-ServerReady $url) -and -not $process.HasExited) {
            Write-Host "TaleShift server is running at $url (PID $($process.Id))."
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
            if (-not $process.WaitForExit(5000)) {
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
        Assert-GmlLaunchable $RepoRoot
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
                $url = Get-TaleShiftServerUrl $OutputLog
                if ($url -and (Test-ServerReady $url)) {
                    Write-Host $url
                }
            }
        }
    }
} finally {
    if ($locked) { $lock.ReleaseMutex() }
    $lock.Dispose()
}
