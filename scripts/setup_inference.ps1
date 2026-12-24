function Read-SetupEnvFile([string]$Path, [switch]$UserOnly) {
    $values = [System.Collections.Generic.Dictionary[string,string]]::new([StringComparer]::OrdinalIgnoreCase)
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return $values }
    $managed = $false
    foreach ($raw in [IO.File]::ReadAllLines($Path)) {
        $line = $raw.Trim()
        if ($line -eq $ManagedEnvStart) { $managed = $true; continue }
        if ($line -eq $ManagedEnvEnd) { $managed = $false; continue }
        if ($UserOnly -and $managed) { continue }
        if ($line -cnotmatch '^(?:export +)?([A-Za-z_][A-Za-z_0-9]*)\s*=\s*(.*)$') { continue }
        $key = $Matches[1]
        if ($values.ContainsKey($key)) { continue }
        $value = $Matches[2].Trim()
        if ($value.Length -ge 2 -and $value[0] -in @('"', "'") -and $value[0] -eq $value[$value.Length - 1]) {
            $value = $value.Substring(1, $value.Length - 2)
        } else {
            $value = ($value -split ' #', 2)[0].Trim()
        }
        $values.Add($key, $value)
    }
    return $values
}

function Get-SetupSetting([string]$Name, [switch]$UserOnly) {
    $value = [Environment]::GetEnvironmentVariable($Name)
    if ($null -ne $value) { return $value }
    if ($ExecutableEnv.ContainsKey($Name)) { return $ExecutableEnv[$Name] }
    if ($UserEnv.ContainsKey($Name)) { return $UserEnv[$Name] }
    if (-not $UserOnly -and $SetupEnv.ContainsKey($Name)) { return $SetupEnv[$Name] }
    return ""
}

function Get-SetupFlag([string]$Name) {
    $useSavedFlags = $InferenceRoot -eq $ExistingInferenceRoot -and $PreviousSchema -eq 3 -and
        (-not $Profile -or ($VerifyOnly -and $SelectedProfile -eq $ExistingProfile))
    switch ((Get-SetupSetting $Name -UserOnly:(-not $useSavedFlags)).Trim().ToLowerInvariant()) {
        { $_ -in @("1", "true", "yes", "on") } { return $true }
        { $_ -in @("0", "false", "no", "off") } { return $false }
    }
    return $null
}

function Resolve-SetupPath([string]$Path, [string]$Base = $RepoRoot) {
    if (-not [IO.Path]::IsPathRooted($Path)) { $Path = Join-Path $Base $Path }
    return [IO.Path]::GetFullPath($Path)
}

function Test-LocalModel([string]$Path) {
    if (-not (Test-Path -LiteralPath (Join-Path $Path "config.json") -PathType Leaf)) { return $false }
    $weights = Get-ChildItem -LiteralPath $Path -File -ErrorAction SilentlyContinue |
        Where-Object { $_.Length -gt 0 -and $_.Name -match '^(model.*\.safetensors|pytorch_model.*\.bin)$' } |
        Select-Object -First 1
    return $null -ne $weights
}

function Find-CachedRagModel($Component, [string]$InferenceRoot) {
    $modelCache = "models--" + $Component.repo.Replace("/", "--")
    $caches = @((Get-SetupSetting "HF_HUB_CACHE"), (Get-SetupSetting "HUGGINGFACE_HUB_CACHE"))
    $hfHome = Get-SetupSetting "HF_HOME"
    $xdgCache = Get-SetupSetting "XDG_CACHE_HOME"
    if ($hfHome) { $caches += Join-Path $hfHome "hub" }
    if ($xdgCache) { $caches += Join-Path $xdgCache "huggingface\hub" }
    $caches += Join-Path $InferenceRoot "hf\hub"
    $caches += Join-Path $env:USERPROFILE ".cache\huggingface\hub"
    foreach ($cache in ($caches | Where-Object { $_ } | Select-Object -Unique)) {
        $repoCache = Join-Path (Resolve-SetupPath $cache) $modelCache
        $snapshots = Join-Path $repoCache "snapshots"
        $candidates = @((Join-Path $snapshots $Component.revision))
        $ref = Join-Path $repoCache "refs\main"
        if (Test-Path -LiteralPath $ref -PathType Leaf) {
            $revision = [IO.File]::ReadAllText($ref).Trim()
            if ($revision -match '^[a-f0-9]{40}$') { $candidates += Join-Path $snapshots $revision }
        }
        $candidates += @(Get-ChildItem -LiteralPath $snapshots -Directory -ErrorAction SilentlyContinue |
            Sort-Object LastWriteTime -Descending | Select-Object -ExpandProperty FullName)
        foreach ($path in ($candidates | Select-Object -Unique)) {
            $missing = @($Component.files | Where-Object { -not (Test-Path -LiteralPath (Join-Path $path $_) -PathType Leaf) })
            if ($missing.Count -eq 0 -and (Test-LocalModel $path)) { return $path }
        }
    }
}

function Resolve-RagModel($Component, [string]$Setting, [string]$InferenceRoot, [bool]$Enabled, [bool]$UseExisting) {
    if (-not $Enabled) { return @{ Source = "off"; Path = "" } }
    $configured = Get-SetupSetting $Setting -UserOnly
    if ($configured) {
        $sidecarDir = Get-SetupSetting "GM_TTS_SPAWN_DIR"
        if (-not $sidecarDir) { $sidecarDir = "sidecar" }
        $path = Resolve-SetupPath $configured (Resolve-SetupPath $sidecarDir)
        if (-not (Test-LocalModel $path)) {
            throw "$Setting must point to an existing model folder with config.json and weights. Found: $path"
        }
        return @{ Source = "existing"; Path = $path }
    }
    $saved = (Get-SetupSetting $Setting).Trim()
    if ($UseExisting -and -not $configured -and $saved) {
        $path = Resolve-SetupPath $saved
        if (Test-LocalModel $path) { return @{ Source = "existing"; Path = $path } }
    }
    $managed = Join-Path $InferenceRoot $Component.destination
    $missing = @($Component.files | Where-Object { -not (Test-Path -LiteralPath (Join-Path $managed $_) -PathType Leaf) })
    if ($missing.Count -eq 0) { return @{ Source = "managed"; Path = $managed } }
    $cached = Find-CachedRagModel $Component $InferenceRoot
    if ($cached) { return @{ Source = "existing"; Path = $cached } }
    while (-not $NonInteractive -and -not $VerifyOnly) {
        $path = (Read-Host "Existing $($Component.id) folder, 'skip', or Enter to download $($Component.repo)").Trim().Trim('"')
        if (-not $path) { break }
        if ($path -ieq "skip") { return @{ Source = "off"; Path = "" } }
        $path = Resolve-SetupPath $path
        if (Test-LocalModel $path) { return @{ Source = "existing"; Path = $path } }
        Write-Host "No model configuration and weights found in $path."
    }
    return @{ Source = "managed"; Path = $managed }
}

function ConvertTo-ComfyUrl([string]$Address) {
    $uri = $null
    if (-not [Uri]::TryCreate($Address.Trim(), [UriKind]::Absolute, [ref]$uri) -or
        $uri.Scheme -notin @("http", "https") -or
        $uri.UserInfo -or $uri.Query -or $uri.Fragment) {
        throw "Enter a ComfyUI HTTP or HTTPS URL, for example http://127.0.0.1:8188."
    }
    return $uri.AbsoluteUri.TrimEnd('/')
}

function Test-ComfyEndpoint([string]$Url) {
    try {
        $response = Invoke-RestMethod -Uri "$Url/system_stats" -UseBasicParsing -TimeoutSec 2
        return $null -ne $response.PSObject.Properties["system"] -and
            $null -ne $response.PSObject.Properties["devices"]
    } catch {
        return $false
    }
}

function Select-ManagedComfy([string]$Address) {
    if (-not $VerifyOnly -and -not $PreviousManagedImages -and (Test-ComfyEndpoint $Address)) {
        throw "ComfyUI is already listening at $Address. Pass -ComfyUrl to reuse it or set IMAGE_COMFY_PORT to a free port."
    }
    return @{ Mode = "managed"; Url = "" }
}

function Resolve-ComfySetup([string]$InferenceRoot, [bool]$WantsImages) {
    $address = Get-SetupSetting "IMAGE_COMFY_URL" -UserOnly:($InstallComfyUI -or ($Profile -and -not $WantsImages))
    $managedAddress = "http://127.0.0.1:$(Get-ManagedComfyPort)"
    if ($InstallComfyUI) {
        if ($address) { throw "ComfyUI is already configured. Use its URL or remove that configuration before requesting a managed installation." }
        return Select-ManagedComfy $managedAddress
    }
    if ($ComfyUrl) { $address = $ComfyUrl }
    if ($address) {
        $address = ConvertTo-ComfyUrl $address
        return @{ Mode = "external"; Url = $address }
    }
    $imageRoot = Join-Path $InferenceRoot "image"
    $managedReady = (Test-Path -LiteralPath (Join-Path $imageRoot "ComfyUI\main.py") -PathType Leaf) -and
        (Test-Path -LiteralPath (Join-Path $imageRoot "\.venv\Scripts\python.exe") -PathType Leaf)
    if (-not $WantsImages -and ($Profile -or -not $PreviousManagedImages)) { return @{ Mode = "off"; Url = "" } }
    if (-not $VerifyOnly -or $PreviousSchema -ne 3) {
        foreach ($candidate in (@("http://127.0.0.1:8189", $managedAddress, "http://127.0.0.1:8188", "http://127.0.0.1:8000") | Select-Object -Unique)) {
            if ($PreviousManagedImages -and $managedReady -and $candidate -eq $managedAddress) { continue }
            if (Test-ComfyEndpoint $candidate) {
                Write-Host "Found ComfyUI at $candidate"
                return @{ Mode = "external"; Url = $candidate }
            }
        }
    }
    if ($PreviousManagedImages) { return @{ Mode = "managed"; Url = "" } }
    if ($NonInteractive -or $VerifyOnly -or (-not $Profile -and $PreviousSchema -eq 3)) {
        return @{ Mode = "off"; Url = "" }
    }

    do {
        $choice = (Read-Host "ComfyUI URL, 'install' for a managed copy, or Enter to skip").Trim()
        if (-not $choice) { return @{ Mode = "off"; Url = "" } }
        if ($choice -ieq "install") { return Select-ManagedComfy $managedAddress }
        try { $address = ConvertTo-ComfyUrl $choice } catch { Write-Host $_.Exception.Message; continue }
        return @{ Mode = "external"; Url = $address }
    } while ($true)
}

function Resolve-ServerPort($Comfy) {
    if ($Comfy.Mode -ne "external") { return "" }
    $uri = [Uri]$Comfy.Url
    if (-not $uri.IsLoopback) { return "" }
    $port = Get-SetupSetting "GM_PORT"
    if ($port -and $port -ne [string]$uri.Port) { return $port }
    if (-not $port -and $uri.Port -ne 8000) { return "" }
    if (Get-SetupSetting "GM_PORT" -UserOnly) {
        Write-Warning "TaleShift and ComfyUI are both configured for port $($uri.Port). Set GM_PORT to a different port."
        return ""
    }
    return $(if ($uri.Port -eq 8001) { "8002" } else { "8001" })
}

function Get-ManagedComfyPort {
    $port = Get-SetupSetting "IMAGE_COMFY_PORT"
    if ($port -match '^\d{1,5}$' -and [int]$port -gt 0 -and [int]$port -le 65535) { return [int]$port }
    return 8188
}

function Resolve-SetupPlan([string]$InferenceRoot, [string]$SelectedProfile) {
    $manifest = Get-Content -LiteralPath (Join-Path $RepoRoot "sidecar\models.json") -Raw | ConvertFrom-Json
    $comfy = Resolve-ComfySetup $InferenceRoot ($SelectedProfile -in @("Images", "Full"))
    $rag = Get-SetupFlag "GM_RAG_ENABLED"
    if ($null -eq $rag) { $rag = $SelectedProfile -ne "Minimal" -or [bool](Get-SetupSetting "GM_RAG_EMBEDDINGS_MODEL" -UserOnly) }
    $rerank = Get-SetupFlag "GM_RAG_RERANK_ENABLED"
    if ($null -eq $rerank) { $rerank = $SelectedProfile -ne "Minimal" -or [bool](Get-SetupSetting "GM_RAG_RERANK_MODEL" -UserOnly) }
    $stt = Get-SetupFlag "GM_STT_ENABLED"
    $sttPath = Get-SetupSetting "GM_STT_MODEL" -UserOnly
    if ($null -eq $stt) { $stt = $SelectedProfile -in @("Voice", "Full") -or [bool]$sttPath }
    if ($stt -and $sttPath) {
        $sttPath = Resolve-SetupPath $sttPath
        if (-not (Test-Path -LiteralPath (Join-Path $sttPath "config.json") -PathType Leaf) -or
            -not ((Test-Path -LiteralPath (Join-Path $sttPath "model.bin") -PathType Leaf) -or (Test-LocalModel $sttPath))) {
            throw "GM_STT_MODEL must point to a local Whisper or faster-whisper model directory."
        }
        Write-Host "Whisper:        $sttPath (existing)"
    }
    $tts = Get-SetupFlag "GM_TTS_ENABLED"
    if ($null -eq $tts) { $tts = $SelectedProfile -in @("Voice", "Full") }
    $useExisting = $InferenceRoot -eq $ExistingInferenceRoot
    $embedder = Resolve-RagModel ($manifest.components | Where-Object id -eq "embedder") "GM_RAG_EMBEDDINGS_MODEL" $InferenceRoot $rag $useExisting
    $rag = $embedder.Source -ne "off"
    $reranker = Resolve-RagModel ($manifest.components | Where-Object id -eq "reranker") "GM_RAG_RERANK_MODEL" $InferenceRoot ($rag -and $rerank) $useExisting
    $components = @($manifest.components | Where-Object {
        switch -Wildcard ($_.id) {
            "embedder" { $embedder.Source -eq "managed" }
            "reranker" { $reranker.Source -eq "managed" }
            "stt-*" { $stt -and -not $sttPath }
            "tts-*" { $tts }
            "image-*" { $comfy.Mode -eq "managed" }
        }
    })
    $needsFullRuntime = $rag -or $stt -or $tts -or $comfy.Mode -eq "managed"
    $runtimeVenv = Join-Path $InferenceRoot "runtime\.venv"
    $runtimeLock = Join-Path $RepoRoot "sidecar\requirements-runtime.lock"
    $useFullRuntime = $needsFullRuntime -or (Test-EnvironmentMarker $runtimeVenv $RuntimePythonVersion $runtimeLock)
    return @{
        Comfy = $comfy
        Embedder = $embedder
        Reranker = $reranker
        Stt = $stt
        Tts = $tts
        Components = $components
        NeedsRuntime = $rag -or $stt -or $tts -or $comfy.Mode -ne "off"
        NeedsFullRuntime = $needsFullRuntime
        NeedsBf16 = $rag -or $tts
        RuntimeVenv = if ($useFullRuntime) { $runtimeVenv } else { Join-Path $InferenceRoot "comfy\.venv" }
        RuntimeLock = if ($useFullRuntime) { $runtimeLock } else { Join-Path $RepoRoot "sidecar\requirements-comfy.lock" }
    }
}

function Install-OmniVoice([string]$Root) {
    $manifest = Get-Content -Raw -LiteralPath (Join-Path $RepoRoot "sidecar\models.json") | ConvertFrom-Json
    $model = $manifest.components | Where-Object id -eq "omnivoice"
    $configured = Get-SetupSetting "GM_OMNIVOICE_MODEL"
    if (-not $configured) { $configured = Get-SetupSetting "GM_VOICESTUDIO_MODEL" }
    $cached = Join-Path $env:LOCALAPPDATA "OmniVoice\hf_cache\models--k2-fsa--OmniVoice\snapshots\$($model.revision)"
    $managed = Join-Path $Root $model.destination
    $existing = if ($configured) { $configured } elseif ($VerifyOnly -or (Test-Path -LiteralPath $managed)) { $managed } else { $cached }
    $complete = [System.IO.Path]::IsPathRooted($existing) -and @($model.files | Where-Object {
        -not (Test-Path -LiteralPath (Join-Path $existing $_) -PathType Leaf)
    }).Count -eq 0
    if ($configured -and -not $complete) { throw "GM_OMNIVOICE_MODEL must point to a complete local snapshot." }
    if (-not $complete -and -not $VerifyOnly) {
        Confirm-RestrictedLicenses @{ Components = @($model) } @()
    }
    $env:UV_CACHE_DIR = Join-Path $Root "uv-cache"
    $env:UV_PYTHON_INSTALL_DIR = Join-Path $Root "uv-python"
    $uv = Get-Uv $Root
    $python = Update-SetupEnvironment $uv $RuntimePythonVersion (Join-Path $Root "omnivoice\.venv") (Join-Path $RepoRoot "sidecar\requirements-omnivoice.lock")
    Invoke-Checked $python @("-I", "-B", "-W", "ignore::SyntaxWarning", "-c", "from omnivoice import OmniVoice, VoiceClonePrompt; import scipy.signal, safetensors.torch")
    if ($configured) {
        Write-Host "OmniVoice: $configured (external model)"
        return
    }
    if ($complete -and $existing -eq $cached) {
        Write-Step "Importing local OmniVoice weights"
        foreach ($item in $model.checksums.PSObject.Properties) {
            if ((Get-FileHash -LiteralPath (Join-Path $cached $item.Name) -Algorithm SHA256).Hash -ne $item.Value) {
                throw "OmniVoice checksum mismatch: $($item.Name)"
            }
        }
        foreach ($name in $model.files) {
            $destination = Join-Path $managed $name
            New-Item -ItemType Directory -Force -Path (Split-Path -Parent $destination) | Out-Null
            Copy-Item -LiteralPath (Join-Path $cached $name) -Destination $destination
        }
    }
    $arguments = @((Join-Path $RepoRoot "sidecar\install_models.py"), "--home", $Root, "--component", "omnivoice", "--accept-restricted")
    if ($VerifyOnly) { $arguments += "--verify-only" }
    Invoke-Checked $python $arguments
}

function Write-SetupPlan($Plan) {
    if ($Plan.Comfy.Mode -eq "external") { Write-Host "ComfyUI:        $($Plan.Comfy.Url) (existing)" }
    if ($Plan.Comfy.Mode -eq "managed") { Write-Host "ComfyUI:        managed" }
    foreach ($role in @("Embedder", "Reranker")) {
        if ($Plan[$role].Source -eq "existing") { Write-Host ("{0,-16}{1} (existing)" -f "$($role):", $Plan[$role].Path) }
    }
    if ($Plan.Components.Count) { Write-Host "Managed models: $($Plan.Components.id -join ', ')" }
}
