[CmdletBinding()]
param(
    [switch]$Server
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
$RepoRoot = $PSScriptRoot
. (Join-Path $RepoRoot "scripts\install_state.ps1")

$Executable = Get-GmlExecutablePath $RepoRoot (Get-GmlActiveProfile (Get-GmlBuildState $RepoRoot))
try {
    Assert-GmlLaunchable $Executable
} catch {
    Write-Host "TaleShift cannot start: $($_.Exception.Message)" -ForegroundColor Red
    exit 1
}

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
