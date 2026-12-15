#requires -Version 5.1
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2.0
. (Join-Path $PSScriptRoot 'Launcher.Core.ps1')
$script:assertions = 0

function Assert-True {
    param([bool]$Condition, [string]$Message)
    if (-not $Condition) { throw ('FAILED: ' + $Message) }
    $script:assertions++
}

function Assert-Throws {
    param([scriptblock]$Action, [string]$Message)
    $threw = $false
    try { & $Action | Out-Null } catch { $threw = $true }
    Assert-True -Condition $threw -Message $Message
}

function New-FakeBackup {
    param([string]$Parent, [string]$Name, [string]$State = 'finished')
    $folder = Join-Path $Parent $Name
    New-Item -ItemType Directory -Path $folder | Out-Null
    Write-Utf8File -Path (Join-Path $folder 'Info.plist') -Content @'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>Device Name</key><string>Test iPhone</string>
<key>Last Backup Date</key><date>2026-01-02T03:04:05Z</date></dict></plist>
'@
    $status = '<plist version="1.0"><dict><key>SnapshotState</key><string>' + $State + '</string><key>Date</key><date>2026-01-03T03:04:05Z</date></dict></plist>'
    Write-Utf8File -Path (Join-Path $folder 'Status.plist') -Content $status
    Write-Utf8File -Path (Join-Path $folder 'Manifest.plist') -Content '<plist version="1.0"><dict><key>IsEncrypted</key><false/></dict></plist>'
    [IO.File]::WriteAllBytes((Join-Path $folder 'Manifest.db'), [byte[]]@(0))
    return $folder
}

function New-BinaryStatus {
    param([string]$Path)
    # Independent, fixed Apple binary plist fixture: {SnapshotState: finished,
    # Date: 2001-01-02T00:00:00Z}. The dictionary references four scalar objects.
    $stream = New-Object IO.MemoryStream
    try {
        $header = [Text.Encoding]::ASCII.GetBytes('bplist00')
        $stream.Write($header, 0, $header.Length)
        $offsets = New-Object 'System.Collections.Generic.List[byte]'
        foreach ($value in @('SnapshotState', 'finished', 'Date')) {
            $offsets.Add([byte]$stream.Position)
            $text = [Text.Encoding]::ASCII.GetBytes($value)
            $stream.WriteByte([byte](0x50 + $text.Length))
            $stream.Write($text, 0, $text.Length)
        }
        $offsets.Add([byte]$stream.Position)
        $stream.WriteByte(0x33)
        $seconds = [BitConverter]::GetBytes([double]86400)
        if ([BitConverter]::IsLittleEndian) { [Array]::Reverse($seconds) }
        $stream.Write($seconds, 0, $seconds.Length)
        $offsets.Add([byte]$stream.Position)
        $dict = [byte[]]@(0xD2, 0, 2, 1, 3)
        $stream.Write($dict, 0, $dict.Length)
        $tablePosition = [byte]$stream.Position
        $table = $offsets.ToArray()
        $stream.Write($table, 0, $table.Length)
        $trailer = New-Object byte[] 32
        $trailer[6] = 1
        $trailer[7] = 1
        $trailer[15] = 5
        $trailer[23] = 4
        $trailer[31] = $tablePosition
        $stream.Write($trailer, 0, $trailer.Length)
        [IO.File]::WriteAllBytes($Path, $stream.ToArray())
    }
    finally { $stream.Dispose() }
}

$repository = Split-Path -Parent $PSScriptRoot
$testParent = Join-Path $repository 'output'
$scratch = Join-Path $testParent ('launcher-tests-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $scratch -Force | Out-Null
try {
    # Syntax checks run in Windows PowerShell 5.1, without displaying any GUI.
    foreach ($script in @(Get-ChildItem -LiteralPath $PSScriptRoot -Filter '*.ps1')) {
        $parseTokens = $null
        $parseErrors = $null
        [Management.Automation.Language.Parser]::ParseFile($script.FullName, [ref]$parseTokens, [ref]$parseErrors) | Out-Null
        Assert-True -Condition (@($parseErrors).Count -eq 0) -Message ('PowerShell syntax: ' + $script.Name)
    }
    $backupRoot = Join-Path $scratch 'backups'
    New-Item -ItemType Directory -Path $backupRoot | Out-Null
    $valid = New-FakeBackup -Parent $backupRoot -Name 'finished-xml'
    $binary = New-FakeBackup -Parent $backupRoot -Name 'finished-binary'
    $unfinished = New-FakeBackup -Parent $backupRoot -Name 'unfinished' -State 'in-progress'
    $broken = New-FakeBackup -Parent $backupRoot -Name 'broken'
    Write-Utf8File -Path (Join-Path $broken 'Status.plist') -Content 'not a plist'
    New-BinaryStatus -Path (Join-Path $binary 'Status.plist')
    $metadata = Get-CompletedBackup -Path $valid
    Assert-True -Condition ($metadata.Device -ceq 'Test iPhone') -Message 'Device name comes from XML Info.plist'
    Assert-True -Condition ($metadata.Date.ToUniversalTime().ToString('s') -ceq '2026-01-03T03:04:05') -Message 'Backup date uses the completed snapshot date'
    $binaryMetadata = Get-CompletedBackup -Path $binary
    Assert-True -Condition ($binaryMetadata.Date.ToUniversalTime().ToString('s') -ceq '2001-01-02T00:00:00') -Message 'Binary plist state and date are read correctly'
    $found = @(Find-CompletedBackups -Roots @($backupRoot, $backupRoot))
    Assert-True -Condition ($found.Count -eq 2) -Message 'Discovery skips incomplete/malformed backups and deduplicates roots'
    Assert-Throws -Action { Get-CompletedBackup -Path $unfinished } -Message 'An unfinished backup is rejected'
    Assert-Throws -Action { Get-CompletedBackup -Path $backupRoot } -Message 'Parent directory is not an individual backup'
    Assert-Throws -Action { Get-LocalRealDirectory -Path '\\example.invalid\backup' } -Message 'Network paths are rejected before filesystem access'
    $truncated = Join-Path $scratch 'truncated.plist'
    [IO.File]::WriteAllBytes($truncated, [Text.Encoding]::ASCII.GetBytes('bplist00'))
    Assert-Throws -Action { [IPhoneThreadExporter.BackupPlist]::Read($truncated) } -Message 'Truncated binary metadata is rejected'
    $externalEntity = Join-Path $scratch 'external-entity.plist'
    Write-Utf8File -Path $externalEntity -Content '<!DOCTYPE plist [<!ENTITY secret SYSTEM "file:///unreadable/private.txt">]><plist><dict><key>Device Name</key><string>&secret;</string></dict></plist>'
    Assert-Throws -Action { [IPhoneThreadExporter.BackupPlist]::Read($externalEntity) } -Message 'External XML entities are not resolved'
    Assert-Throws -Action { New-ExportRunDirectory -Parent $valid -Backup $valid } -Message 'Output inside backup is rejected'
    Assert-True -Condition (Test-PathWithinDirectory -Path (Join-Path $valid 'child') -Directory $valid) -Message 'Child output path is inside backup'
    Assert-True -Condition (-not (Test-PathWithinDirectory -Path ($valid + '-other') -Directory $valid)) -Message 'Sibling name prefix is not inside backup'

    $firstRun = New-ExportRunDirectory -Parent $scratch -Backup $valid
    $secondRun = New-ExportRunDirectory -Parent $scratch -Backup $valid
    Assert-True -Condition ($firstRun -cne $secondRun) -Message 'Immediate reruns create distinct fresh directories'
    Assert-True -Condition (Test-Path -LiteralPath (Join-Path $firstRun '_PARTIAL.txt')) -Message 'Marker exists before exporter would launch'
    Assert-True -Condition (-not (Complete-ExportRun -OutputDirectory $firstRun -ExitCode 0)) -Message 'Exit zero without a report remains partial'
    $report = Join-Path $firstRun 'export-report.txt'
    Write-Utf8File -Path $report -Content "Status: partial`nUnassigned messages: 1`n"
    Assert-True -Condition (-not (Complete-ExportRun -OutputDirectory $firstRun -ExitCode 0)) -Message 'Partial report cannot mark complete'
    [IO.File]::Delete((Join-Path $firstRun '_PARTIAL.txt'))
    Assert-True -Condition (-not (Complete-ExportRun -OutputDirectory $firstRun -ExitCode 1)) -Message 'Failed process stays partial even when its marker was removed'
    Assert-True -Condition (Test-Path -LiteralPath (Join-Path $firstRun '_PARTIAL.txt')) -Message 'Failed cleanup restores missing partial marker'
    Write-Utf8File -Path $report -Content "Status: complete`nThreads: 2`n"
    Assert-True -Condition (-not (Complete-ExportRun -OutputDirectory $firstRun -ExitCode 1)) -Message 'Nonzero process exit cannot mark complete'
    Assert-True -Condition (Complete-ExportRun -OutputDirectory $firstRun -ExitCode 0) -Message 'Exit zero plus exact completion report marks complete'
    Assert-True -Condition (-not (Test-Path -LiteralPath (Join-Path $firstRun '_PARTIAL.txt'))) -Message 'Partial marker renamed after success'
    Assert-True -Condition (Test-Path -LiteralPath (Join-Path $firstRun '_COMPLETE.txt')) -Message 'Completed run has durable complete marker'
    Write-PartialExportMarker -OutputDirectory $firstRun
    Assert-True -Condition (-not (Test-Path -LiteralPath (Join-Path $firstRun '_COMPLETE.txt'))) -Message 'A later failure removes a stale complete marker'
    Assert-True -Condition (Test-Path -LiteralPath (Join-Path $secondRun '_PARTIAL.txt')) -Message 'Interrupted/uncompleted run retains partial marker'
    Assert-True -Condition ((Get-ChildItem -LiteralPath $valid -Force).Count -eq 4) -Message 'Discovery and output do not add files to the backup'
    Write-Host ('PASS: ' + $script:assertions + ' launcher assertions; synthetic metadata only.') -ForegroundColor Green
}
finally {
    $resolvedScratch = [IO.Path]::GetFullPath($scratch)
    $resolvedParent = [IO.Path]::GetFullPath($testParent)
    if ((Test-PathWithinDirectory -Path $resolvedScratch -Directory $resolvedParent) -and
        ([IO.Path]::GetFileName($resolvedScratch) -match '^launcher-tests-[0-9a-f]{32}$')) {
        Remove-Item -LiteralPath $resolvedScratch -Recurse -Force
    }
    else { throw 'Refused cleanup outside the designated synthetic test directory.' }
}
