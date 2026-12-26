function Blocked($e) {
    for (; $e; $e = $e.InnerException) {
        if ($e.HResult -in -2147024671, -2147024670 -or $e.NativeErrorCode -in 225, 226) { return $true }
    }
    $false
}
function Run($program, $verb) {
    $ErrorActionPreference = 'Continue'
    try {
        $said = @(& $program $verb 2>&1 | ForEach-Object { "$_" })
    } catch {
        if (Blocked $_.Exception) { return 'error blocked' }
        return 'error exec'
    }
    if ($LASTEXITCODE -eq 0) { return 'ok' }
    $word = 'unknown'
    foreach ($line in $said) {
        if ($line -cmatch '^rokan-agent: ([a-z_]+)$') { $word = $Matches[1] }
    }
    "error $word"
}
