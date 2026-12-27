# Keep signed bytes off the PowerShell text pipeline, including on Windows PowerShell 5.1.
# The two Cargo workspaces have separate lockfiles. Build the host signing tool once.
# artifact.json carries the list of open-source components (notices.txt), which the website shows and setup does not
# install. A list without russh or gpui-kit is incomplete and stops packaging.
param(
    [Parameter(Mandatory)][ValidatePattern('^[0-9]+\.[0-9]+\.[0-9]+$')][string]$Version,
    [Parameter(Mandatory)][string]$Agents,
    [Parameter(Mandatory)][string]$Seed,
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
$url = "https://github.com/velunor-dev/rokan/releases/download/v$Version/$file"
$Agents = (Resolve-Path -LiteralPath $Agents).Path
$Seed = (Resolve-Path -LiteralPath $Seed).Path
$NotesDir = (Resolve-Path -LiteralPath $NotesDir).Path
$Out = (New-Item -ItemType Directory -Force -Path $Out).FullName
$payload = Join-Path $Out ([guid]::NewGuid().ToString())
$utf8 = [Text.UTF8Encoding]::new($false)

function Invoke-Cargo {
    & cargo @args
    if ($LASTEXITCODE) { throw "cargo $args failed ($LASTEXITCODE)" }
}

function Write-NativeOutput($Path, $Program) {
    $start = [Diagnostics.ProcessStartInfo]::new()
    $start.FileName = $Program
    $start.WorkingDirectory = $root
    $start.Arguments = ($args | ForEach-Object { '"' + $_ + '"' }) -join ' '
    $start.UseShellExecute = $false
    $start.RedirectStandardOutput = $true
    $stream = [IO.File]::Create($Path)
    try {
        $process = [Diagnostics.Process]::Start($start)
        $process.StandardOutput.BaseStream.CopyTo($stream)
        $process.WaitForExit()
        if ($process.ExitCode) { throw "$Program failed ($($process.ExitCode))" }
    } finally {
        $stream.Dispose()
    }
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
    $release = "$base\release\rokan-release.exe"
    Invoke-Cargo build --locked --release -p rokan-update --bin rokan-release
    $derived = & $release public-key $Seed
    if ($LASTEXITCODE -or $derived -cne $PublicKey) { throw 'Signing seed does not match the public key' }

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
    Write-NativeOutput "$Out\notices.txt" python -X utf8 apple/scripts/acknowledgments.py windows
    $notices = [IO.File]::ReadAllText("$Out\notices.txt")
    foreach ($component in 'russh','gpui-kit') {
        if ($notices -cnotmatch "(?m)^$component ") { throw "notices.txt lacks $component" }
    }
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
    $feed = "$Out\appcast.xml"
    Write-NativeOutput $feed $release appcast --version $Version --url $url --file $setup --notes-dir $NotesDir --minimum-system 10.0.17763 --seed $Seed
    $hash = (Get-FileHash $setup -Algorithm SHA256).Hash.ToLowerInvariant()
    $size = (Get-Item $setup).Length
    $artifact = [ordered]@{file=$file; size=$size; sha256=$hash; url=$url; appcast=[IO.File]::ReadAllText($feed); notices=$notices}
    [IO.File]::WriteAllText("$Out\artifact.json", ($artifact | ConvertTo-Json -Compress), $utf8)
    "version=$Version setup=${hash}:$size"
} finally {
    foreach ($name in $previous.Keys) { [Environment]::SetEnvironmentVariable($name, $previous[$name]) }
    Pop-Location
    if (Test-Path -LiteralPath $payload) { Remove-Item -LiteralPath $payload -Recurse -Force }
}
