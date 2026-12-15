#requires -Version 5.1
[CmdletBinding()]
param(
    [string]$Destination,
    [switch]$VendorDependencies
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2.0
$repository = Split-Path -Parent $PSScriptRoot
$baselineCommit = '33c81a90beb151583983fb6ff000fc6f085ec5e8'
$previousRustFlags = [Environment]::GetEnvironmentVariable('RUSTFLAGS', 'Process')
$previousEncodedRustFlags = [Environment]::GetEnvironmentVariable('CARGO_ENCODED_RUSTFLAGS', 'Process')
if ([string]::IsNullOrWhiteSpace($Destination)) { $Destination = Join-Path $repository 'dist' }

function Invoke-CheckedNative {
    param([string]$Command, [string[]]$Arguments)
    & $Command @Arguments
    if ($LASTEXITCODE -ne 0) { throw ($Command + ' failed with exit code ' + $LASTEXITCODE) }
}

Push-Location $repository
try {
    $cargo = (Get-Command cargo -ErrorAction Stop).Source
    $git = (Get-Command git -ErrorAction Stop).Source
    $tagCommit = & $git rev-parse '5.0.1^{commit}'
    if ($LASTEXITCODE -ne 0 -or $tagCommit -cne $baselineCommit) { throw 'Upstream tag 5.0.1 does not match the pinned baseline commit.' }
    $expectedLock = & $git rev-parse '5.0.1:Cargo.lock'
    if ($LASTEXITCODE -ne 0) { throw 'Could not read the pinned Cargo.lock identity.' }
    $currentLock = & $git hash-object -- Cargo.lock
    if ($LASTEXITCODE -ne 0 -or $currentLock -cne $expectedLock) { throw 'Cargo.lock differs from upstream 5.0.1. Restore the pinned lockfile before building.' }

    # Link the Windows CRT statically so the packaged EXE does not require a
    # separately installed VC++ Redistributable. Cargo encoded flags take priority.
    $staticFlag = '-Ctarget-feature=+crt-static'
    if (-not [string]::IsNullOrWhiteSpace($previousEncodedRustFlags)) {
        if ($previousEncodedRustFlags.Contains('-crt-static')) { throw 'CARGO_ENCODED_RUSTFLAGS explicitly disables static CRT. Remove that setting before packaging.' }
        if (-not $previousEncodedRustFlags.Contains('+crt-static')) {
            $env:CARGO_ENCODED_RUSTFLAGS = $previousEncodedRustFlags + [char]0x1f + $staticFlag
        }
    }
    else {
        if ($null -ne $previousRustFlags -and $previousRustFlags.Contains('-crt-static')) { throw 'RUSTFLAGS explicitly disables static CRT. Remove that setting before packaging.' }
        if ($null -eq $previousRustFlags -or -not $previousRustFlags.Contains('+crt-static')) {
            $env:RUSTFLAGS = ($previousRustFlags + ' ' + $staticFlag).Trim()
        }
    }
    Invoke-CheckedNative -Command $cargo -Arguments @('build', '--release', '--locked', '-p', 'imessage-exporter')
    $currentLock = & $git hash-object -- Cargo.lock
    if ($LASTEXITCODE -ne 0 -or $currentLock -cne $expectedLock) { throw 'Cargo.lock changed during the build.' }
    $binary = Join-Path $repository 'target\release\imessage-exporter.exe'
    if (-not (Test-Path -LiteralPath $binary -PathType Leaf)) { throw 'The Windows executable was not built at target\release\imessage-exporter.exe. Use a native Windows Rust toolchain.' }
    $help = (& $binary --help | Out-String)
    if ($LASTEXITCODE -ne 0 -or $help -notmatch '--thread-names') { throw 'Built executable does not contain the opt-in --thread-names feature.' }

    # Only repository source files are included. Ignored exports, target, .git,
    # credentials, and files elsewhere on the PC are never collected.
    $sourceFiles = @(& $git ls-files --cached --others --exclude-standard)
    if ($LASTEXITCODE -ne 0) { throw 'Could not enumerate source files.' }
    $sourceFiles = @($sourceFiles | Where-Object {
        $_ -match '^(Cargo\.toml|Cargo\.lock|LICENSE|README\.md|WINDOWS-README\.md|build\.sh|\.gitignore|\.gitattributes)$' -or
        $_ -match '^(imessage-database|imessage-exporter|windows|docs|\.github)/'
    } | Sort-Object -Unique)

    New-Item -ItemType Directory -Path $Destination -Force | Out-Null
    $packageName = 'iPhone-Text-Thread-Exporter-5.0.1-' + (Get-Date -Format 'yyyyMMdd-HHmmss') + '-' + [guid]::NewGuid().ToString('N').Substring(0, 8)
    $package = Join-Path ([IO.Path]::GetFullPath($Destination)) $packageName
    New-Item -ItemType Directory -Path $package -ErrorAction Stop | Out-Null
    Copy-Item -LiteralPath $binary -Destination (Join-Path $package 'imessage-exporter.exe')
    foreach ($name in @('Export Text Threads.cmd', 'Export-Text-Threads.ps1', 'Launcher.Core.ps1', 'BackupPlist.cs')) {
        Copy-Item -LiteralPath (Join-Path $PSScriptRoot $name) -Destination (Join-Path $package $name)
    }
    Copy-Item -LiteralPath (Join-Path $repository 'WINDOWS-README.md') -Destination (Join-Path $package 'README.md')
    Copy-Item -LiteralPath (Join-Path $repository 'LICENSE') -Destination (Join-Path $package 'LICENSE')
    $source = Join-Path $package 'source'
    New-Item -ItemType Directory -Path $source | Out-Null
    foreach ($relative in $sourceFiles) {
        $from = Join-Path $repository $relative
        if (-not (Test-Path -LiteralPath $from -PathType Leaf)) { continue }
        $to = Join-Path $source $relative
        New-Item -ItemType Directory -Path (Split-Path -Parent $to) -Force | Out-Null
        Copy-Item -LiteralPath $from -Destination $to
    }
    if ($VendorDependencies) {
        # Includes third-party sources and their license files for offline rebuilds.
        $vendorPath = Join-Path $source 'vendor'
        $vendorConfig = & $cargo vendor --locked $vendorPath
        if ($LASTEXITCODE -ne 0) { throw 'Dependency vendoring failed; the package is not ready.' }
        # cargo vendor prints an absolute path. Keep the source bundle relocatable.
        $config = ($vendorConfig -join "`n") -replace '(?m)^directory = .*$', 'directory = "vendor"'
        $configFolder = Join-Path $source '.cargo'
        New-Item -ItemType Directory -Path $configFolder -Force | Out-Null
        [IO.File]::WriteAllText((Join-Path $configFolder 'config.toml'), $config, (New-Object Text.UTF8Encoding $false))
    }
    $toolchain = (& $cargo --version | Out-String).Trim()
    $rustc = (& rustc --version | Out-String).Trim()
    $exeHash = (Get-FileHash -LiteralPath (Join-Path $package 'imessage-exporter.exe') -Algorithm SHA256).Hash
    $sourceInfo = @"
iPhone Text Thread Exporter: modified ReagentX/imessage-exporter baseline 5.0.1.
Upstream: https://github.com/ReagentX/imessage-exporter
Pinned upstream commit: $baselineCommit
License: GPL-3.0-or-later. See LICENSE and upstream copyright notices in source.
Local changes: opt-in thread naming, thread metadata/reporting, Windows launcher.
Build: cargo build --release --locked -p imessage-exporter (static Windows CRT)
Toolchain: $toolchain; $rustc
Executable SHA256: $exeHash
Exact modified project sources and unchanged upstream Cargo.lock: source/
Third-party dependency sources vendored: $VendorDependencies
If not vendored, dependency versions and registry checksums are in Cargo.lock.
Use windows/Build-Package.ps1 -VendorDependencies for an offline source bundle
before redistribution; retain all included license and copyright notices.
This package is not an Apple product and is not signed with an Apple certificate.
"@
    [IO.File]::WriteAllText((Join-Path $package 'SOURCE-INFO.txt'), $sourceInfo, (New-Object Text.UTF8Encoding $false))
    $archive = $package + '.zip'
    Compress-Archive -LiteralPath $package -DestinationPath $archive -CompressionLevel Optimal
    Write-Host ('Package: ' + $package)
    Write-Host ('ZIP:     ' + $archive)
    Write-Host ('SHA256:  ' + $exeHash)
}
finally {
    [Environment]::SetEnvironmentVariable('RUSTFLAGS', $previousRustFlags, 'Process')
    [Environment]::SetEnvironmentVariable('CARGO_ENCODED_RUSTFLAGS', $previousEncodedRustFlags, 'Process')
    Pop-Location
}
