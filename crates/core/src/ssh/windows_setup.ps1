# Makes a Windows computer reachable for Rokan over SSH. Rokan shows the command that runs this, as administrator:
#   & ([scriptblock]::Create((irm https://dl.rokan.dev/windows.ps1))) -Key '<public key>' [-Port 22] [-From lan|tailscale|any]
#   ... -Remove takes back what was installed here, and nothing else.
# Served as text/plain; charset=utf-8: without the charset PowerShell 5.1 reads the texts as Latin-1.
#
# An OpenSSH server that is already set up keeps its settings and only gets the key. Otherwise the optional feature of
# Windows is installed, and where that is not possible (updates managed by a company) the package that Microsoft releases
# on GitHub, checked by hash and signature. Both give the service "sshd" and the same folder in ProgramData.
#
# A server set up here accepts keys only, and only from the chosen addresses. That is written into sshd_config as well as
# into the firewall rule, because the firewall may be off. The settings are in place before the server starts for the
# first time, so it never offers passwords. The first line of sshd_config tells later runs that the settings are ours.
# New settings are checked before the server stops, and it has to listen with them and the firewall has to let them
# through; otherwise the old ones, which stay in sshd_config.rokan-old, come back. It is content with IPv6 alone when
# another program has the port, but the address handed out is IPv4, so that one counts. Host keys are made by the first
# start, and without them sshd cannot check anything. A server without settings must not start by itself: it would make
# its own, which allow passwords.
#
# The package starts the server as the last step of its installation, so settings that admit nobody are written before it.
# They are also what comes back when the real ones fail, and they are deleted when the package cannot be installed. The
# rule the package adds to the firewall lets in any address of a private network, so it is removed. The package can be
# uninstalled without it. A port in use is looked for before anything is installed: the server would end right after its
# start, and the package reports that without a reason.
#
# Windows removes the feature only when it restarts. Until then the service is still there and the feature
# cannot be added again, so a new installation has to wait for the restart.
#
# The last line of the output is what the user pastes into Rokan: user@address:port and the fingerprint of the host key.
# sshd itself says which key file, port and host keys count, so an existing server may use its own. It is asked for a
# connection from the local network, with -q: redirecting its complaints about outdated options hangs it in an SSH session.
# C:\ProgramData\Rokan\ssh.json notes the source and the keys for -Remove. The source is what really happened: "feature" and
# "package" are written right after that installation, "service" stands for a server that was there without settings, or
# whose note is lost, and "existing" for one with settings of its own. -Remove uninstalls only the first two, puts back
# the start type of the third, and takes only the noted keys out of the key files, of which each account may have its own.
# "rule" holds the port, addresses, profiles and state of a firewall rule of our name that was there before us. -Remove
# puts them back, and deletes the rule only when there was none.
# The note is UTF-8 without a mark, which Get-Content of PowerShell 5.1 would misread. Key files are read byte for byte
# (Latin-1), so comments in any encoding stay as they are.
#
# -Remove acts on that note as an administrator, and anyone may create folders in C:\ProgramData. So the folder and the
# note have to belong to the system or the Administrators, with access for nobody else; otherwise this stops before it
# changes anything and leaves them alone. The agent keeps its data in the same folder with the same permissions. A new
# folder has them from the start.
#
# The same goes for C:\ProgramData\ssh, whose owner could swap sshd_config at any time: it must not be a link, must belong
# to the system or the Administrators, and nobody else may write to it. A new one is made before the server is installed,
# with the permissions sshd gives it, so everyone who signed in may still read it. Settings that are already there have to
# pass the same check: whoever made the folder first still owns the files in it after the folder has been taken over.
param([string]$Key, [int]$Port = 22, [ValidateSet('lan', 'tailscale', 'any')][string]$From = 'lan', [switch]$Remove)

$ErrorActionPreference = 'Stop'
$feature = 'OpenSSH.Server~~~~0.0.1.0'
$rule = 'OpenSSH-Server-In-TCP'
$mark = '# Written by Rokan. The first value of a setting counts.'
$packageRule = 'OpenSSH SSH Server Preview (sshd)'
$release = 'https://github.com/PowerShell/Win32-OpenSSH/releases/download/10.4.0.0p1-Preview/'
$packages = @{
    AMD64 = 'OpenSSH-Win64-v10.4.0.0.msi', '788d8643464a01eb63640a2fd746f9ed23d106b5a901a35f88dc8cd40e446ac9'
    ARM64 = 'OpenSSH-ARM64-v10.4.0.0.msi', '75fa139d8975eedb706d9180f454e2148af09d417692825f383fe00610b00e21'
}
$lan = '10.0.0.0/8', '172.16.0.0/12', '192.168.0.0/16', '169.254.0.0/16', 'fc00::/7', 'fe80::/10'
$allowed = @{ lan = $lan; tailscale = $lan + '100.64.0.0/10'; any = @() }[$From]
$ssh = Join-Path $env:ProgramData 'ssh'
$config = Join-Path $ssh 'sshd_config'
$kept = Join-Path $ssh 'sshd_config.rokan-old'
$noteFolder = Join-Path $env:ProgramData 'Rokan'
$noteFile = Join-Path $noteFolder 'ssh.json'
$private = 'O:BAG:BAD:PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)'
$readable = $private + '(A;OICI;0x1200a9;;;AU)'
$writing = 0x500D0156
$admins = 'S-1-5-18', 'S-1-5-32-544'
$bytes = [Text.Encoding]::GetEncoding(28591)
$chinese = (Get-UICulture).Name -like 'zh*'

function T($zh, $en) { if ($chinese) { $zh } else { $en } }

function Protect($path) {
    $acl = New-Object Security.AccessControl.FileSecurity
    $acl.SetAccessRuleProtection($true, $false)
    foreach ($sid in $admins) {
        $who = New-Object Security.Principal.SecurityIdentifier $sid
        $acl.AddAccessRule((New-Object Security.AccessControl.FileSystemAccessRule $who, 'FullControl', 'Allow'))
    }
    $acl.SetOwner((New-Object Security.Principal.SecurityIdentifier 'S-1-5-32-544'))
    Set-Acl -Path $path -AclObject $acl
}

function Test-Private($path, $rights) {
    $sid = [Security.Principal.SecurityIdentifier]
    $acl = Get-Acl -LiteralPath $path
    $others = $acl.GetAccessRules($true, $true, $sid) |
        Where-Object { $_.AccessControlType -eq 'Allow' -and $admins -notcontains $_.IdentityReference.Value -and ([int]$_.FileSystemRights -band $rights) }
    $link = (Get-Item -LiteralPath $path -Force).Attributes -band [IO.FileAttributes]::ReparsePoint
    -not ($others -or $link -or $admins -notcontains $acl.GetOwner($sid).Value)
}

function New-Folder($path, $permissions) {
    $acl = New-Object Security.AccessControl.DirectorySecurity
    $acl.SetSecurityDescriptorSddlForm($permissions)
    if ($PSVersionTable.PSEdition -eq 'Core') { [void][IO.FileSystemAclExtensions]::CreateDirectory($acl, $path) }
    else { [void][IO.Directory]::CreateDirectory($path, $acl) }
}

function Confirm-Settings($path) {
    if (-not (Test-Private $path $writing)) {
        throw (T "$path 是链接，或可由其他用户更改，其中的设置不可信。请检查其内容，将所有者改为管理员组，仅保留系统和管理员的写入权限，再重新运行此命令。如果从未设置过 SSH，可直接删除。" "$path is a link or others may change it, so the settings in it cannot be trusted. Check what is in it, make the Administrators its owner, let only the system and the Administrators write to it, then run this command again. If SSH was never set up here, just delete it.")
    }
}

function Confirm-Private($path) {
    if (-not (Test-Private $path -1)) {
        throw (T "$noteFolder 的权限过宽，其中的记录可能已被改动。请检查并删除此文件夹，再重新运行此命令。" "Others may change $noteFolder, so its record cannot be trusted. Check the folder and delete it, then run this command again.")
    }
}

function Read-Note {
    if (Test-Path -LiteralPath $noteFolder) { Confirm-Private $noteFolder }
    if (Test-Path -LiteralPath $noteFile) {
        Confirm-Private $noteFile
        $note = [IO.File]::ReadAllText($noteFile) | ConvertFrom-Json
        if ('feature', 'package', 'service', 'existing' -notcontains $note.source) { throw (T "无法识别 $noteFile 中的安装记录，未作任何更改。" "The record in $noteFile is not known. Nothing was changed.") }
        $note
    }
}

function Save-Note($note) {
    if (-not (Test-Path -LiteralPath $noteFolder)) { New-Folder $noteFolder $private }
    Confirm-Private $noteFolder
    [IO.File]::WriteAllText($noteFile, ($note | ConvertTo-Json -Depth 4))
    Protect $noteFile
}

function Write-Config($path, $keys, $more) {
    [IO.File]::WriteAllLines($path, [string[]](@($mark, "Port $Port", "PubkeyAuthentication $keys", 'PasswordAuthentication no', 'KbdInteractiveAuthentication no', 'GSSAPIAuthentication no', '') + $more))
    Protect $path
}

function Install-Package {
    $name, $hash = $packages[$env:PROCESSOR_ARCHITECTURE]
    $file = Join-Path $env:TEMP ([guid]::NewGuid().ToString() + '.msi')
    try {
        $ProgressPreference = 'SilentlyContinue'
        Invoke-WebRequest ($release + $name) -OutFile $file -UseBasicParsing
        $signature = Get-AuthenticodeSignature $file
        if ((Get-FileHash $file -Algorithm SHA256).Hash -ne $hash -or $signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch 'O=Microsoft Corporation') {
            throw (T '下载的安装包未通过校验，已停止安装。' 'The downloaded package did not pass verification. Nothing was installed.')
        }
        $new = -not (Test-Path $config)
        if ($new) { Write-Config $config 'no' }
        $done = Start-Process msiexec -ArgumentList "/i `"$file`" /qn /norestart ADDLOCAL=Server" -Wait -PassThru
        if ($done.ExitCode -notin 0, 3010) {
            if ($new) { Remove-Item $config -Force }
            throw "msiexec: $($done.ExitCode)"
        }
    } finally { Remove-Item $file -Force -ErrorAction SilentlyContinue }
}

function Get-Product {
    $entry = Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*' | Where-Object { $_.PSObject.Properties['DisplayName'] -and $_.DisplayName -eq 'OpenSSH' } | Select-Object -First 1
    return $entry.PSChildName
}

function Get-Bin { Split-Path (Get-CimInstance Win32_Service -Filter "Name='sshd'").PathName.Trim('"') }

function Read-Settings($bin, $user, $address) {
    $found = @{}
    & (Join-Path $bin 'sshd.exe') -T -q -C "user=$user,host=$address,addr=$address" | ForEach-Object {
        $word, $value = $_ -split ' ', 2
        $found[$word] = @($found[$word]) + $value | Where-Object { $_ }
    }
    if ($LASTEXITCODE -ne 0) { throw (T '无法读取 OpenSSH 服务端的设置。' 'The settings of the OpenSSH server cannot be read.') }
    return $found
}

function Get-Print($bin, $hostKeys) {
    $order = 'ssh-ed25519', 'ecdsa-sha2-nistp256', 'ecdsa-sha2-nistp384', 'ecdsa-sha2-nistp521', 'ssh-rsa'
    $public = $hostKeys | ForEach-Object { ($_ -replace '__PROGRAMDATA__', $env:ProgramData) + '.pub' } | Where-Object { Test-Path $_ } |
        Sort-Object { $at = [array]::IndexOf($order, ((Get-Content $_ -TotalCount 1) -split ' ')[0]); if ($at -lt 0) { $order.Count } else { $at } } | Select-Object -First 1
    if ($public) { $print = ([string](& (Join-Path $bin 'ssh-keygen.exe') -lf $public) -split ' ')[1] }
    if (-not $print) { throw (T '无法读取 OpenSSH 服务端的主机密钥。' 'The host key of the OpenSSH server cannot be read.') }
    return $print
}

function Test-Ours($path) { (Test-Path $path) -and (Get-Content $path -TotalCount 1) -eq $mark }

function Get-Rule {
    $found = Get-NetFirewallRule -Name $rule -ErrorAction SilentlyContinue
    if ($found) {
        @{
            port = [string[]]($found | Get-NetFirewallPortFilter).LocalPort
            from = [string[]]($found | Get-NetFirewallAddressFilter).RemoteAddress
            profile = [string]$found.Profile
            enabled = [string]$found.Enabled
        }
    }
}

function Get-Listener { Get-NetTCPConnection -State Listen -LocalAddress 0.0.0.0 -LocalPort $Port -ErrorAction SilentlyContinue }

function Stop-Taken { throw (T "OpenSSH 服务端未能在端口 $Port 上启动，该端口可能已被占用。" "The OpenSSH server did not start on port $Port. Another program may be using the port.") }

function Start-Server {
    Start-Service sshd
    foreach ($try in 1..20) {
        $servers = @(Get-Process sshd -ErrorAction SilentlyContinue | ForEach-Object Id)
        if (Get-Listener | Where-Object { $servers -contains $_.OwningProcess }) { return }
        Start-Sleep -Milliseconds 500
    }
    Stop-Taken
}

function Restore-StartType($start) { Set-Service sshd -StartupType $(if ($start) { $start } else { 'Manual' }) }

function Set-Config($bin, $start) {
    $always = if ($allowed) { 'no' } else { 'yes' }
    $lines = @(Get-Content (Join-Path $bin 'sshd_config_default'))
    if ($allowed) { $lines += '', "Match Address $($allowed -join ',')", '    PubkeyAuthentication yes' }
    Write-Config "$config.new" $always $lines
    if (Test-Path (Join-Path $ssh 'ssh_host_*_key')) {
        & (Join-Path $bin 'sshd.exe') -t -q -f "$config.new"
        if ($LASTEXITCODE -ne 0) {
            Remove-Item "$config.new" -Force
            throw (T '新的设置未通过检查，原有设置未更改。' 'The new settings did not pass the check. The old ones stay as they are.')
        }
    }
    $old = Test-Path $config
    if ($old) { Copy-Item $config $kept -Force }
    try {
        Stop-Service sshd -Force
        Move-Item "$config.new" $config -Force
        Set-Service sshd -StartupType Automatic
        Start-Server
        if (-not (Get-NetFirewallRule -Name $rule -ErrorAction SilentlyContinue)) {
            New-NetFirewallRule -Name $rule -DisplayName 'OpenSSH SSH Server (sshd)' -Direction Inbound -Protocol TCP -LocalPort $Port -Action Allow | Out-Null
        }
        Set-NetFirewallRule -Name $rule -LocalPort $Port -RemoteAddress $(if ($allowed) { $allowed } else { 'Any' }) -Profile Any -Enabled True
    } catch {
        Stop-Service sshd -Force -ErrorAction SilentlyContinue
        if ($old) {
            Copy-Item $kept $config -Force
            Protect $config
            Start-Service sshd -ErrorAction SilentlyContinue
        } else {
            Remove-Item $config -Force -ErrorAction SilentlyContinue
            Restore-StartType $start
        }
        throw
    }
}

function Get-Address {
    $cards = @(Get-NetAdapter -Physical -ErrorAction SilentlyContinue | Where-Object Status -eq 'Up' | ForEach-Object ifIndex)
    Get-NetIPAddress -AddressFamily IPv4 | Where-Object { $_.AddressState -eq 'Preferred' -and $_.IPAddress -notmatch '^(127\.|169\.254\.)' } |
        Sort-Object { $cards -notcontains $_.InterfaceIndex }, { $_.IPAddress -notmatch '^(10\.|172\.(1[6-9]|2\d|3[01])\.|192\.168\.)' }, InterfaceIndex |
        ForEach-Object IPAddress
}

function Remove-Setup {
    $note = Read-Note
    if (-not $note) { throw (T '没有安装记录，未作任何更改。' 'There is no record of an installation. Nothing was changed.') }
    $restart = $false
    if ($note.source -ne 'existing') {
        Stop-Service sshd -Force -ErrorAction SilentlyContinue
        try {
            if ($note.source -eq 'feature') { $restart = (Remove-WindowsCapability -Online -Name $feature).RestartNeeded }
            elseif ($note.source -eq 'package') {
                $done = Start-Process msiexec -ArgumentList "/x $($note.product) /qn /norestart" -Wait -PassThru
                if ($done.ExitCode -notin 0, 1605, 3010) { throw "msiexec: $($done.ExitCode)" }
            } elseif (Get-Service sshd -ErrorAction SilentlyContinue) { Restore-StartType $note.start }
        } catch {
            Start-Service sshd -ErrorAction SilentlyContinue
            throw
        }
        if (-not $note.rule) { Remove-NetFirewallRule -Name $rule -ErrorAction SilentlyContinue }
        elseif (Get-Rule) { Set-NetFirewallRule -Name $rule -LocalPort $note.rule.port -RemoteAddress $note.rule.from -Profile $note.rule.profile -Enabled $note.rule.enabled }
        $config, $kept | Where-Object { Test-Ours $_ } | Remove-Item -Force
    }
    foreach ($file in $note.files | Where-Object { $_ -and (Test-Path -LiteralPath $_.path) }) {
        $left = [string[]]@([IO.File]::ReadAllLines($file.path, $bytes) | Where-Object { $file.keys -cnotcontains $_ })
        if ($left -match '\S') { [IO.File]::WriteAllLines($file.path, $left, $bytes) } else { Remove-Item -LiteralPath $file.path -Force }
    }
    Remove-Item $noteFile -Force
    if ($restart) { Write-Host (T '已移除。重新启动 Windows 后完成清理。' 'Removed. Windows finishes the cleanup when it restarts.') } else { Write-Host (T '已移除。' 'Removed.') }
}

function Install-Setup {
    if ($Key -notmatch '^(ssh-ed25519|ecdsa-sha2-nistp\d+|ssh-rsa) [A-Za-z0-9+/=]+( [^\r\n]*)?$') { throw (T '公钥无效。请从 Rokan 重新复制命令。' 'The public key is not valid. Copy the command from Rokan again.') }
    $addresses = @(Get-Address)
    if (-not $addresses) { throw (T '此电脑没有可用的 IPv4 地址。请连接网络后重新运行此命令。' 'This computer has no IPv4 address. Connect it to a network, then run this command again.') }
    $note = Read-Note
    $record = @{ source = $note.source; product = [string]$note.product; start = [string]$note.start; files = @($note.files | Where-Object { $_ }); rule = $note.rule }
    if (-not (Test-Path -LiteralPath $ssh)) { New-Folder $ssh $readable }
    $ssh, $config | Where-Object { Test-Path -LiteralPath $_ } | ForEach-Object { Confirm-Settings $_ }
    $marked = Test-Ours $config
    $ours = $marked -or -not (Test-Path $config)
    if (-not $note -and -not $marked) { $record.rule = Get-Rule }

    $restart = T '需要重新启动 Windows。重新启动后，请再次运行此命令。' 'Windows has to restart. Run this command again after that.'
    if (Get-Service sshd -ErrorAction SilentlyContinue) {
        if ($ours -and (Get-Bin) -like "$env:windir\*" -and (Get-WindowsCapability -Online -Name $feature).State -ne 'Installed') { throw $restart }
        if (-not $note) {
            $record.source = if ($ours) { 'service' } else { 'existing' }
            if (-not $marked) { $record.start = [string](Get-Service sshd).StartType }
        }
    } else {
        if (Get-Listener) { Stop-Taken }
        Write-Host (T '正在安装 OpenSSH 服务端，通常需要 2–5 分钟…' 'Installing the OpenSSH server. This usually takes 2 to 5 minutes...')
        try {
            Add-WindowsCapability -Online -Name $feature | Out-Null
            $record.source = 'feature'
        } catch {
            $code = '0x{0:x8}' -f $_.Exception.HResult
            Write-Host (T "无法从 Windows 更新获取（$code），改为安装 Microsoft 发布的 OpenSSH" "Windows Update did not provide it ($code). Installing the OpenSSH package released by Microsoft instead.")
            Install-Package
            if ($ours) { Remove-NetFirewallRule -DisplayName $packageRule -ErrorAction SilentlyContinue }
            $record.source = 'package'
            $record.product = [string](Get-Product)
        }
        Save-Note $record
        if (-not (Get-Service sshd -ErrorAction SilentlyContinue)) { throw $restart }
    }
    $bin = Get-Bin

    if ($ours) {
        Write-Host (T "正在写入设置：仅允许 SSH 密钥登录，$(@{ lan = '仅限局域网'; tailscale = '仅限局域网和 Tailscale'; any = '不限制来源地址' }[$From])" "Writing the settings: SSH keys only, $(@{ lan = 'local network only'; tailscale = 'local network and Tailscale only'; any = 'any address' }[$From])")
        Save-Note $record
        Set-Config $bin $record.start
    } else {
        Write-Host (T '已检测到 OpenSSH 服务端，保留原有设置，仅添加密钥' 'An OpenSSH server is already set up. Its settings stay as they are, only the key is added.')
        if ((Get-Service sshd).Status -ne 'Running') { throw (T 'OpenSSH 服务端已停止。请先启动 sshd 服务，再重新运行此命令。' 'The OpenSSH server is stopped. Start the service sshd, then run this command again.') }
    }

    $user = [Security.Principal.WindowsIdentity]::GetCurrent().Name
    if ($user -like "$env:COMPUTERNAME\*") { $user = $user.Substring($env:COMPUTERNAME.Length + 1) }
    $settings = Read-Settings $bin $user $addresses[0]
    if (-not $ours -and $settings['pubkeyauthentication'] -ne 'yes') { throw (T '此电脑的 OpenSSH 服务端不允许密钥登录。' 'The OpenSSH server of this computer does not allow keys.') }
    $print = Get-Print $bin $settings['hostkey']
    $file = ([string]$settings['authorizedkeysfile'] -split ' ')[0] -replace '__PROGRAMDATA__', $env:ProgramData -replace '/', '\'
    if (-not [IO.Path]::IsPathRooted($file)) { $file = Join-Path $env:USERPROFILE $file }
    New-Item -ItemType Directory -Force (Split-Path $file) | Out-Null
    $new = -not (Test-Path $file)
    $text = if ($new) { '' } else { [IO.File]::ReadAllText($file, $bytes) }
    if (($text -split '\r?\n') -cnotcontains $Key) { [IO.File]::AppendAllText($file, $(if ($text -and $text -notmatch '\n$') { "`r`n" }) + "$Key`r`n") }
    if ($new -and $file -like "$env:ProgramData\*") { Protect $file }
    $keys = @($record.files | Where-Object { $_.path -eq $file } | ForEach-Object { $_.keys }) + $Key | Select-Object -Unique
    $record.files = @($record.files | Where-Object { $_.path -ne $file }) + @{ path = $file; keys = @($keys) }
    Save-Note $record

    $listen = ([string]$settings['port'] -split ' ')[0]
    if ($From -eq 'any') { Write-Host (T '从外网连接时，请将地址换成此电脑的公网地址。' 'To connect from outside, replace the address with the public one of this computer.') }
    if ($addresses.Count -gt 1) { Write-Host ((T '其他地址：' 'Other addresses: ') + ($addresses[1..($addresses.Count - 1)] -join ', ')) }
    Write-Host ("`n" + (T '已就绪。请将下面一行粘贴到 Rokan：' 'Ready. Paste the next line into Rokan:') + "`n")
    Write-Output "${user}@$($addresses[0]):$listen $print"
}

$global:LASTEXITCODE = 0
try {
    if (-not ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
        throw (T '需要管理员权限。请以管理员身份打开 PowerShell 后重新运行。' 'Administrator rights are needed. Open PowerShell as administrator and run this again.')
    }
    if ([Environment]::OSVersion.Version.Build -lt 17763) { throw (T '需要 Windows 10 1809、Windows Server 2019 或更高版本。' 'Windows 10 1809, Windows Server 2019 or later is needed.') }
    if ($Remove) { Remove-Setup } else { Install-Setup }
} catch {
    Write-Host $_.Exception.Message -ForegroundColor Red
    $global:LASTEXITCODE = 1
}
