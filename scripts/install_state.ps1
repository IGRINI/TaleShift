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

function Assert-GmlLaunchable([string]$RepoRoot) {
    $executable = Get-GmlReleaseExecutablePath $RepoRoot
    if (-not (Test-Path -LiteralPath $executable -PathType Leaf)) {
        throw "The TaleShift build is missing. Run .\setup.cmd -BuildOnly."
    }
}

function Write-Utf8FileAtomically([string]$Path, [string]$Contents) {
    $parent = Split-Path $Path -Parent
    if (-not [string]::IsNullOrWhiteSpace($parent)) {
        New-Item -ItemType Directory -Force -Path $parent | Out-Null
    }
    $temporary = "$Path.tmp-$([Guid]::NewGuid().ToString('N'))"
    $backup = "$Path.bak-$([Guid]::NewGuid().ToString('N'))"
    try {
        [System.IO.File]::WriteAllText($temporary, $Contents, [System.Text.UTF8Encoding]::new($false))
        if (Test-Path -LiteralPath $Path -PathType Leaf) {
            [System.IO.File]::Replace($temporary, $Path, $backup)
        } else {
            [System.IO.File]::Move($temporary, $Path)
        }
    } finally {
        Remove-Item -LiteralPath $temporary -Force -ErrorAction SilentlyContinue
        Remove-Item -LiteralPath $backup -Force -ErrorAction SilentlyContinue
    }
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
    $tauriGenerated = (Join-Path $RepoRoot "crates\gml-app\gen") + [IO.Path]::DirectorySeparatorChar
    foreach ($relative in @(
            "Cargo.toml",
            "Cargo.lock",
            "rust-toolchain.toml",
            "web\index.html",
            "web\package.json",
            "web\package-lock.json",
            "web\vite.config.js"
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
                if (-not $file.FullName.StartsWith($tauriGenerated, [StringComparison]::OrdinalIgnoreCase)) {
                    $files.Add($file)
                }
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
    [string]$StatePath
) {
    Assert-GmlLaunchable $RepoRoot
    $webDist = Join-Path $RepoRoot "web\dist"
    if (-not (Test-Path -LiteralPath (Join-Path $webDist "index.html") -PathType Leaf)) {
        throw "The TaleShift web build is missing. Run .\setup.cmd -BuildOnly."
    }
    try {
        $state = Get-Content -LiteralPath $statePath -Raw | ConvertFrom-Json
    } catch {
        throw "The build record is missing or invalid. Run .\setup.cmd -BuildOnly."
    }
    $executable = Get-GmlReleaseExecutablePath $RepoRoot
    $expectedSource = [string]$state.source_fingerprint
    $expectedExecutable = [string]$state.executable_sha256
    $expectedWebDist = [string]$state.web_dist_fingerprint
    if ($state.schema_version -ne 1 -or
        -not (Test-GmlSha256 $expectedSource) -or
        -not (Test-GmlSha256 $expectedExecutable) -or
        -not (Test-GmlSha256 $expectedWebDist) -or
        $expectedSource -ne (Get-GmlSourceFingerprint $RepoRoot) -or
        $expectedExecutable -ne (Get-GmlFileSha256 $executable) -or
        $expectedWebDist -ne (Get-GmlTreeFingerprint $RepoRoot $webDist)) {
        throw "The release build does not match the current source tree. Run .\setup.cmd -BuildOnly."
    }
    return $state
}
