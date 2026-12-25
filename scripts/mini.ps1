[CmdletBinding()]
param([switch]$BuildOnly)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$executable = Join-Path $root "target\fast\gml-mini.exe"

if ($BuildOnly -or -not (Test-Path -LiteralPath $executable -PathType Leaf)) {
    $toolchain = Get-Content -LiteralPath (Join-Path $root "rust-toolchain.toml") -Raw
    $channel = [regex]::Match($toolchain, '(?m)^channel\s*=\s*"([^"]+)"').Groups[1].Value
    $arch = if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64") { "aarch64" } else { "x86_64" }
    Push-Location $root
    try {
        & cargo "+$channel-$arch-pc-windows-msvc" build --locked -p gml-mini --profile fast
        if ($LASTEXITCODE -ne 0) { throw "TaleShift Mini build failed." }
    } finally {
        Pop-Location
    }
}
if ($BuildOnly) { return }

$log = Join-Path $root "target\server\stdout.log"
if (-not $env:TALESHIFT_SERVER -and -not $env:GM_PORT -and (Test-Path -LiteralPath $log)) {
    foreach ($line in Get-Content -LiteralPath $log -TotalCount 25) {
        if ($line -match '^TaleShift web UI: (http://(?:127\.0\.0\.1|\[::1\]):\d+)') {
            $env:TALESHIFT_SERVER = $Matches[1]
            break
        }
    }
}
Start-Process -FilePath $executable -WorkingDirectory $root
