function Get-GmlFileSha256([string]$Path) {
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Test-GmlSha256([string]$Value) {
    return -not [string]::IsNullOrWhiteSpace($Value) -and $Value -match '^[0-9a-fA-F]{64}$'
}

function Get-GmlReleaseExecutablePath([string]$RepoRoot) {
    $executableName = if ([Environment]::OSVersion.Platform -eq [PlatformID]::Win32NT) { "gml-app.exe" } else { "gml-app" }
    return Join-Path $RepoRoot "target\release\$executableName"
}

function Resolve-InstalledInferenceRoot([string]$RepoRoot) {
    if (-not [string]::IsNullOrWhiteSpace($env:GM_INFERENCE_HOME)) {
        return [System.IO.Path]::GetFullPath($env:GM_INFERENCE_HOME)
    }

    $envPath = Join-Path $RepoRoot ".env"
    if (Test-Path -LiteralPath $envPath -PathType Leaf) {
        $body = [System.IO.File]::ReadAllText($envPath, [System.Text.Encoding]::UTF8)
        $managed = [regex]::Match(
            $body,
            '(?ms)^# BEGIN GM-LAB SETUP\r?\n(?<block>.*?)^# END GM-LAB SETUP'
        )
        if ($managed.Success) {
            $configuredHome = [regex]::Match(
                $managed.Groups['block'].Value,
                '(?m)^GM_INFERENCE_HOME\s*=\s*(?:"(?<quoted>[^"]*)"|(?<plain>[^\r\n#]+))\s*$'
            )
            if ($configuredHome.Success) {
                $value = if ($configuredHome.Groups['quoted'].Success) {
                    $configuredHome.Groups['quoted'].Value
                } else {
                    $configuredHome.Groups['plain'].Value.Trim()
                }
                if (-not [string]::IsNullOrWhiteSpace($value)) {
                    if (-not [System.IO.Path]::IsPathRooted($value)) {
                        $value = Join-Path $RepoRoot $value
                    }
                    return [System.IO.Path]::GetFullPath($value)
                }
            }
        }
    }

    foreach ($base in @($env:LOCALAPPDATA, $env:APPDATA)) {
        if (-not [string]::IsNullOrWhiteSpace($base)) {
            return Join-Path $base "gm-lab\inference"
        }
    }
    throw "Cannot resolve the TaleShift inference directory. Rerun .\setup.cmd."
}

function Get-GmlRelativeRepoPath([string]$RepoRoot, [string]$Path) {
    $root = ([System.IO.Path]::GetFullPath($RepoRoot) -replace '[\\/]+$', '') + [System.IO.Path]::DirectorySeparatorChar
    $fullPath = [System.IO.Path]::GetFullPath($Path)
    if (-not $fullPath.StartsWith($root, [System.StringComparison]::OrdinalIgnoreCase)) {
        throw "Build fingerprint path is outside the repository: $fullPath"
    }
    return $fullPath.Substring($root.Length).Replace('\', '/')
}

function Get-GmlFileSetFingerprint([string]$RepoRoot, [object[]]$Files) {
    $records = [System.Collections.Generic.SortedDictionary[string, string]]::new([StringComparer]::Ordinal)
    foreach ($file in $Files) {
        if ($null -eq $file -or -not $file.Exists) { continue }
        $relative = Get-GmlRelativeRepoPath $RepoRoot $file.FullName
        $records[$relative] = "$relative`n$($file.Length)`n$(Get-GmlFileSha256 $file.FullName)`n"
    }
    if ($records.Count -eq 0) {
        throw "No files were found for the build fingerprint."
    }
    $payload = [System.Text.Encoding]::UTF8.GetBytes(($records.Values -join ''))
    $sha256 = [System.Security.Cryptography.SHA256]::Create()
    try {
        return ([System.BitConverter]::ToString($sha256.ComputeHash($payload))).Replace('-', '').ToLowerInvariant()
    } finally {
        $sha256.Dispose()
    }
}

function Get-GmlSourceFingerprint([string]$RepoRoot) {
    $files = New-Object System.Collections.Generic.List[object]
    foreach ($relative in @(
            "Cargo.toml",
            "Cargo.lock",
            "rust-toolchain.toml",
            "setup.ps1",
            "setup.cmd",
            "run.ps1",
            "run.cmd",
            "server.cmd",
            "scripts\install_state.ps1",
            "scripts\server_control.ps1",
            "web\index.html",
            "web\package.json",
            "web\package-lock.json",
            "web\vite.config.js",
            "sidecar\image_generation.py",
            "sidecar\install_models.py",
            "sidecar\models.json",
            "sidecar\requirements-runtime.lock",
            "sidecar\requirements-image.lock",
            "sidecar\serve.py"
        )) {
        $candidate = Join-Path $RepoRoot $relative
        if (Test-Path -LiteralPath $candidate -PathType Leaf) {
            $files.Add((Get-Item -LiteralPath $candidate))
        }
    }
    foreach ($relative in @("crates", "web\src", "web\public")) {
        $directory = Join-Path $RepoRoot $relative
        if (Test-Path -LiteralPath $directory -PathType Container) {
            foreach ($file in Get-ChildItem -LiteralPath $directory -File -Recurse) {
                $files.Add($file)
            }
        }
    }
    return Get-GmlFileSetFingerprint $RepoRoot $files.ToArray()
}

function Get-GmlTreeFingerprint([string]$RepoRoot, [string]$Path) {
    if (-not (Test-Path -LiteralPath $Path -PathType Container)) {
        throw "Build output directory was not found: $Path"
    }
    return Get-GmlFileSetFingerprint $RepoRoot @(Get-ChildItem -LiteralPath $Path -File -Recurse)
}

function Assert-GmlReleaseState(
    [string]$RepoRoot,
    [string]$InferenceRoot,
    [string]$ExpectedProfile = ""
) {
    $statePath = Join-Path $InferenceRoot "install.json"
    if (-not (Test-Path -LiteralPath $statePath -PathType Leaf)) {
        throw "No completed TaleShift installation was found. Run setup.cmd."
    }
    try {
        $state = Get-Content -LiteralPath $statePath -Raw | ConvertFrom-Json
    } catch {
        throw "The installation state is invalid: $statePath. Rerun setup.cmd."
    }
    if ($state.schema_version -ne 2 -or
        (-not [string]::IsNullOrWhiteSpace($ExpectedProfile) -and [string]$state.profile -ne $ExpectedProfile)) {
        throw "The installation state is outdated or belongs to another profile. Rerun setup.cmd."
    }
    if ($state.build_complete -ne $true) {
        throw "The TaleShift application build is incomplete. Rerun setup.cmd without -SkipBuild."
    }

    $executable = Get-GmlReleaseExecutablePath $RepoRoot
    if (-not (Test-Path -LiteralPath $executable -PathType Leaf)) {
        throw "The TaleShift executable was not found: $executable. Rerun setup.cmd."
    }
    $webDist = Join-Path $RepoRoot "web\dist"
    $expectedSource = [string]$state.source_fingerprint
    $expectedExecutable = [string]$state.executable_sha256
    $expectedWebDist = [string]$state.web_dist_fingerprint
    if (-not (Test-GmlSha256 $expectedSource) -or
        -not (Test-GmlSha256 $expectedExecutable) -or
        -not (Test-GmlSha256 $expectedWebDist) -or
        $expectedSource -ne (Get-GmlSourceFingerprint $RepoRoot) -or
        $expectedExecutable -ne (Get-GmlFileSha256 $executable) -or
        $expectedWebDist -ne (Get-GmlTreeFingerprint $RepoRoot $webDist)) {
        throw "The release build does not match the current source tree. Rerun setup.cmd."
    }
    return $state
}
