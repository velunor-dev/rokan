# Run in a disposable Windows account. update-e2e.ps1 dot-sources the same fixture.
# Only the copied manifests change. The test machine vendors the desktop graph,
# so the temporary root workspace builds just the CLI and release tool. Agent
# placeholders exercise packaging without running or downloading remote agents.
# A caller's CARGO_TARGET_DIR persists across runs, so repeat builds are
# incremental; without one, both workspaces build inside the disposable fixture.
# The source copy keeps a fixed path under that directory: Cargo hashes crates
# outside the desktop workspace by absolute path, so a new path would rebuild
# them into new directories on every run.
# Start-Process gives the feed file to rokan-release as its stdout. A PowerShell
# 5.1 pipeline would re-encode the signed bytes.
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path "$PSScriptRoot\..\..\..").Path
$install = "$env:LOCALAPPDATA\Programs\Rokan"
$app = "$install\rokan-desktop.exe"
$link = Join-Path ([Environment]::GetFolderPath('Programs')) 'Rokan.lnk'
$current = 'HKCU:\Software\Microsoft\Windows\CurrentVersion'
$uninstall = "$current\Uninstall\Rokan"
$run = "$current\Run"
$protocol = 'HKCU:\Software\Classes\rokan'
$updates = "$env:LOCALAPPDATA\Rokan\updates"
$utf8 = [Text.UTF8Encoding]::new($false)

function Test-Check($Name, $Condition) {
    if (!$Condition) { throw $Name }
    Write-Host "PASS $Name"
    $script:passed++
}

function Wait-Check($Name, [scriptblock]$Condition, $Seconds = 90) {
    $until = [DateTime]::UtcNow.AddSeconds($Seconds)
    do {
        if (& $Condition) { Test-Check $Name $true; return }
        Start-Sleep -Milliseconds 250
    } while ([DateTime]::UtcNow -lt $until)
    throw "$Name timed out"
}

function Get-InstalledApp {
    Get-Process -Name rokan-desktop -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $app }
}

function Invoke-Setup($File, [string[]]$Arguments = @()) {
    $proc = [Diagnostics.Process]::Start($File, ($Arguments -join ' '))
    if (!$proc.WaitForExit(120000) -or $proc.ExitCode -ne 0) { throw "Setup failed: $File $Arguments" }
}

function Remove-Installation {
    if (Test-Path "$install\setup.exe") {
        Invoke-Setup "$install\setup.exe" @('--uninstall')
        Wait-Check 'uninstall finished' { !(Test-Path $uninstall) -and !(Test-Path $install) }
    }
}

function New-TestPackages {
    $source = "$env:CARGO_TARGET_DIR\fixture"
    if (Test-Path $source) { Remove-Item -LiteralPath $source -Recurse -Force }
    New-Item -Type Directory -Path "$source\desktop","$source\crates","$work\agents" | Out-Null
    Copy-Item "$root\LICENSE","$root\rust-toolchain.toml" $source
    Copy-Item "$root\apple" $source -Recurse
    Copy-Item "$root\vendor" $source -Recurse
    Get-ChildItem "$root\desktop" -Exclude target | Copy-Item -Destination "$source\desktop" -Recurse
    Get-ChildItem "$root\crates" -Directory -Exclude agent | Copy-Item -Destination "$source\crates" -Recurse
    Copy-Item "$root\desktop\Cargo.lock" $source
    $manifest = [IO.File]::ReadAllText("$root\Cargo.toml").Replace('members = ["crates/*"]', 'members = ["crates/cli", "crates/update"]')
    [IO.File]::WriteAllText("$source\Cargo.toml", $manifest, $utf8)
    if (Test-Path C:\rokan\cargo-desktop.toml) {
        New-Item -Type Directory -Path "$source\.cargo" | Out-Null
        Copy-Item C:\rokan\cargo-desktop.toml "$source\.cargo\config.toml"
    }
    foreach ($os in 'linux','darwin') {
        foreach ($arch in 'x86_64','aarch64') {
            [IO.File]::WriteAllText("$work\agents\rokan-agent-$os-$arch", "fixture $os $arch")
        }
    }
    [IO.File]::WriteAllText("$work\agents\rokan-agent-windows-x86_64.exe", 'fixture windows x86_64')
    $bytes = [byte[]]::new(32)
    $rng = [Security.Cryptography.RandomNumberGenerator]::Create()
    try { $rng.GetBytes($bytes) } finally { $rng.Dispose() }
    [IO.File]::WriteAllText($seed, [Convert]::ToBase64String($bytes))
    Push-Location $source
    try {
        & cargo build --release -p rokan-update --bin rokan-release
        if ($LASTEXITCODE) { throw 'Cannot build rokan-release' }
        $key = & $release public-key $seed
        if ($LASTEXITCODE) { throw 'Cannot derive public key' }
        foreach ($version in '0.0.1','0.0.2') {
            $toml = [IO.File]::ReadAllText("$root\desktop\Cargo.toml") -replace '(?m)^version = "[0-9.]+"', ('version = "' + $version + '"')
            [IO.File]::WriteAllText("$source\desktop\Cargo.toml", $toml, $utf8)
            & cargo tree --manifest-path desktop/Cargo.toml --depth 0 | Out-Null
            if ($LASTEXITCODE) { throw 'Cannot resolve test version' }
            foreach ($lang in 'en','zh-Hans') { [IO.File]::WriteAllText("$work\$version.$lang.md", "Rokan note $version $lang") }
            & .\desktop\scripts\package.ps1 -EndToEnd -Version $version -Agents "$work\agents" -NotesDir $work `
                -FeedUrl "${prefix}appcast.xml" -PublicKey $key -Out "$work\$version" | Out-Host
            $app = "$env:CARGO_TARGET_DIR\x86_64-pc-windows-msvc\release\rokan-desktop.exe"
            $image = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($app))
            Test-Check "embedded update settings $version" ($image.Contains("${prefix}appcast.xml") -and $image.Contains($key) -and
                $image.Contains("Rokan note $version en") -and $image.Contains("Rokan note $version zh-Hans"))
            $image = $null
            $exe = "$work\$version\Rokan-$version-setup.exe"
            $url = "${prefix}Rokan-$version-setup.exe"
            $signing = Start-Process $release -NoNewWindow -Wait -PassThru -RedirectStandardOutput "$work\$version\appcast.xml" -ArgumentList `
                "appcast --version $version --url $url --file `"$exe`" --notes-dir `"$work`" --minimum-system 10.0.17763 --seed `"$seed`""
            if ($signing.ExitCode) { throw 'Cannot sign the update feed' }
            $xml = [IO.File]::ReadAllText("$work\$version\appcast.xml")
            Test-Check "package $version" ($xml.Contains("url=`"$url`"") -and $xml.Contains("length=`"$((Get-Item $exe).Length)`"") -and
                $xml.Contains('<!-- sparkle-signatures:'))
        }
    } finally { Pop-Location }
}

function Start-TestServer {
    Start-Job -ArgumentList $prefix,$work -ScriptBlock {
        param($prefix,$work)
        $ErrorActionPreference = 'Stop'
        $listener = [Net.HttpListener]::new()
        $listener.Prefixes.Add($prefix)
        try {
            $listener.Start()
            [IO.File]::WriteAllText("$work\listening", $prefix)
            while ($listener.IsListening) {
                $pending = $listener.GetContextAsync()
                while (!$pending.Wait(500)) { if (Test-Path "$work\stop") { return } }
                $context = $pending.Result
                $response = $context.Response
                try {
                    $name = $context.Request.Url.AbsolutePath
                    if ($name -in '/appcast.xml','/Rokan-0.0.2-setup.exe') {
                        $bytes = [IO.File]::ReadAllBytes("$work$name")
                        $response.ContentLength64 = $bytes.Length
                        [IO.File]::AppendAllText("$work\requests", "$name`n")
                        $response.OutputStream.Write($bytes, 0, $bytes.Length)
                    } else { $response.StatusCode = 404 }
                } finally { $response.Close() }
            }
        } finally { $listener.Close() }
    }
}

function Test-Setup {
    Copy-Item "$work\0.0.1\appcast.xml" $feed
    Invoke-Setup $first
    Wait-Check 'initial launch' { (Get-InstalledApp) -and (Test-Path $record) -and ((Get-Content $record) -match '^launched 0\.0\.1 ') }
    foreach ($name in 'rokan.exe','rokan-desktop.exe','setup.exe','LICENSE') {
        Test-Check $name ((Get-Item "$install\$name").Length -gt 0)
    }
    foreach ($agent in Get-ChildItem "$work\agents") {
        Test-Check $agent.Name ((Get-FileHash "$install\agents\$($agent.Name)").Hash -eq (Get-FileHash $agent.FullName).Hash)
    }
    $cached = "$work\cached.exe"
    Copy-Item $second $cached
    $sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
    $mutex = [Threading.Mutex]::new($false, "Global\Rokan.Setup.$sid")
    try {
        if (!$mutex.WaitOne(0)) { throw 'Setup already running' }
        try {
            $blocked = [Diagnostics.Process]::Start($cached, "--update --wait $PID")
            Test-Check 'busy setup rejects update before PID wait' ($blocked.WaitForExit(10000) -and
                $blocked.ExitCode -ne 0 -and @(Get-Content "$updates\setup.log").Count -gt 0)
        } finally { $mutex.ReleaseMutex() }
    } finally { $mutex.Dispose() }
    $finished = [Diagnostics.Process]::Start($app, '--mock welcome-empty --hidden')
    Test-Check 'forwarding process exited' ($finished.WaitForExit(15000) -and $finished.ExitCode -eq 0)
    $logged = (Get-Item "$updates\setup.log").Length
    $blocked = [Diagnostics.Process]::Start($cached, "--update --wait $($finished.Id)")
    Test-Check 'new running instance prevents replacement' ($blocked.WaitForExit(30000) -and $blocked.ExitCode -ne 0 -and
        (Get-InstalledApp) -and (Get-Item $app).VersionInfo.FileVersion -eq '0.0.1' -and
        (Get-FileHash $cached).Hash -eq (Get-FileHash $second).Hash -and (Get-Item "$updates\setup.log").Length -gt $logged)
    $entry = Get-ItemProperty $uninstall
    Test-Check 'autostart off by default' ($null -eq (Get-ItemProperty -Path $run -ErrorAction SilentlyContinue).Rokan)
    Test-Check 'uninstall entry' ($entry.DisplayVersion -eq '0.0.1' -and $entry.DisplayName -eq 'Rokan' -and
        $entry.Publisher -eq 'Rokan' -and $entry.DisplayIcon -eq $app -and $entry.InstallLocation -eq $install -and
        $entry.UninstallString -eq ('"' + $install + '\setup.exe" --uninstall') -and
        $entry.NoRepair -eq 1 -and $entry.NoModify -eq 1 -and $entry.EstimatedSize -gt 0)
    Test-Check 'URL protocol' ((Get-Item $protocol).GetValueNames() -contains 'URL Protocol' -and
        (Get-Item "$protocol\shell\open\command").GetValue('') -eq ('"' + $app + '" "%1"'))
    $shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut($link)
    Test-Check 'shortcut target' ($shortcut.TargetPath -eq $app)
    $menu = (New-Object -ComObject Shell.Application).NameSpace((Split-Path $link))
    Test-Check 'shortcut AUMID' ($menu.ParseName('Rokan.lnk').ExtendedProperty('System.AppUserModel.ID') -ceq 'dev.rokan.Rokan')
    $old = Get-InstalledApp
    [IO.File]::WriteAllText($record, '')
    Remove-Item "$install\LICENSE"
    Invoke-Setup $first
    Wait-Check 'same-version repair and restart' {
        (Test-Path "$install\LICENSE") -and (Get-InstalledApp) -and (Get-InstalledApp).Id -ne $old.Id -and ((Get-Content $record) -match '^launched 0\.0\.1 ')
    }
    $old = Get-InstalledApp
    $updater = [Diagnostics.Process]::Start($second, "--update --wait $($old.Id) --relaunch")
    Invoke-Setup $app @('--quit')
    Test-Check 'silent update' ($updater.WaitForExit(90000) -and $updater.ExitCode -eq 0)
    Wait-Check 'updated app relaunched' { (Get-InstalledApp) -and (Get-InstalledApp).Id -ne $old.Id -and ((Get-Content $record) -match '^launched 0\.0\.2 ') }
    Test-Check 'updated version' ((Get-Item $app).VersionInfo.FileVersion -eq '0.0.2' -and (Get-ItemProperty $uninstall).DisplayVersion -eq '0.0.2')
    Test-Check 'setup log' ((Get-Content "$updates\setup.log" -Tail 1) -eq '0.0.2 Ok(())')
    $old = Get-InstalledApp
    [IO.File]::WriteAllText($record, '')
    $refused = [Diagnostics.Process]::Start($first, "--update --wait $($old.Id) --relaunch")
    Invoke-Setup $app @('--quit')
    Test-Check 'failed update reports an error' ($refused.WaitForExit(90000) -and $refused.ExitCode -ne 0)
    Wait-Check 'app relaunched after a failed update' { (Get-InstalledApp) -and (Get-InstalledApp).Id -ne $old.Id -and ((Get-Content $record) -match '^launched 0\.0\.2 ') }
    Test-Check 'failed update kept the version' ((Get-Item $app).VersionInfo.FileVersion -eq '0.0.2')
    if (!$hadRun) { New-Item $run | Out-Null }
    New-ItemProperty $run -Name Rokan -Value ('"' + $app + '" --hidden') | Out-Null
    $environment = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
    $raw = [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames
    $original = $environment.GetValue('Path', $null, $raw)
    if ($null -ne $original) { $kind = $environment.GetValueKind('Path') }
    try {
        $environment.SetValue('Path', "$original;$install", [Microsoft.Win32.RegistryValueKind]::ExpandString)
        Remove-Installation
        Test-Check 'only installation removed from PATH' ($environment.GetValue('Path', $null, $raw) -ceq [string]$original)
    } finally {
        if ($null -eq $original) { $environment.DeleteValue('Path', $false) }
        else { $environment.SetValue('Path', $original, $kind) }
        $environment.Dispose()
    }
    $late = [Diagnostics.Process]::Start($cached, "--update --wait $($finished.Id)")
    Test-Check 'late Ready handoff cannot reinstall after uninstall' ($late.WaitForExit(30000) -and
        $late.ExitCode -ne 0 -and !(Test-Path $install) -and !(Test-Path $uninstall))
    Test-Check 'installation removed' (!(Test-Path $link) -and !(Test-Path $protocol) -and !(Get-InstalledApp))
    Test-Check 'Run value removed' ($null -eq (Get-ItemProperty -Path $run -ErrorAction SilentlyContinue).Rokan)
    Test-Check 'user data preserved' ([IO.File]::ReadAllText($sentinel) -eq 'keep')
}

function Invoke-Fixture([scriptblock]$Checks) {
    $script:passed = 0
    $failed = 0
    $work = Join-Path $env:TEMP ("rokan-" + [guid]::NewGuid())
    $seed = "$work\test.seed"
    $first = "$work\0.0.1\Rokan-0.0.1-setup.exe"
    $second = "$work\0.0.2\Rokan-0.0.2-setup.exe"
    $feed = "$work\appcast.xml"
    $record = "$work\record"
    $sentinel = "$env:APPDATA\Rokan\$([guid]::NewGuid())"
    $previous = $env:ROKAN_UPDATE_TEST_RECORD
    $target = $env:CARGO_TARGET_DIR
    $server = $null
    $owned = $false
    try {
        $local = "$env:LOCALAPPDATA\Rokan"
        $roaming = "$env:APPDATA\Rokan"
        $hadRun = Test-Path $run
        $hadLocal = Test-Path $local
        $hadRoaming = Test-Path $roaming
        foreach ($path in $install,$link,$protocol,$uninstall,$updates) {
            if (Test-Path $path) { throw "Existing installation or updates: $path" }
        }
        if ((Get-Process rokan-desktop -ErrorAction SilentlyContinue) -or $null -ne (Get-ItemProperty -Path $run -ErrorAction SilentlyContinue).Rokan -or
            ([Environment]::GetEnvironmentVariable('Path','User') -split ';' | Where-Object { $_.Trim('"').TrimEnd('\') -eq $install })) {
            throw 'Use a clean Windows test account'
        }
        New-Item -Type Directory -Path $work | Out-Null
        $owned = $true
        $env:CARGO_TARGET_DIR = if ($target) { $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($target) } else { "$work\target" }
        $release = "$env:CARGO_TARGET_DIR\release\rokan-release.exe"
        $env:ROKAN_UPDATE_TEST_RECORD = $record
        $port = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
        $port.Start()
        $prefix = "http://127.0.0.1:$($port.LocalEndpoint.Port)/"
        $port.Stop()
        $server = Start-TestServer
        Wait-Check 'loopback listener' { if ($server.State -eq 'Failed') { Receive-Job $server }; Test-Path "$work\listening" } 20
        New-TestPackages
        New-Item -Type Directory -Force -Path $roaming | Out-Null
        [IO.File]::WriteAllText($sentinel, 'keep')
        & $Checks
    } catch {
        Write-Host "FAIL $($_.Exception.Message) at line $($_.InvocationInfo.ScriptLineNumber)"
        Get-Content $record,"$work\requests","$updates\setup.log" -ErrorAction SilentlyContinue | Out-Host
        $failed++
    } finally {
        if ($owned) {
            if ($server) {
                [IO.File]::WriteAllText("$work\stop", '')
                Remove-Job $server -Force -ErrorAction SilentlyContinue
            }
            try { Remove-Installation } catch { Write-Host "FAIL uninstall: $_"; $failed++ }
            try {
                if ((Get-ItemProperty -Path $run -ErrorAction SilentlyContinue).Rokan -eq ('"' + $app + '" --hidden')) {
                    Remove-ItemProperty $run -Name Rokan
                }
                if (!$hadRun -and (Test-Path $run) -and !(Get-Item $run).ValueCount -and !(Get-Item $run).SubKeyCount) {
                    Remove-Item $run
                }
                foreach ($path in $sentinel,$updates) {
                    if (Test-Path $path) { Remove-Item -LiteralPath $path -Force -Recurse }
                }
                if (!$hadLocal -and (Test-Path $local)) { [IO.Directory]::Delete($local) }
                if (!$hadRoaming -and (Test-Path $roaming)) { [IO.Directory]::Delete($roaming) }
                Test-Check 'fixture cleanup' (!(Test-Path $install) -and !(Test-Path $link) -and !(Test-Path $protocol) -and !(Test-Path $uninstall))
            } catch {
                Write-Host "FAIL cleanup: $_"
                $failed++
            }
            $env:ROKAN_UPDATE_TEST_RECORD = $previous
            $env:CARGO_TARGET_DIR = $target
            try { Remove-Item -LiteralPath $work -Force -Recurse } catch { Write-Host "FAIL workspace cleanup: $_"; $failed++ }
        }
        Write-Host "SUMMARY passed=$script:passed failed=$failed"
    }
    if ($failed) { exit 1 }
}

if ($MyInvocation.InvocationName -ne '.') { Invoke-Fixture { Test-Setup } }
