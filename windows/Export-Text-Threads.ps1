#requires -Version 5.1
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'Launcher.Core.ps1')

function Select-LocalFolder {
    param([string]$Description)
    Add-Type -AssemblyName System.Windows.Forms
    $dialog = New-Object System.Windows.Forms.FolderBrowserDialog
    $dialog.Description = $Description
    $dialog.ShowNewFolderButton = $true
    try {
        if ($dialog.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) { return $dialog.SelectedPath }
        return $null
    }
    finally { $dialog.Dispose() }
}

function Select-IPhoneBackup {
    $backups = @(Find-CompletedBackups | Sort-Object Date -Descending)
    Write-Host ''
    Write-Host 'Completed local iPhone backups:'
    for ($i = 0; $i -lt $backups.Count; $i++) {
        $dateText = 'date unavailable'
        if ($null -ne $backups[$i].Date) { $dateText = $backups[$i].Date.ToString('yyyy-MM-dd HH:mm') }
        Write-Host ('  [{0}] {1} - {2}' -f ($i + 1), $backups[$i].Device, $dateText)
        Write-Host ('      ' + $backups[$i].Path)
    }
    if ($backups.Count -eq 0) { Write-Host '  None found in the usual Apple Devices / iTunes folders.' }
    Write-Host '  [B] Browse for an individual backup folder'
    Write-Host '  [Q] Quit'
    while ($true) {
        $choice = Read-Host 'Select a backup number, B, or Q'
        if ($choice -ieq 'Q') { return $null }
        if ($choice -ieq 'B') {
            $path = Select-LocalFolder -Description 'Select the individual iPhone backup folder containing Manifest.db and Info.plist.'
            if ([string]::IsNullOrWhiteSpace($path)) { continue }
            try { return Get-CompletedBackup -Path $path }
            catch { Write-Host $_.Exception.Message -ForegroundColor Yellow; continue }
        }
        $number = 0
        if ([int]::TryParse($choice, [ref]$number) -and $number -ge 1 -and $number -le $backups.Count) {
            # Refresh completion state immediately before using a discovered backup.
            return Get-CompletedBackup -Path $backups[$number - 1].Path
        }
        Write-Host 'Enter a displayed number, B, or Q.'
    }
}

$runDirectory = $null
$resultCode = 0
try {
    Write-Host 'iPhone Text Thread Exporter' -ForegroundColor Cyan
    Write-Host 'Text only. Local files. Leave Apple Devices closed after its backup finishes.'
    $executable = Join-Path $PSScriptRoot 'imessage-exporter.exe'
    if (-not (Test-Path -LiteralPath $executable -PathType Leaf)) {
        throw 'The packaged imessage-exporter.exe is missing. Run Build-Package.ps1 and use its output package.'
    }
    $backup = Select-IPhoneBackup
    if ($null -eq $backup) { return }
    $outputParent = Select-LocalFolder -Description 'Choose the local parent folder for exported texts. A new folder will be created for this run.'
    if ([string]::IsNullOrWhiteSpace($outputParent)) { return }
    # Validate finished status again after the output chooser has closed.
    $backup = Get-CompletedBackup -Path $backup.Path
    $runDirectory = New-ExportRunDirectory -Parent $outputParent -Backup $backup.Path
    Write-Host ('Exporting ' + $backup.Device + ' to: ' + $runDirectory)
    Write-Host 'If encrypted, enter the backup password only at the exporter prompt below.'
    $arguments = @('--format', 'txt', '--copy-method', 'disabled', '--platform', 'iOS',
        '--db-path', $backup.Path, '--export-path', $runDirectory, '--thread-names')
    # Keep stdin/stdout/stderr attached directly to this console. Never capture, log,
    # pass as an argument, or store the upstream reader's hidden password input.
    $previousLauncherFlag = [Environment]::GetEnvironmentVariable('IPHONE_THREAD_EXPORT_LAUNCHER', 'Process')
    try {
        $env:IPHONE_THREAD_EXPORT_LAUNCHER = '1'
        & $executable @arguments
        $exportExitCode = $LASTEXITCODE
    }
    finally { [Environment]::SetEnvironmentVariable('IPHONE_THREAD_EXPORT_LAUNCHER', $previousLauncherFlag, 'Process') }
    if (-not (Complete-ExportRun -OutputDirectory $runDirectory -ExitCode $exportExitCode)) {
        $resultCode = 1
        Write-Host ''
        Write-Host 'PARTIAL EXPORT: keep the _PARTIAL.txt marker. Review the report and errors above.' -ForegroundColor Yellow
        Write-Host ('Exporter exit code: ' + $exportExitCode)
    }
    else { Write-Host 'Export complete.' -ForegroundColor Green }
    $report = Join-Path $runDirectory 'export-report.txt'
    if (Test-Path -LiteralPath $report -PathType Leaf) { Get-Content -LiteralPath $report -Encoding UTF8 | Write-Host }
    Write-Host ('Result folder: ' + $runDirectory)
    try { Invoke-Item -LiteralPath $runDirectory }
    catch { Write-Host 'Explorer could not open the folder automatically; use the result path above.' -ForegroundColor Yellow }
}
catch {
    $resultCode = 1
    Write-Host ('Export failed: ' + $_.Exception.Message) -ForegroundColor Red
    if ($null -ne $runDirectory) {
        Write-Host ('Partial output, if any: ' + $runDirectory) -ForegroundColor Yellow
        # A failed cleanup must not leave an apparently completed run.
        try { Write-PartialExportMarker -OutputDirectory $runDirectory }
        catch { Write-Host 'Could not write the partial marker. Treat this folder as incomplete.' -ForegroundColor Yellow }
    }
}
finally {
    Write-Host ''
    Read-Host 'Press Enter to close' | Out-Null
}
exit $resultCode
