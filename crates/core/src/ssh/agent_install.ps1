$ErrorActionPreference = 'Stop'
@RUN@
function Install {
    $me = [Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
    if (-not $me.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) { return 'error root' }
    $dir = 'C:\Program Files\Rokan Agent'
    $copy = "$dir\rokan-agent.@TOKEN@.exe"
    try {
        if (-not (Test-Path -LiteralPath $dir)) {
            $acl = New-Object Security.AccessControl.DirectorySecurity
            $acl.SetSecurityDescriptorSddlForm('@SDDL@')
            [void][IO.Directory]::CreateDirectory($dir, $acl)
        }
        [IO.File]::Copy(@FILE@, $copy)
        if ((Get-FileHash -LiteralPath $copy -Algorithm SHA256).Hash -ne '@SUM@') { return 'error sum' }
        Run $copy 'install'
    } catch {
        if (Blocked $_.Exception) { return 'error blocked' }
        return 'error file'
    } finally {
        Remove-Item -LiteralPath $copy -Force -ErrorAction SilentlyContinue
    }
}
[Console]::Out.WriteLine("rokan-agent @TOKEN@ install $(Install)")
exit 0
