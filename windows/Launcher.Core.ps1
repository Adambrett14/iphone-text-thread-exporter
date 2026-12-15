# Windows PowerShell 5.1. Functions only: safe to dot-source for tests.
Set-StrictMode -Version 2.0

function Initialize-BackupPlistReader {
    if (-not ('IPhoneThreadExporter.BackupPlist' -as [type])) {
        Add-Type -Path (Join-Path $PSScriptRoot 'BackupPlist.cs') -ReferencedAssemblies 'System.Xml.dll', 'System.dll' -ErrorAction Stop
    }
}

function Get-LocalRealDirectory {
    param([Parameter(Mandatory = $true)][string]$Path)
    $requested = [IO.Path]::GetFullPath($Path)
    if ($requested.StartsWith('\\')) { throw 'Choose a local drive; network paths are not supported.' }
    $drive = New-Object IO.DriveInfo ([IO.Path]::GetPathRoot($requested))
    if ($drive.DriveType -eq [IO.DriveType]::Network) { throw 'Choose a local drive; mapped network drives are not supported.' }
    $item = Get-Item -LiteralPath $Path -Force -ErrorAction Stop
    if (-not $item.PSIsContainer -or $item.PSProvider.Name -ne 'FileSystem') {
        throw 'Choose a filesystem folder.'
    }
    $full = [IO.Path]::GetFullPath($item.FullName)
    $ancestor = $item
    while ($null -ne $ancestor) {
        if (($ancestor.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
            throw ('Choose the real folder instead of a junction or symbolic link: ' + $ancestor.FullName)
        }
        $ancestor = $ancestor.Parent
    }
    return $full
}

function Test-PathWithinDirectory {
    param([string]$Path, [string]$Directory)
    $trim = [char[]]@('\', '/')
    $candidate = [IO.Path]::GetFullPath($Path).TrimEnd($trim)
    $parent = [IO.Path]::GetFullPath($Directory).TrimEnd($trim)
    return ($candidate.Equals($parent, [StringComparison]::OrdinalIgnoreCase) -or
        $candidate.StartsWith($parent + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase))
}

function Get-CompletedBackup {
    param([Parameter(Mandatory = $true)][string]$Path)
    Initialize-BackupPlistReader
    $full = Get-LocalRealDirectory -Path $Path
    foreach ($name in @('Info.plist', 'Status.plist', 'Manifest.plist', 'Manifest.db')) {
        $file = Join-Path $full $name
        if (-not (Test-Path -LiteralPath $file -PathType Leaf)) { throw ('Backup is missing ' + $name + '. Choose the individual device backup folder.') }
        if (((Get-Item -LiteralPath $file -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
            throw ('Backup metadata is a symbolic link: ' + $name)
        }
    }
    $status = [IPhoneThreadExporter.BackupPlist]::Read((Join-Path $full 'Status.plist'))
    if (-not $status.ContainsKey('SnapshotState') -or [string]$status['SnapshotState'] -cne 'finished') {
        throw 'This backup is not marked finished by Apple Devices. Wait for backup completion before exporting.'
    }
    $info = [IPhoneThreadExporter.BackupPlist]::Read((Join-Path $full 'Info.plist'))
    $device = 'Unnamed iPhone'
    foreach ($key in @('Device Name', 'Display Name')) {
        if ($info.ContainsKey($key) -and -not [string]::IsNullOrWhiteSpace([string]$info[$key])) {
            $device = [string]$info[$key]
            break
        }
    }
    $date = $null
    if ($status.ContainsKey('Date') -and $status['Date'] -is [datetime]) { $date = $status['Date'].ToLocalTime() }
    elseif ($info.ContainsKey('Last Backup Date') -and $info['Last Backup Date'] -is [datetime]) { $date = $info['Last Backup Date'].ToLocalTime() }
    [pscustomobject]@{ Path = $full; Device = $device; Date = $date }
}

function Find-CompletedBackups {
    param([string[]]$Roots = @(
        (Join-Path $env:USERPROFILE 'Apple\MobileSync\Backup'),
        (Join-Path $env:APPDATA 'Apple Computer\MobileSync\Backup')
    ))
    $seen = @{}
    foreach ($root in $Roots) {
        if (-not (Test-Path -LiteralPath $root -PathType Container)) { continue }
        foreach ($directory in @(Get-ChildItem -LiteralPath $root -Directory -Force -ErrorAction SilentlyContinue)) {
            if ($seen.ContainsKey($directory.FullName)) { continue }
            $seen[$directory.FullName] = $true
            try { Get-CompletedBackup -Path $directory.FullName }
            catch { Write-Verbose ('Skipped ' + $directory.FullName + ': ' + $_.Exception.Message) }
        }
    }
}

function New-ExportRunDirectory {
    param([Parameter(Mandatory = $true)][string]$Parent, [Parameter(Mandatory = $true)][string]$Backup)
    $backupPath = Get-LocalRealDirectory -Path $Backup
    $parentPath = Get-LocalRealDirectory -Path $Parent
    if (Test-PathWithinDirectory -Path $parentPath -Directory $backupPath) {
        throw 'The export folder must be outside the iPhone backup folder.'
    }
    $name = 'iPhone Texts - ' + (Get-Date -Format 'yyyy-MM-dd HHmmss') + ' - ' + [guid]::NewGuid().ToString('N').Substring(0, 8)
    $path = Join-Path $parentPath $name
    New-Item -ItemType Directory -Path $path -ErrorAction Stop | Out-Null
    Write-PartialExportMarker -OutputDirectory $path
    return $path
}

function Write-PartialExportMarker {
    param([string]$OutputDirectory)
    Write-Utf8File -Path (Join-Path $OutputDirectory '_PARTIAL.txt') -Content @'
PARTIAL OR IN PROGRESS
This export has not been verified complete. The exporter may still be running,
may have been interrupted, or may have reported missing/undecodable items.
Read export-report.txt when present and the console error message.
Rerun the launcher to create a fresh folder; do not merge this output manually.
'@
    $complete = Join-Path $OutputDirectory '_COMPLETE.txt'
    if (Test-Path -LiteralPath $complete -PathType Leaf) { [IO.File]::Delete($complete) }
}

function Write-Utf8File {
    param([string]$Path, [string]$Content)
    [IO.File]::WriteAllText($Path, $Content, (New-Object Text.UTF8Encoding $false))
}

function Test-ExportCompletion {
    param([string]$OutputDirectory, [int]$ExitCode)
    if ($ExitCode -ne 0) { return $false }
    $report = Join-Path $OutputDirectory 'export-report.txt'
    if (-not (Test-Path -LiteralPath $report -PathType Leaf)) { return $false }
    $firstLine = Get-Content -LiteralPath $report -Encoding UTF8 -TotalCount 1
    return ($firstLine -ceq 'Status: complete')
}

function Complete-ExportRun {
    param([string]$OutputDirectory, [int]$ExitCode)
    if (-not (Test-ExportCompletion -OutputDirectory $OutputDirectory -ExitCode $ExitCode)) {
        Write-PartialExportMarker -OutputDirectory $OutputDirectory
        return $false
    }
    # Rename atomically so an interruption cannot leave the folder with neither marker.
    $partial = Join-Path $OutputDirectory '_PARTIAL.txt'
    $complete = Join-Path $OutputDirectory '_COMPLETE.txt'
    Write-Utf8File -Path $partial -Content "COMPLETE`r`nThe exporter exited successfully and reported Status: complete.`r`nRead export-report.txt for the history and limitations available in this backup.`r`n"
    [IO.File]::Move($partial, $complete)
    return $true
}
