[CmdletBinding()]
param(
    [switch]$Server
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
$RepoRoot = $PSScriptRoot
. (Join-Path $RepoRoot "scripts\install_state.ps1")

try {
    Assert-GmlLaunchable $RepoRoot
} catch {
    Write-Host "TaleShift cannot start: $($_.Exception.Message)" -ForegroundColor Red
    exit 1
}
$Executable = Get-GmlReleaseExecutablePath $RepoRoot

Push-Location $RepoRoot
try {
    if ($Server) {
        & $Executable --server
    } else {
        & $Executable
    }
    exit $LASTEXITCODE
} finally {
    Pop-Location
}
