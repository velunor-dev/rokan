# Run both rejection cases on 0.0.1 before the genuine update. Re-sign the
# local enclosure URL once, then vary exactly one byte in each negative case.
. "$PSScriptRoot\setup-e2e.ps1"

Invoke-Fixture {
    $file = 'Rokan-0.0.2-setup.exe'
    $artifact = [IO.File]::ReadAllText("$work\0.0.2\artifact.json") | ConvertFrom-Json
    $xml = $artifact.appcast.Substring(0, $artifact.appcast.LastIndexOf('<!-- sparkle-signatures:'))
    [IO.File]::WriteAllText($feed, $xml.Replace($artifact.url, "$prefix$file"), $utf8)
    & $release sign-feed $seed $feed
    if ($LASTEXITCODE) { throw 'Cannot sign local feed' }
    $signed = [IO.File]::ReadAllText($feed)
    $offset = $signed.LastIndexOf('edSignature: ') + 'edSignature: '.Length
    $changed = if ($signed[$offset] -ceq 'A') { 'B' } else { 'A' }
    foreach ($case in 'feed signature','package signature','genuine update') {
        [IO.File]::WriteAllText($record, '')
        [IO.File]::WriteAllText("$work\requests", '')
        Copy-Item $second "$work\$file" -Force
        if ($case -eq 'feed signature') {
            [IO.File]::WriteAllText($feed, $signed.Remove($offset, 1).Insert($offset, $changed), $utf8)
        } else {
            [IO.File]::WriteAllText($feed, $signed, $utf8)
        }
        if ($case -eq 'package signature') {
            $stream = [IO.File]::Open("$work\$file", 'Open', 'ReadWrite')
            try {
                $stream.Position = $stream.Length - 1
                $byte = $stream.ReadByte()
                $stream.Position--
                $stream.WriteByte((255 - $byte))
            } finally { $stream.Dispose() }
        }
        Invoke-Setup $first
        Wait-Check "$case launch" { (Get-Content $record) -match '^launched 0\.0\.1 ' }
        if ($case -eq 'genuine update') {
            Wait-Check 'updated app relaunched' { (Get-Content $record) -match '^launched 0\.0\.2 ' } 180
            Test-Check 'verified update ready' ((Get-Content $record) -contains 'ready 0.0.2')
            Test-Check 'installed 0.0.2' ((Get-InstalledApp) -and (Get-Item $app).VersionInfo.FileVersion -eq '0.0.2' -and
                (Get-ItemProperty $uninstall).DisplayVersion -eq '0.0.2' -and (Get-FileHash "$install\setup.exe").Hash -eq $artifact.sha256)
        } else {
            Wait-Check "$case check finished" { (Get-Content $record) -match '^cycle ' } 120
            $lines = Get-Content $record
            $requests = Get-Content "$work\requests"
            Test-Check "$case rejected" (($lines -match '^cycle -?[1-9][0-9]* Signature$') -and !($lines -match '^ready '))
            Test-Check "$case download boundary" ($requests -contains '/appcast.xml' -and
                ($requests -contains "/$file") -eq ($case -eq 'package signature'))
            Invoke-Setup $app @('--quit')
            Wait-Check "$case quit" { !(Get-InstalledApp) }
            Test-Check "$case kept 0.0.1" ((Get-Item $app).VersionInfo.FileVersion -eq '0.0.1' -and
                (Get-ItemProperty $uninstall).DisplayVersion -eq '0.0.1' -and !(Test-Path "$updates\$file") -and !(Test-Path "$updates\$file.part"))
        }
    }
}
