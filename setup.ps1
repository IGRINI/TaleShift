[CmdletBinding()]
param(
    [ValidateSet("Minimal", "Rag", "Voice", "Images", "Full")]
    [string]$Profile,
    [string]$InferenceHome,
    [string]$ComfyUrl,
    [switch]$InstallComfyUI,
    [switch]$OmniVoiceOnly,
    [switch]$BuildOnly,
    [ValidateSet("fast", "release")]
    [string]$BuildProfile,
    [switch]$SkipBuild,
    [switch]$VerifyOnly,
    [switch]$NonInteractive,
    [switch]$AcceptRestrictedModelLicenses
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"

$RepoRoot = $PSScriptRoot
. (Join-Path $RepoRoot "scripts\install_state.ps1")
$RuntimePythonVersion = "3.12.11"
$ImagePythonVersion = "3.14.4"
$UvVersion = "0.13.7"
$UvInstallerUrl = "https://github.com/astral-sh/uv/releases/download/$UvVersion/uv-installer.ps1"
$UvInstallerSha256 = "d9e70de578ea2653b631a5933c0296368fca4c91f412b46680661b81bbc399e0"
$ComfyRepository = "https://github.com/comfyanonymous/ComfyUI.git"
$ComfyRevision = "1a510f04234e5a213d3985a1a54f65652623f4bc"
$ManagedEnvStart = "# BEGIN GM-LAB SETUP"
$ManagedEnvEnd = "# END GM-LAB SETUP"
. (Join-Path $RepoRoot "scripts\setup_inference.ps1")

function Write-Step([string]$Message) {
    Write-Host "`n==> $Message" -ForegroundColor Cyan
}

function Get-RequiredCommand([string]$Name, [string]$Help) {
    $command = Get-Command $Name -ErrorAction SilentlyContinue
    if ($null -eq $command) {
        throw "Command '$Name' was not found. $Help"
    }
    return $command.Source
}

function Invoke-Checked([string]$FilePath, [string[]]$Arguments) {
    & $FilePath @Arguments | Out-Host
    if ($LASTEXITCODE -ne 0) {
        throw "Command failed with exit code $LASTEXITCODE`: $FilePath $($Arguments -join ' ')"
    }
}

function Get-PythonVersion([string]$Python) {
    $version = ([string](& $Python -c "import platform; print(platform.python_version())")).Trim()
    if ($LASTEXITCODE -ne 0 -or [string]::IsNullOrWhiteSpace($version)) {
        throw "Cannot determine the Python version in $Python"
    }
    return $version
}

function Get-PackageInventory([string]$Uv, [string]$Python) {
    $packages = @(& $Uv "pip" "freeze" "--python" $Python)
    if ($LASTEXITCODE -ne 0) {
        throw "Cannot inspect the Python environment: $Python"
    }
    return @($packages | ForEach-Object { $_.Trim() } | Where-Object { $_ } | Sort-Object)
}

function Write-EnvironmentMarker(
    [string]$Uv,
    [string]$Python,
    [string]$Venv,
    [string]$Requirements
) {
    $state = [ordered]@{
        schema_version = 1
        python_version = Get-PythonVersion $Python
        requirements_sha256 = Get-GmlFileSha256 $Requirements
        packages = @(Get-PackageInventory $Uv $Python)
    } | ConvertTo-Json -Depth 4
    Write-Utf8FileAtomically (Join-Path $Venv ".gml-environment.json") ($state + "`n")
}

function Assert-LockedEnvironment(
    [string]$Uv,
    [string]$Python,
    [string]$Venv,
    [string]$PythonVersion,
    [string]$Requirements
) {
    if (-not (Test-Path -LiteralPath $Python -PathType Leaf)) {
        throw "The Python environment was not found: $Python"
    }
    $actualPythonVersion = Get-PythonVersion $Python
    if ($actualPythonVersion -ne $PythonVersion) {
        throw "Python $PythonVersion is required in $Venv. Found $actualPythonVersion. Rerun setup without -VerifyOnly."
    }
    Invoke-Checked $Uv @("pip", "check", "--python", $Python)

    $markerPath = Join-Path $Venv ".gml-environment.json"
    if (-not (Test-Path -LiteralPath $markerPath -PathType Leaf)) {
        throw "The environment lock marker is missing: $markerPath. Rerun setup without -VerifyOnly."
    }
    try {
        $marker = Get-Content -LiteralPath $markerPath -Raw | ConvertFrom-Json
    } catch {
        throw "The environment lock marker is invalid: $markerPath. Rerun setup without -VerifyOnly."
    }
    if ($marker.schema_version -ne 1 -or
        [string]$marker.python_version -ne $PythonVersion -or
        [string]$marker.requirements_sha256 -ne (Get-GmlFileSha256 $Requirements)) {
        throw "The Python environment does not match $Requirements. Rerun setup without -VerifyOnly."
    }
    $expectedPackages = @($marker.packages | ForEach-Object { [string]$_ } | Sort-Object)
    $actualPackages = @(Get-PackageInventory $Uv $Python)
    if (($expectedPackages -join "`n") -cne ($actualPackages -join "`n")) {
        throw "The Python environment package inventory has changed. Rerun setup without -VerifyOnly."
    }
}

function Test-EnvironmentMarker([string]$Venv, [string]$PythonVersion, [string]$Requirements) {
    $markerPath = Join-Path $Venv ".gml-environment.json"
    try {
        $marker = Get-Content -LiteralPath $markerPath -Raw | ConvertFrom-Json
        return $marker.schema_version -eq 1 -and [string]$marker.python_version -eq $PythonVersion -and
            [string]$marker.requirements_sha256 -eq (Get-GmlFileSha256 $Requirements)
    } catch {
        return $false
    }
}

function Resolve-Profile {
    if (-not [string]::IsNullOrWhiteSpace($Profile)) {
        $normalizedProfile = switch ($Profile.ToLowerInvariant()) {
            "minimal" { "Minimal" }
            "rag" { "Rag" }
            "voice" { "Voice" }
            "images" { "Images" }
            "full" { "Full" }
        }
        return $normalizedProfile
    }
    if ($ExistingProfile -in @("Minimal", "Rag", "Voice", "Images", "Full")) {
        return $ExistingProfile
    }
    if ($NonInteractive -or $VerifyOnly) { return "Minimal" }
    Write-Host "Select an installation profile:"
    Write-Host "  1. Minimal - application only (recommended for the first start)"
    Write-Host "  2. Rag     - local memory search"
    Write-Host "  3. Voice   - Rag plus local speech recognition and text-to-speech"
    Write-Host "  4. Images  - Rag plus ComfyUI"
    Write-Host "  5. Full    - Rag, voice, and ComfyUI"
    $choice = Read-Host "Profile [1]"
    if ([string]::IsNullOrWhiteSpace($choice)) { $choice = "1" }
    $profiles = @{ "1" = "Minimal"; "2" = "Rag"; "3" = "Voice"; "4" = "Images"; "5" = "Full" }
    if (-not $profiles.ContainsKey($choice)) {
        throw "Unknown profile: $choice"
    }
    return $profiles[$choice]
}

function Resolve-InferenceRoot {
    if (-not [string]::IsNullOrWhiteSpace($InferenceHome)) {
        return [System.IO.Path]::GetFullPath($InferenceHome)
    }
    $configured = Get-SetupSetting "GM_INFERENCE_HOME"
    if ($configured) { return Resolve-SetupPath $configured }
    foreach ($base in @($env:LOCALAPPDATA, $env:APPDATA)) {
        if ($base) { return Join-Path $base "gm-lab\inference" }
    }
    throw "LOCALAPPDATA is unavailable. Pass -InferenceHome."
}

function Assert-Node([string]$Node) {
    $raw = (& $Node --version).Trim().TrimStart("v")
    $version = [version]($raw.Split("-")[0])
    $supported = (($version.Major -eq 20 -and $version -ge [version]"20.19.0") -or
        ($version.Major -ge 22 -and $version -ge [version]"22.12.0"))
    if (-not $supported) {
        throw "Node.js 20.19+ or 22.12+ is required. Found $version."
    }
}

function Assert-Rust([string]$Cargo) {
    $raw = (& $Cargo --version)
    if ($raw -notmatch 'cargo\s+(\d+\.\d+\.\d+)') {
        throw "Cannot determine the Cargo version: $raw"
    }
    if ([version]$matches[1] -lt [version]"1.85.0") {
        throw "Rust/Cargo 1.85+ is required. Found $($matches[1])."
    }
}

function Ensure-WindowsRustToolchain {
    $rustup = Get-RequiredCommand "rustup" "Install Rust from https://rustup.rs/."
    $toolchainFile = Get-Content -LiteralPath (Join-Path $RepoRoot "rust-toolchain.toml") -Raw
    $channel = [regex]::Match($toolchainFile, '(?m)^channel\s*=\s*"([^"\r\n]+)"').Groups[1].Value
    $arch = switch ([System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()) {
        "X64" { "x86_64" }
        "Arm64" { "aarch64" }
        "X86" { "i686" }
    }
    if (-not $channel -or -not $arch) { throw "Cannot resolve the pinned Windows Rust toolchain." }
    $toolchain = "$channel-$arch-pc-windows-msvc"
    $installed = @(& $rustup "toolchain" "list" | ForEach-Object { ($_ -split '\s+', 2)[0] })
    if ($LASTEXITCODE -ne 0) { throw "Cannot list Rust toolchains through rustup." }
    if ($toolchain -notin $installed) {
        Invoke-Checked $rustup @("toolchain", "install", $toolchain, "--profile", "minimal")
    }
    return $toolchain
}

function Assert-WindowsBuildPrerequisites {
    if ([Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT) { return }

    $vswhere = Join-Path ${env:ProgramFiles(x86)} "Microsoft Visual Studio\Installer\vswhere.exe"
    if (-not (Test-Path -LiteralPath $vswhere -PathType Leaf)) {
        throw "Visual Studio Build Tools 2022 with Desktop development with C++ is required."
    }
    $installation = @(& $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath)
    if ($LASTEXITCODE -ne 0 -or $installation.Count -eq 0 -or [string]::IsNullOrWhiteSpace($installation[0])) {
        throw "Visual Studio Build Tools 2022 is missing the MSVC C++ toolchain."
    }

    $kits = Get-ItemProperty "HKLM:\SOFTWARE\Microsoft\Windows Kits\Installed Roots" -ErrorAction SilentlyContinue
    $kitsRoot = if ($null -ne $kits) { [string]$kits.KitsRoot10 } else { "" }
    $sdkFound = $false
    if (-not [string]::IsNullOrWhiteSpace($kitsRoot)) {
        $includeRoot = Join-Path $kitsRoot "Include"
        if (Test-Path -LiteralPath $includeRoot -PathType Container) {
            foreach ($directory in @(Get-ChildItem -LiteralPath $includeRoot -Directory -ErrorAction SilentlyContinue)) {
                if (Test-Path -LiteralPath (Join-Path $directory.FullName "um\Windows.h") -PathType Leaf) {
                    $sdkFound = $true
                    break
                }
            }
        }
    }
    if (-not $sdkFound) {
        throw "Windows 10/11 SDK is required. Add it through Visual Studio Installer."
    }

    $webViewClient = "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"
    $webViewFound = $false
    foreach ($key in @(
            "HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\$webViewClient",
            "HKLM:\SOFTWARE\Microsoft\EdgeUpdate\Clients\$webViewClient",
            "HKCU:\SOFTWARE\Microsoft\EdgeUpdate\Clients\$webViewClient"
        )) {
        $client = Get-ItemProperty $key -ErrorAction SilentlyContinue
        if ($null -ne $client -and -not [string]::IsNullOrWhiteSpace([string]$client.pv)) {
            $webViewFound = $true
            break
        }
    }
    foreach ($directory in @(
            (Join-Path ${env:ProgramFiles(x86)} "Microsoft\EdgeWebView\Application"),
            (Join-Path $env:ProgramFiles "Microsoft\EdgeWebView\Application")
        )) {
        if (Test-Path -LiteralPath $directory -PathType Container) { $webViewFound = $true }
    }
    if (-not $webViewFound) {
        throw "Microsoft Edge WebView2 Runtime is required for the desktop application."
    }
}

function Assert-Nvidia([bool]$NeedsImages) {
    $nvidiaSmi = Get-RequiredCommand "nvidia-smi" "Local models require an NVIDIA GPU and a current driver."
    Invoke-Checked $nvidiaSmi @("--query-gpu=name,driver_version", "--format=csv,noheader")
    $capabilities = & $nvidiaSmi "--query-gpu=compute_cap" "--format=csv,noheader,nounits" 2>$null
    if ($LASTEXITCODE -ne 0 -or $null -eq $capabilities) {
        throw "Cannot query the NVIDIA GPU compute capability. Update the NVIDIA driver."
    }
    $compatible = $false
    $minimumCapability = if ($NeedsImages) { 10.0 } else { 8.0 }
    foreach ($capability in @($capabilities)) {
        $parsed = 0.0
        if ([double]::TryParse(
                $capability.Trim(),
                [System.Globalization.NumberStyles]::Float,
                [System.Globalization.CultureInfo]::InvariantCulture,
                [ref]$parsed) -and $parsed -ge $minimumCapability) {
            $compatible = $true
        }
    }
    if (-not $compatible) {
        if ($NeedsImages) {
            throw "The local Images profile requires NVIDIA Blackwell (RTX 50, compute capability 10+)."
        }
        throw "Local RAG and voice require an NVIDIA Ampere GPU or newer (compute capability 8+)."
    }
}

function Assert-TorchCuda([string]$Python, [bool]$NeedsImages) {
    $minimumMajor = if ($NeedsImages) { 10 } else { 8 }
    $probe = @'
import sys
import torch

if not torch.cuda.is_available():
    raise SystemExit('PyTorch cannot use CUDA. Update the NVIDIA driver and rerun setup.')
major, minor = torch.cuda.get_device_capability()
minimum = int(sys.argv[1])
if major < minimum:
    raise SystemExit(f'GPU compute capability {major}.{minor} is below the required {minimum}.0')
if minimum == 8 and not torch.cuda.is_bf16_supported():
    raise SystemExit('This GPU/driver combination does not support the required BF16 runtime.')
print(f'CUDA ready: {torch.cuda.get_device_name(0)} (compute {major}.{minor}, torch {torch.__version__})')
'@
    Invoke-Checked $Python @("-c", $probe, $minimumMajor.ToString([Globalization.CultureInfo]::InvariantCulture))
}

function Assert-FreeSpace([string]$InferenceRoot, $Plan) {
    [int64]$missingBytes = 0
    foreach ($component in $Plan.Components) {
        $destination = Join-Path $InferenceRoot $component.destination
        if ($component.kind -eq "hf_snapshot") {
            $missing = @($component.files | Where-Object { -not (Test-Path -LiteralPath (Join-Path $destination $_) -PathType Leaf) })
            if ($missing.Count -gt 0) { $missingBytes += [int64]$component.estimated_bytes }
        } else {
            $file = Get-Item -LiteralPath $destination -ErrorAction SilentlyContinue
            if ($null -eq $file -or $file.PSIsContainer -or $file.Length -ne [int64]$component.estimated_bytes) {
                $missingBytes += [int64]$component.estimated_bytes
            }
        }
    }
    if ($Plan.NeedsRuntime -and -not (Test-Path -LiteralPath (Join-Path $Plan.RuntimeVenv "Scripts\python.exe"))) {
        $missingBytes += $(if ($Plan.NeedsFullRuntime) { 8GB } else { 256MB })
    }
    if ($Plan.Comfy.Mode -eq "managed" -and -not (Test-Path -LiteralPath (Join-Path $InferenceRoot "image\.venv\Scripts\python.exe"))) {
        $missingBytes += 8GB
    }
    if ($missingBytes -eq 0) { return }

    $fullPath = [System.IO.Path]::GetFullPath($InferenceRoot)
    $driveRoot = [System.IO.Path]::GetPathRoot($fullPath)
    if ([string]::IsNullOrWhiteSpace($driveRoot)) { return }
    $drive = [System.IO.DriveInfo]::new($driveRoot)
    if ($drive.AvailableFreeSpace -lt $missingBytes) {
        $need = [math]::Ceiling($missingBytes / 1GB)
        $free = [math]::Floor($drive.AvailableFreeSpace / 1GB)
        throw "Not enough free space on $driveRoot`: approximately $need GiB required, $free GiB available."
    }
}

function Test-PinnedUv([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return $false }
    try {
        $version = [string](& $Path --version 2>$null)
        return $LASTEXITCODE -eq 0 -and $version.Trim() -match "^uv\s+$([regex]::Escape($UvVersion))(?:\s|$)"
    } catch {
        return $false
    }
}

function Get-Uv([string]$InferenceRoot) {
    $installDir = Join-Path $InferenceRoot "uv\$UvVersion"
    $uv = Join-Path $installDir "uv.exe"
    if (Test-PinnedUv $uv) { return $uv }
    foreach ($command in @(Get-Command "uv.exe" -CommandType Application -All -ErrorAction SilentlyContinue)) {
        if (Test-PinnedUv $command.Source) { return $command.Source }
    }
    if ($VerifyOnly) {
        throw "uv $UvVersion was not found. Rerun setup without -VerifyOnly."
    }

    Write-Step "Installing uv $UvVersion"
    $stagingDir = Join-Path $installDir (".install-" + [Guid]::NewGuid().ToString("N"))
    $installer = Join-Path $stagingDir "uv-installer.ps1"
    $stagedUv = Join-Path $stagingDir "uv.exe"
    $previousInstallDir = $env:UV_INSTALL_DIR
    $previousUnmanagedInstall = $env:UV_UNMANAGED_INSTALL
    [void][System.IO.Directory]::CreateDirectory($stagingDir)
    try {
        Invoke-WebRequest $UvInstallerUrl -UseBasicParsing -OutFile $installer | Out-Null
        $actualInstallerSha256 = Get-GmlFileSha256 $installer
        if ($actualInstallerSha256 -ne $UvInstallerSha256) {
            throw "The uv installer checksum is invalid. Expected $UvInstallerSha256, found $actualInstallerSha256."
        }
        $env:UV_INSTALL_DIR = $stagingDir
        $env:UV_UNMANAGED_INSTALL = $stagingDir
        Invoke-Checked "powershell.exe" @("-NoProfile", "-ExecutionPolicy", "Bypass", "-File", $installer)
        if (-not (Test-PinnedUv $stagedUv)) {
            throw "The uv installer did not produce a working uv $UvVersion."
        }
        if (Test-PinnedUv $uv) { return $uv }
        try {
            if (Test-Path -LiteralPath $uv -PathType Leaf) {
                [System.IO.File]::Replace($stagedUv, $uv, (Join-Path $stagingDir "uv.previous.exe"))
            } else {
                [System.IO.File]::Move($stagedUv, $uv)
            }
        } catch {
            if (-not (Test-PinnedUv $uv)) { throw }
        }
    } finally {
        $env:UV_INSTALL_DIR = $previousInstallDir
        $env:UV_UNMANAGED_INSTALL = $previousUnmanagedInstall
        Remove-Item -LiteralPath $stagingDir -Recurse -Force -ErrorAction SilentlyContinue
    }
    return $uv
}

function Ensure-Venv(
    [string]$Uv,
    [string]$PythonVersion,
    [string]$Venv,
    [string]$Requirements
) {
    $python = Join-Path $Venv "Scripts\python.exe"
    if (Test-EnvironmentMarker $Venv $PythonVersion $Requirements) {
        try {
            Assert-LockedEnvironment $Uv $python $Venv $PythonVersion $Requirements
            Write-Host "Reusing $Venv"
            return $python
        } catch {
            Write-Warning "Repairing $Venv. $($_.Exception.Message)"
        }
    }
    $create = -not (Test-Path -LiteralPath $python -PathType Leaf)
    $recreate = $false
    if (-not $create) {
        try {
            $recreate = (Get-PythonVersion $python) -ne $PythonVersion
        } catch {
            $recreate = $true
        }
    }
    if ($recreate) {
        Write-Host "Recreating $Venv with Python $PythonVersion"
        Invoke-Checked $Uv @("python", "install", "--no-bin", "--no-registry", $PythonVersion)
        Invoke-Checked $Uv @("venv", "--clear", "--python", $PythonVersion, $Venv)
    } elseif ($create) {
        Invoke-Checked $Uv @("python", "install", "--no-bin", "--no-registry", $PythonVersion)
        Invoke-Checked $Uv @("venv", "--python", $PythonVersion, $Venv)
    }
    Invoke-Checked $Uv @("pip", "sync", "--python", $python, $Requirements)
    Invoke-Checked $Uv @("pip", "check", "--python", $python)
    Write-EnvironmentMarker $Uv $python $Venv $Requirements
    return $python
}

function Ensure-ComfyUi([string]$Git, [string]$ComfyDir) {
    $gitDir = Join-Path $ComfyDir ".git"
    if (-not (Test-Path -LiteralPath $gitDir -PathType Container)) {
        if (Test-Path -LiteralPath $ComfyDir) {
            $items = @(Get-ChildItem -LiteralPath $ComfyDir -Force)
            if ($items.Count -gt 0) {
                throw "The ComfyUI directory exists but is not a Git checkout: $ComfyDir"
            }
        }
        New-Item -ItemType Directory -Force -Path (Split-Path $ComfyDir -Parent) | Out-Null
        Invoke-Checked $Git @("clone", "--filter=blob:none", $ComfyRepository, $ComfyDir)
    }
    $origin = ([string](& $Git -C $ComfyDir "remote" "get-url" "origin" 2>$null)).Trim()
    if ($LASTEXITCODE -ne 0 -or $origin.TrimEnd("/") -ne $ComfyRepository.TrimEnd("/")) {
        throw "The ComfyUI directory has a different Git origin: $ComfyDir. Start it and pass -ComfyUrl to reuse it."
    }
    $current = [string](& $Git -C $ComfyDir "rev-parse" "HEAD" 2>$null)
    if ($current -eq $ComfyRevision -and (Test-Path -LiteralPath (Join-Path $ComfyDir "main.py") -PathType Leaf)) {
        Assert-ComfyUi $Git $ComfyDir
        Write-Host "Reusing $ComfyDir"
        return
    }
    $changes = @(& $Git -C $ComfyDir "status" "--porcelain" "--untracked-files=no")
    if ($LASTEXITCODE -ne 0 -or $changes.Count -gt 0) {
        throw "The managed ComfyUI checkout has local changes: $ComfyDir. Start it and pass -ComfyUrl to reuse it."
    }
    & $Git -C $ComfyDir "cat-file" "-e" "$ComfyRevision`^{commit}" 2>$null
    if ($LASTEXITCODE -ne 0) {
        Invoke-Checked $Git @("-C", $ComfyDir, "fetch", "--depth", "1", "origin", $ComfyRevision)
    }
    Invoke-Checked $Git @("-C", $ComfyDir, "checkout", "--detach", $ComfyRevision)
    Assert-ComfyUi $Git $ComfyDir
}

function Assert-ComfyUi([string]$Git, [string]$ComfyDir) {
    if (-not (Test-Path -LiteralPath (Join-Path $ComfyDir ".git") -PathType Container)) {
        throw "The managed ComfyUI checkout was not found: $ComfyDir"
    }
    $current = ([string](& $Git -C $ComfyDir "rev-parse" "HEAD" 2>$null)).Trim()
    if ($LASTEXITCODE -ne 0 -or $current -ne $ComfyRevision) {
        throw "ComfyUI revision mismatch: expected $ComfyRevision, found $current"
    }
    if (-not (Test-Path -LiteralPath (Join-Path $ComfyDir "main.py") -PathType Leaf)) {
        throw "The managed ComfyUI checkout is incomplete: main.py is missing. Rerun setup without -VerifyOnly."
    }
    $changes = @(& $Git -C $ComfyDir "status" "--porcelain" "--untracked-files=no")
    if ($LASTEXITCODE -ne 0) {
        throw "Cannot inspect the managed ComfyUI checkout: $ComfyDir"
    }
    if (-not [string]::IsNullOrWhiteSpace(($changes -join "`n"))) {
        throw "The managed ComfyUI checkout has local changes: $ComfyDir. Start it and pass -ComfyUrl to reuse it."
    }
}

function Confirm-RestrictedLicenses($Plan, $PreviousState) {
    $restricted = @($Plan.Components | Where-Object { $_.PSObject.Properties["restricted"] -and $_.restricted -and $_.id -notin $PreviousState })
    if ($restricted.Count -eq 0 -or $AcceptRestrictedModelLicenses) { return }
    Write-Host ""
    if ($restricted.id -contains "reranker") {
        Write-Warning "The managed jina-reranker-v3 uses CC BY-NC 4.0 (non-commercial only)."
    }
    if ($restricted.id -contains "omnivoice") {
        Write-Warning "OmniVoice model weights use CC BY-NC (non-commercial only)."
    }
    if (@($restricted | Where-Object id -like "image-*").Count -gt 0) {
        Write-Warning "The Comfy-Org source does not declare a separate license for the FP4 text encoder/VAE."
    }
    Write-Host "Details: THIRD_PARTY_NOTICES.md"
    if ($NonInteractive) {
        throw "Review the notices and pass -AcceptRestrictedModelLicenses."
    }
    $answer = Read-Host "Type ACCEPT to continue"
    if ($answer -cne "ACCEPT") { throw "Setup cancelled because the licenses were not accepted." }
}

function Set-ManagedEnv([string]$InferenceRoot, $Plan) {
    $envPath = Join-Path $RepoRoot ".env"
    $existing = if (Test-Path -LiteralPath $envPath -PathType Leaf) {
        [System.IO.File]::ReadAllText($envPath, [System.Text.Encoding]::UTF8)
    } else {
        ""
    }
    $pattern = "(?ms)^$([regex]::Escape($ManagedEnvStart))\r?\n.*?^$([regex]::Escape($ManagedEnvEnd))\r?\n?"
    $existing = [regex]::Replace($existing, $pattern, "").TrimEnd()
    $values = [ordered]@{
        GM_INFERENCE_HOME = $InferenceRoot.Replace("\", "/")
        GM_RAG_ENABLED = $Plan.Embedder.Source -ne "off"
        GM_RAG_RERANK_ENABLED = $Plan.Reranker.Source -ne "off"
        GM_STT_ENABLED = $Plan.Stt
        GM_TTS_ENABLED = $Plan.Tts
        GM_IMAGE_ENABLED = $true
        GM_IMAGE_PROVIDER = $(if ($Plan.Comfy.Mode -eq "off") { "grok" } else { "local" })
    }
    if ($Plan.Embedder.Source -eq "existing") { $values.GM_RAG_EMBEDDINGS_MODEL = $Plan.Embedder.Path.Replace("\", "/") }
    if ($Plan.Reranker.Source -eq "existing") { $values.GM_RAG_RERANK_MODEL = $Plan.Reranker.Path.Replace("\", "/") }
    if ($Plan.Comfy.Mode -eq "external") { $values.IMAGE_COMFY_URL = $Plan.Comfy.Url }
    $serverPort = Resolve-ServerPort $Plan.Comfy
    if ($serverPort) { $values.GM_PORT = $serverPort }
    if ($Plan.NeedsRuntime -and $Plan.RuntimeLock -like "*requirements-comfy.lock") { $values.GMLAB_COMFY_BRIDGE = "1" }
    if ($Plan.Comfy.Mode -eq "managed") { $values.IMAGE_COMFY_PORT = [string](Get-ManagedComfyPort) }
    $lines = @($ManagedEnvStart)
    foreach ($entry in $values.GetEnumerator()) {
        if ($UserEnv.ContainsKey($entry.Key)) { continue }
        $value = if ($entry.Value -is [bool]) { $entry.Value.ToString().ToLowerInvariant() } else { '"' + $entry.Value + '"' }
        $lines += "$($entry.Key)=$value"
    }
    $lines += $ManagedEnvEnd
    $block = $lines -join "`r`n"
    $body = if ($existing) { "$existing`r`n`r`n$block" } else { $block }
    Write-Utf8FileAtomically $envPath ($body + "`r`n")
}

function Build-WebInterface([string]$WebFingerprint) {
    $dist = Join-Path $RepoRoot "web\dist"
    if ($BuildProfile -eq "fast" -and $BuildState -and
        $BuildState.PSObject.Properties["web_source_fingerprint"] -and
        $BuildState.web_source_fingerprint -eq $WebFingerprint -and
        (Test-Path -LiteralPath (Join-Path $dist "index.html") -PathType Leaf) -and
        $BuildState.web_dist_fingerprint -eq (Get-GmlTreeFingerprint $RepoRoot $dist)) {
        Write-Host "Reusing the web interface."
        return
    }
    Write-Step "Building the web interface"
    $node = Get-RequiredCommand "node" "Install Node.js 20 LTS or 22+."
    Assert-Node $node
    $npm = Get-RequiredCommand "npm" "Install Node.js with npm."
    Push-Location (Join-Path $RepoRoot "web")
    try {
        $stamp = Join-Path $RepoRoot "web\node_modules\.taleshift-install"
        $packages = Get-GmlFileSetFingerprint $RepoRoot @(Get-Item -LiteralPath "package.json", "package-lock.json")
        if ($BuildProfile -eq "release" -or
            -not (Test-Path -LiteralPath "node_modules\.bin\vite.cmd" -PathType Leaf) -or
            -not (Test-Path -LiteralPath $stamp -PathType Leaf) -or
            [IO.File]::ReadAllText($stamp) -ne $packages) {
            Invoke-Checked $npm @("ci")
            Write-Utf8FileAtomically $stamp $packages
        }
        Invoke-Checked $npm @("run", "build")
    } finally {
        Pop-Location
    }
}

function Ensure-ApplicationBuild {
    try {
        [void](Assert-GmlBuildState $RepoRoot $BuildProfile $BuildState)
        Write-Host "Reusing the TaleShift $BuildProfile build."
        return
    } catch {
    }
    $paths = @("fast", "release") | ForEach-Object { Get-GmlExecutablePath $RepoRoot $_ }
    $running = Get-Process -Name "gml-app" -ErrorAction SilentlyContinue | Where-Object { $_.Path -in $paths }
    if ($running) { throw "TaleShift is running. Close the desktop window or run .\server.cmd stop before rebuilding." }
    Assert-WindowsBuildPrerequisites
    $previousToolchain = $env:RUSTUP_TOOLCHAIN
    $sourceFingerprint = Get-GmlSourceFingerprint $RepoRoot
    $webFingerprint = Get-GmlSourceFingerprint $RepoRoot -WebOnly
    Push-Location $RepoRoot
    try {
        if ([Environment]::OSVersion.Platform -eq [PlatformID]::Win32NT) {
            $env:RUSTUP_TOOLCHAIN = Ensure-WindowsRustToolchain
        }
        $cargo = Get-RequiredCommand "cargo" "Install Rust through rustup."
        Assert-Rust $cargo
        Build-WebInterface $webFingerprint
        Write-Step "Building TaleShift ($BuildProfile)"
        Invoke-Checked $cargo @("build", "-p", "gml-app", "--profile", $BuildProfile, "--locked")
    } finally {
        $env:RUSTUP_TOOLCHAIN = $previousToolchain
        Pop-Location
    }
    Assert-GmlLaunchable $Executable
    if ($sourceFingerprint -ne (Get-GmlSourceFingerprint $RepoRoot)) {
        throw "TaleShift sources changed during the build. Run .\setup.cmd -BuildOnly again."
    }
    $build = [ordered]@{
        schema_version = 1
        build_profile = $BuildProfile
        source_fingerprint = $sourceFingerprint
        web_source_fingerprint = $webFingerprint
        executable_sha256 = Get-GmlFileSha256 $Executable
        web_dist_fingerprint = Get-GmlTreeFingerprint $RepoRoot (Join-Path $RepoRoot "web\dist")
    } | ConvertTo-Json
    Write-Utf8FileAtomically $BuildStatePath ($build + "`n")
}

function Update-SetupEnvironment([string]$Uv, [string]$Version, [string]$Venv, [string]$Requirements) {
    $python = Join-Path $Venv "Scripts\python.exe"
    if ($VerifyOnly) {
        Assert-LockedEnvironment $Uv $python $Venv $Version $Requirements
        return $python
    }
    Write-Step "Preparing $Venv"
    return Ensure-Venv $Uv $Version $Venv $Requirements
}

$BuildStatePath = Join-Path $RepoRoot "target\taleshift-build.json"
$BuildState = Get-GmlBuildState $RepoRoot
if ($BuildProfile) {
    $BuildProfile = $BuildProfile.ToLowerInvariant()
} elseif ($VerifyOnly -or $SkipBuild) {
    $BuildProfile = Get-GmlActiveProfile $BuildState
} elseif ($BuildOnly) {
    $BuildProfile = "fast"
} else {
    $BuildProfile = "release"
}
$Executable = Get-GmlExecutablePath $RepoRoot $BuildProfile
if ($BuildOnly) {
    if ($VerifyOnly) { [void](Assert-GmlBuildState $RepoRoot $BuildProfile $BuildState) } else { Ensure-ApplicationBuild }
    return
}
if ($ComfyUrl -and $InstallComfyUI) { throw "Choose -ComfyUrl or -InstallComfyUI." }

$envFile = Join-Path $RepoRoot ".env"
$ExecutableEnv = Read-SetupEnvFile (Join-Path (Split-Path $Executable -Parent) ".env")
$SetupEnv = Read-SetupEnvFile $envFile
$UserEnv = Read-SetupEnvFile $envFile -UserOnly
$InferenceRoot = Resolve-InferenceRoot
$configuredRoot = Get-SetupSetting "GM_INFERENCE_HOME"
$ExistingInferenceRoot = if ($configuredRoot) { Resolve-SetupPath $configuredRoot } else { $InferenceRoot }
if ($InferenceHome -and (Get-SetupSetting "GM_INFERENCE_HOME" -UserOnly) -and $InferenceRoot -ne $ExistingInferenceRoot) {
    throw "-InferenceHome conflicts with GM_INFERENCE_HOME. Update the existing setting to change directories."
}
if ($ComfyUrl -and (Get-SetupSetting "IMAGE_COMFY_URL" -UserOnly) -and
    (ConvertTo-ComfyUrl $ComfyUrl) -ne (ConvertTo-ComfyUrl (Get-SetupSetting "IMAGE_COMFY_URL" -UserOnly))) {
    throw "-ComfyUrl conflicts with IMAGE_COMFY_URL. Update the existing setting to change instances."
}
$installStatePath = Join-Path $InferenceRoot "install.json"
$previousInstall = $null
if (Test-Path -LiteralPath $installStatePath -PathType Leaf) {
    try { $previousInstall = Get-Content -LiteralPath $installStatePath -Raw | ConvertFrom-Json } catch { }
}
$ExistingProfile = if ($previousInstall -and $previousInstall.PSObject.Properties["profile"]) { [string]$previousInstall.profile } else { "" }
$PreviousSchema = if ($previousInstall -and $previousInstall.PSObject.Properties["schema_version"]) { $previousInstall.schema_version } else { 0 }
$PreviousManagedImages = if ($PreviousSchema -eq 3 -and $previousInstall.PSObject.Properties["managed_comfy"]) {
    $previousInstall.managed_comfy -eq $true
} elseif ($PreviousSchema -eq 3 -and $previousInstall.PSObject.Properties["components"]) {
    "image-diffusion" -in $previousInstall.components
} else {
    $PreviousSchema -eq 2 -and $ExistingProfile -in @("Images", "Full")
}
$acceptedModels = @()
if ($previousInstall -and $previousInstall.PSObject.Properties["restricted_models"]) {
    $acceptedModels = @($previousInstall.restricted_models)
} elseif ($PreviousSchema -eq 2 -and $ExistingProfile -in @("Rag", "Voice", "Images", "Full")) {
    $acceptedModels = @("reranker")
    if ($ExistingProfile -in @("Images", "Full")) { $acceptedModels += @("image-text-encoder", "image-vae") }
}
if (-not $OmniVoiceOnly) {
    $SelectedProfile = Resolve-Profile
    $Plan = Resolve-SetupPlan $InferenceRoot $SelectedProfile
}
$previousHfToken = $env:HF_TOKEN
$previousHfHubToken = $env:HUGGING_FACE_HUB_TOKEN
$previousHfHome = $env:HF_HOME
$previousHfHubCache = $env:HF_HUB_CACHE
$previousHfTelemetry = $env:HF_HUB_DISABLE_TELEMETRY
$previousUvCache = $env:UV_CACHE_DIR
$previousUvPythonInstall = $env:UV_PYTHON_INSTALL_DIR
Remove-Item Env:HF_TOKEN -ErrorAction SilentlyContinue
Remove-Item Env:HUGGING_FACE_HUB_TOKEN -ErrorAction SilentlyContinue

try {
    Write-Host "TaleShift setup"
    if ($OmniVoiceOnly) {
        Install-OmniVoice $InferenceRoot
        return
    }
    Write-Host "Profile:        $SelectedProfile"
    Write-Host "Inference home: $InferenceRoot"
    Write-SetupPlan $Plan
    $managedImages = $Plan.Comfy.Mode -eq "managed"
    if ($Plan.NeedsBf16 -or $managedImages) { Assert-Nvidia $managedImages }
    if ($managedImages) { $git = Get-RequiredCommand "git" "Install Git for Windows." }

    if ($VerifyOnly) {
        if (-not $SkipBuild) { [void](Assert-GmlBuildState $RepoRoot $BuildProfile $BuildState) }
    } else {
        Confirm-RestrictedLicenses $Plan $acceptedModels
        Assert-FreeSpace $InferenceRoot $Plan
        if (-not $SkipBuild) { Ensure-ApplicationBuild }
        if ($Plan.Comfy.Mode -eq "external" -and -not (Test-ComfyEndpoint $Plan.Comfy.Url)) {
            Write-Warning "ComfyUI is offline at $($Plan.Comfy.Url). Start it before generating images."
        }
    }
    if ($Plan.NeedsRuntime) {
        $env:UV_CACHE_DIR = Join-Path $InferenceRoot "uv-cache"
        $env:UV_PYTHON_INSTALL_DIR = Join-Path $InferenceRoot "uv-python"
        $env:HF_HOME = Join-Path $InferenceRoot "hf"
        $env:HF_HUB_CACHE = Join-Path $env:HF_HOME "hub"
        $env:HF_HUB_DISABLE_TELEMETRY = "1"
        $uv = Get-Uv $InferenceRoot
        $runtimePython = Update-SetupEnvironment $uv $RuntimePythonVersion $Plan.RuntimeVenv $Plan.RuntimeLock
        if ($Plan.NeedsBf16) { Assert-TorchCuda $runtimePython $false }
        if ($managedImages) {
            $imageRoot = Join-Path $InferenceRoot "image"
            $comfyDir = Join-Path $imageRoot "ComfyUI"
            if ($VerifyOnly) { Assert-ComfyUi $git $comfyDir } else { Ensure-ComfyUi $git $comfyDir }
            $imagePython = Update-SetupEnvironment $uv $ImagePythonVersion (Join-Path $imageRoot ".venv") (Join-Path $RepoRoot "sidecar\requirements-image.lock")
            Assert-TorchCuda $imagePython $true
        }

        if ($Plan.Components.Count -gt 0) {
            Write-Step $(if ($VerifyOnly) { "Verifying models" } else { "Checking managed models" })
            $modelArguments = @((Join-Path $RepoRoot "sidecar\install_models.py"), "--home", $InferenceRoot, "--accept-restricted")
            foreach ($component in $Plan.Components) { $modelArguments += @("--component", $component.id) }
            if ($VerifyOnly) { $modelArguments += "--verify-only" }
            $env:HF_TOKEN = if ($previousHfToken) { $previousHfToken } else { $previousHfHubToken }
            Invoke-Checked $runtimePython $modelArguments
            Remove-Item Env:HF_TOKEN -ErrorAction SilentlyContinue
        }
        if ($VerifyOnly -and $Plan.Comfy.Mode -eq "external" -and -not (Test-ComfyEndpoint $Plan.Comfy.Url)) {
            throw "ComfyUI did not respond at $($Plan.Comfy.Url). Start that instance and run verification again."
        }
    }

    if (-not $VerifyOnly) {
        $acceptedModels += @($Plan.Components | Where-Object { $_.PSObject.Properties["restricted"] -and $_.restricted } | ForEach-Object id)
        $state = [ordered]@{
            schema_version = 3
            profile = $SelectedProfile
            components = @($Plan.Components | ForEach-Object id)
            restricted_models = @($acceptedModels | Sort-Object -Unique)
            managed_comfy = $managedImages
        } | ConvertTo-Json
        Write-Utf8FileAtomically $installStatePath ($state + "`n")
        Set-ManagedEnv $InferenceRoot $Plan
    }

    Write-Host "`nDone." -ForegroundColor Green
    if ($VerifyOnly) {
        Write-Host "Profile $SelectedProfile passed verification."
    } elseif ($SkipBuild -and -not (Test-Path -LiteralPath $Executable -PathType Leaf)) {
        Write-Host "Build the application with .\setup.cmd -BuildOnly."
    } else {
        Write-Host "Start with .\run.cmd or .\server.cmd start."
    }
} finally {
    foreach ($item in @(
            @{ Name = "HF_TOKEN"; Value = $previousHfToken },
            @{ Name = "HUGGING_FACE_HUB_TOKEN"; Value = $previousHfHubToken },
            @{ Name = "HF_HOME"; Value = $previousHfHome },
            @{ Name = "HF_HUB_CACHE"; Value = $previousHfHubCache },
            @{ Name = "HF_HUB_DISABLE_TELEMETRY"; Value = $previousHfTelemetry },
            @{ Name = "UV_CACHE_DIR"; Value = $previousUvCache },
            @{ Name = "UV_PYTHON_INSTALL_DIR"; Value = $previousUvPythonInstall }
        )) {
        if ($null -eq $item.Value) {
            Remove-Item "Env:$($item.Name)" -ErrorAction SilentlyContinue
        } else {
            Set-Item "Env:$($item.Name)" $item.Value
        }
    }
}
