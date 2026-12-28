# Build the Windows installer. release.sh signs the update feed for it on Linux.
# The two Cargo workspaces have separate lockfiles.
param(
    [Parameter(Mandatory)][ValidatePattern('^[0-9]+\.[0-9]+\.[0-9]+$')][string]$Version,
    [Parameter(Mandatory)][string]$Agents,
    [Parameter(Mandatory)][string]$NotesDir,
    [Parameter(Mandatory)][string]$FeedUrl,
    [Parameter(Mandatory)][string]$PublicKey,
    [Parameter(Mandatory)][string]$Out,
    [switch]$EndToEnd
)
$ErrorActionPreference = 'Stop'
$root = Split-Path (Split-Path $PSScriptRoot)
$target = 'x86_64-pc-windows-msvc'
$file = "Rokan-$Version-setup.exe"
$Agents = (Resolve-Path -LiteralPath $Agents).Path
$NotesDir = (Resolve-Path -LiteralPath $NotesDir).Path
$Out = (New-Item -ItemType Directory -Force -Path $Out).FullName
$payload = Join-Path $Out ([guid]::NewGuid().ToString())

function Invoke-Cargo {
    & cargo @args
    if ($LASTEXITCODE) { throw "cargo $args failed ($LASTEXITCODE)" }
}

function Test-Dependencies($Path) {
    $deps = (& $dumpbin /nologo /dependents $Path) -match '^\s+\S+\.dll\s*$'
    if ($LASTEXITCODE -or !$deps) { throw "Cannot inspect $Path" }
    if ($deps -match '^\s*(vcruntime|msvcp|msvcr\d|concrt|vcomp)') { throw "Dynamic VC runtime in $Path" }
}

Push-Location $root
$previous = @{}
foreach ($name in 'ROKAN_VERSION','ROKAN_FEED_URL','ROKAN_ED_PUBLIC_KEY','ROKAN_RELEASE_NOTES_DIR','ROKAN_SETUP_PAYLOAD','CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS') {
    $previous[$name] = [Environment]::GetEnvironmentVariable($name)
}
try {
    $manifest = Get-Content desktop/Cargo.toml
    if ($manifest -cnotcontains ('version = "' + $Version + '"')) { throw "Expected desktop version $Version" }
    $vs = & "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -latest -property installationPath
    $dumpbin = (Get-ChildItem "$vs\VC\Tools\MSVC\*\bin\Hostx64\x64\dumpbin.exe" | Select-Object -Last 1).FullName
    $base = if ($env:CARGO_TARGET_DIR) { $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($env:CARGO_TARGET_DIR) } else { "$root\target" }
    $desktop = if ($env:CARGO_TARGET_DIR) { $base } else { "$root\desktop\target" }
    $bin = "$desktop\$target\release"

    $env:ROKAN_VERSION = $Version
    $env:ROKAN_FEED_URL = $FeedUrl
    $env:ROKAN_ED_PUBLIC_KEY = $PublicKey
    $env:ROKAN_RELEASE_NOTES_DIR = $NotesDir
    $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = '-C target-feature=+crt-static'
    $features = @()
    if ($EndToEnd) { $features = @('--features', 'e2e') }
    Invoke-Cargo build --locked --release --target $target --manifest-path desktop/Cargo.toml -p rokan-desktop @features
    Invoke-Cargo build --locked --release --target $target -p rokan-cli
    $app = "$bin\rokan-desktop.exe"
    $cli = "$base\$target\release\rokan.exe"
    Test-Dependencies $app
    Test-Dependencies $cli
    New-Item -ItemType Directory -Path "$payload\agents" | Out-Null
    Copy-Item -LiteralPath $app,$cli,"$root\LICENSE" -Destination $payload
    Copy-Item "$Agents\rokan-agent-*" "$payload\agents"
    $env:ROKAN_SETUP_PAYLOAD = $payload
    Invoke-Cargo build --locked --release --target $target --manifest-path desktop/Cargo.toml -p rokan-setup @features
    Test-Dependencies "$bin\setup.exe"
    foreach ($exe in $app,"$bin\setup.exe") {
        if ((Get-Item $exe).VersionInfo.FileVersion -ne $Version) { throw "Unexpected version in $exe" }
    }
    $setup = "$Out\$file"
    Copy-Item "$bin\setup.exe" $setup -Force
    $hash = (Get-FileHash $setup -Algorithm SHA256).Hash.ToLowerInvariant()
    $size = (Get-Item $setup).Length
    "version=$Version setup=${hash}:$size"
} finally {
    foreach ($name in $previous.Keys) { [Environment]::SetEnvironmentVariable($name, $previous[$name]) }
    Pop-Location
    if (Test-Path -LiteralPath $payload) { Remove-Item -LiteralPath $payload -Recurse -Force }
}
