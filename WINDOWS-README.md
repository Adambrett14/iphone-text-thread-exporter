# iPhone Text Thread Exporter for Windows

This utility exports the Apple Messages history **present in one completed local
iPhone backup** into UTF-8 text transcripts. It uses the iOS backup reader, contact
lookup, message decoder, and TXT renderer from
[ReagentX/imessage-exporter 5.0.1](https://github.com/ReagentX/imessage-exporter/tree/5.0.1).
The upstream baseline commit is `33c81a90beb151583983fb6ff000fc6f085ec5e8`.

## Make a backup in Apple Devices

1. Install/open Apple's **Apple Devices** app on Windows. Connect the iPhone by
   USB, unlock it, and approve **Trust** on the phone if prompted.
2. Select the iPhone, open **General**, and choose the option to back up the
   iPhone's data to this computer. If using **Encrypt local backup**, keep the
   password available; this utility cannot recover a forgotten password.
3. Choose **Back Up Now**. Wait for Apple Devices to show that the backup has
   finished. Close Apple Devices before exporting so it does not update the
   selected backup during the export.

The utility does not change iCloud settings. Messages synced with iCloud may not
be included in a local backup. A completed backup is not a promise that it
contains all messages ever sent or received. Missing/deleted/cloud-only history
cannot be reconstructed from a backup that does not contain it.

## Run the packaged utility

1. Extract the entire ZIP to a local folder. Keep its files together.
2. Double-click **Export Text Threads.cmd**.
3. Choose a backup by device name and local backup date, or type **B** to browse
   for the individual backup folder containing `Info.plist`, `Status.plist`,
   `Manifest.plist`, and `Manifest.db`. Only backups whose `SnapshotState` is
   `finished` are accepted. XML and binary Apple plist metadata are supported.
4. Choose a local output parent folder. Every run creates a fresh folder named
   `iPhone Texts - date time - unique ID`; existing exports are never appended to.
5. If the backup is encrypted, type its password into the exporter's hidden
   console prompt. The launcher never receives, logs, saves, or puts that
   password on a command line. A wrong password produces an error; rerun and
   try again.
6. Read the completion report. The result folder opens in Explorer. Press Enter
   to close the console.

Default discovery locations:

- `%USERPROFILE%\Apple\MobileSync\Backup` (Apple Devices / Microsoft Store iTunes)
- `%APPDATA%\Apple Computer\MobileSync\Backup` (older desktop iTunes)

Browse selects the individual device backup, not the parent `Backup` directory.
Network drives, symbolic links, and junctions in the chosen paths are rejected;
browse to the actual local folder on the target drive. Output must be outside
the backup. The backup is opened read-only. The export uses no network service
and does not upload transcripts. Store the output on a local folder that is not
synced by OneDrive or another service if you want it to remain only on this PC.

Encrypted-backup decoding creates temporary decrypted database files in a unique
`iphone-thread-export-...` directory under the system temporary folder. The
exporter removes that directory on normal success or reported failure. A forced
process kill or power loss can leave that temporary plaintext behind; remove
that specific leftover directory after confirming no export is using it. The
backup password itself is not stored there.

Text only means attachment files are not copied, converted, or exported. The
upstream TXT renderer may include text describing an attachment or a rich
message. No FFmpeg, ImageMagick, Python, or Apple software is needed to run the
packaged exporter after a backup exists. Windows PowerShell 5.1 and .NET
Framework are included with supported Windows desktop installations.

## Files and completion states

- Named person: `Jamie Rivera - +1 410-555-0142.txt`
- Unsaved number: `+1 410-555-0184.txt`
- Email-only identity: `Jamie Rivera - jamie@example.com.txt`
- Named group: `Group - Sunday Plans.txt`
- Untitled group: a short participant list, with all known participants and
  their actual addresses in the transcript header.

Names and addresses come from the selected backup; missing identities are not
guessed. Windows-unsafe/reserved names are sanitized, and colliding names receive
a stable thread-ID suffix. Distinct source threads stay separate unless the
database explicitly links them. Outgoing-only threads use conversation
membership metadata for naming. Timestamps and sender labels use the upstream
renderer; timestamps are displayed in the Windows machine's local timezone.
Replies appear once in timestamp order rather than being repeated beneath an
earlier message. Reactions remain beside their parent message.

`export-report.txt` reports the available message date range when known, thread
counts, and messages that could not be assigned or decoded. An `_PARTIAL.txt`
marker is written **before** the executable starts and remains after interruption,
failure, an incomplete report, or reported missing/undecodable items. A report
whose first line is `Status: complete` plus process exit code zero is required to
rename that marker to `_COMPLETE.txt`. A zero exit code alone is insufficient.
The marker filename is authoritative if the console was closed during a run.
Already written files in a partial folder can be inspected, but they are not a
verified complete export. Rerun to a new folder after resolving the error.

If the backup has no usable Messages database or message history, the run fails
with an explanation rather than claiming success. The report describes what is
in this backup, not what is currently on the phone or in iCloud.

## Build from the pinned source

Install [Rust via rustup](https://rustup.rs/) with the Windows MSVC toolchain,
[Git for Windows](https://git-scm.com/download/win), and Microsoft Visual Studio
Build Tools with **Desktop development with C++** and a Windows SDK. Use current
stable Rust: this upstream source uses Rust edition 2024 and newer stable APIs.
Open a new terminal after installation so Cargo is on `PATH`. A build may need
internet access to download the dependency versions already pinned in
`Cargo.lock`; exporting does not.

From this repository root in Windows PowerShell:

```powershell
cargo build --release --locked -p imessage-exporter
cargo test --workspace --locked
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\windows\Test-Launcher.ps1
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\windows\Build-Package.ps1
```

The build script checks the exact upstream `5.0.1` tag and unchanged lockfile,
builds the Windows executable with `--locked` and static CRT linking (so the
package does not require a separate VC++ Redistributable), checks for `--thread-names`, and
creates a unique package directory and ZIP under `dist`. It includes the
launcher, license, build identity, SHA256, and the exact modified project source.
For redistribution or an offline dependency source bundle, package with:

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\windows\Build-Package.ps1 -VendorDependencies
```

This includes third-party dependency sources/licenses and Cargo configuration
under the package's `source` directory. Retain the GPL license, source, and
dependency notices when distributing the modified program. The upstream
manifest may report version `0.0.0` on this release tag; `SOURCE-INFO.txt` records
the pinned source tag/commit and actual binary hash.

For an already downloaded source-only bundle without Git metadata, build directly
with `cargo build --release --locked -p imessage-exporter` (add `--offline` if the
bundle has vendored dependencies). The packaging script's Git pin checks require
the original Git checkout.

## Direct CLI use

The additional naming/reporting behavior is opt-in. Existing upstream CLI
defaults and renderer behavior remain available when the flag is omitted.

```powershell
.\imessage-exporter.exe --format txt --copy-method disabled --platform iOS `
  --db-path 'C:\path\to\one-completed-backup' `
  --export-path 'C:\path\to\a-new-empty-output-folder' --thread-names
```

Do not pass the backup password as an argument. Let the upstream reader prompt
in the console. The opt-in CLI also maintains partial/completion markers. Use
the double-click launcher for automatic completed-backup selection and fresh
output directories.

## Verification boundaries

Verified on Windows with Rust 1.100.1 and the unchanged upstream lockfile:
1,052 Rust unit/doc tests and 29 Windows PowerShell 5.1 assertions pass. The
acceptance tests include synthetic encrypted backups, wrong passwords, missing
Contacts, separate same-name threads, explicit links, group sender labels,
outgoing-only threads, emoji, multiline text, chronological replies, malformed
bodies, partial output, and source files remaining byte-identical.
The release executable was also exercised against synthetic backups through a
real hidden-password console prompt. Its linked DLLs are Windows system DLLs;
the C runtime is statically linked.

The automated launcher checks use synthetic metadata and temporary output
folders; they do not read a personal Messages database or export a personal
backup. Before relying on a real archive, verify representative individual,
group, outgoing-only, emoji/multiline, and encrypted-backup output against a
backup you are authorized to inspect. Synthetic tests do not establish that a
particular real backup is complete or that every historical message encoding
can be decoded.
