$ErrorActionPreference = 'Stop'
$program = 'C:\Program Files\Rokan Agent\rokan-agent.exe'
$os = 'none'
$init = 'none'
if ([Environment]::OSVersion.Version.Build -ge 17763) {
    $os = 'Windows'
    $init = 'service'
}
$arch = switch ($env:PROCESSOR_ARCHITECTURE) {
    'AMD64' { 'x86_64' }
    'ARM64' { 'aarch64' }
    default { $_ }
}
$me = [Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
$admin = $me.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
$root = if ($admin) { 'root' } else { 'none' }
$version = '-'
$sum = '-'
$run = 'absent'
$service = Get-ItemProperty -LiteralPath 'HKLM:\SYSTEM\CurrentControlSet\Services\rokan-agent' -ErrorAction SilentlyContinue
if ($service -and $service.ImagePath -notlike "*$program*") {
    $run = 'absent foreign'
} elseif (Test-Path -LiteralPath $program) {
    $sum = (Get-FileHash -LiteralPath $program -Algorithm SHA256).Hash.ToLowerInvariant()
    $ErrorActionPreference = 'Continue'
    $version = & $program version 2>$null
    $status = @(& $program status 2>$null)
    $code = $LASTEXITCODE
    $running = (Get-Service -Name 'rokan-agent' -ErrorAction SilentlyContinue).Status -eq 'Running'
    $run = if ($code -eq 3 -or (-not $admin -and ($code -eq 0 -or $running))) { 'denied' }
    elseif ($code -eq 0) { "running $("$($status[0])".Split(' ')[1])" }
    else { 'stopped' }
}
[Console]::Out.WriteLine("rokan-agent @TOKEN@ probe $os $arch $init $root 0 $version $sum $run")
exit 0
