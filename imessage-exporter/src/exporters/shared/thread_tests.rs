//! Synthetic, local-only acceptance checks through the upstream iOS reader and TXT renderer.
//!
//! Every address, contact, message and backup identifier below is invented test data.
//! These tests never discover, read or export a user's Apple Devices backups.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use imessage_database::{
    chrono::FixedOffset,
    plist::{Dictionary, Uid, Value},
    rusqlite::{Connection, params},
    tables::table::DEFAULT_PATH_IOS as MESSAGES_PATH,
    util::platform::Platform,
};

use crate::{
    Config, Options, TXT,
    app::{
        contacts::DEFAULT_PATH_IOS as CONTACTS_PATH, export_type::ExportType,
        test_dir::unique_test_dir, zone::Zone,
    },
    exporters::shared::{driver::run_export, test_support::SAMPLE_DATE},
};

const SECOND: i64 = 1_000_000_000;
const SYNTHETIC_PASSWORD: &str = "synthetic-test-password-not-a-real-backup-secret";

struct BackupFixture {
    root: PathBuf,
    backup: PathBuf,
}

impl BackupFixture {
    fn new() -> Self {
        let root = unique_test_dir("thread-acceptance");
        let backup = root.join("synthetic-backup");
        fs::create_dir_all(backup.join("3d")).unwrap();
        fs::create_dir_all(backup.join("31")).unwrap();
        // Include real backup metadata filenames, while using only synthetic values.
        fs::write(
            backup.join("Manifest.plist"),
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>IsEncrypted</key><false/>
<key>Version</key><string>9.1</string>
<key>Date</key><date>2022-05-19T00:00:00Z</date>
<key>BackupKeyBag</key><data></data>
<key>Applications</key><dict/>
<key>Lockdown</key><dict>
<key>DeviceName</key><string>Synthetic Test iPhone</string>
<key>ProductType</key><string>iPhone14,5</string>
<key>ProductVersion</key><string>17.0</string>
<key>BuildVersion</key><string>21A329</string>
<key>SerialNumber</key><string>SYNTHETIC</string>
<key>UniqueDeviceID</key><string>0000000000000000000000000000000000000000</string>
</dict></dict></plist>"#,
        )
        .unwrap();
        fs::write(
            backup.join("Info.plist"),
            r#"<?xml version="1.0"?><plist version="1.0"><dict>
<key>Device Name</key><string>Synthetic Test iPhone</string>
<key>Last Backup Date</key><date>2022-05-19T00:00:00Z</date>
</dict></plist>"#,
        )
        .unwrap();
        fs::write(
            backup.join("Status.plist"),
            r#"<?xml version="1.0"?><plist version="1.0"><dict>
<key>SnapshotState</key><string>finished</string>
<key>BackupState</key><string>new</string>
</dict></plist>"#,
        )
        .unwrap();
        let manifest = Connection::open(backup.join("Manifest.db")).unwrap();
        manifest
            .execute_batch(
                "CREATE TABLE Files (fileID TEXT PRIMARY KEY, domain TEXT, relativePath TEXT, flags INTEGER, file BLOB);
                 INSERT INTO Files VALUES ('3d0d7e5fb2ce288813306e4d4636395e047a3d28', 'HomeDomain', 'Library/SMS/sms.db', 1, NULL);
                 INSERT INTO Files VALUES ('31bb7ba8914766d4ba40d6dfb6113c8b614be442', 'HomeDomain', 'Library/AddressBook/AddressBook.sqlitedb', 1, NULL);",
            )
            .unwrap();
        drop(manifest);

        let fixture = Self { root, backup };
        fixture.create_messages();
        fixture.create_contacts();
        fixture
    }

    fn messages(&self) -> Connection {
        Connection::open(self.backup.join(MESSAGES_PATH)).unwrap()
    }

    fn create_messages(&self) {
        let db = self.messages();
        db.execute_batch(
            "CREATE TABLE message (
                ROWID INTEGER PRIMARY KEY, guid TEXT NOT NULL, text TEXT,
                service TEXT DEFAULT 'iMessage', handle_id INTEGER,
                date INTEGER NOT NULL, is_from_me INTEGER NOT NULL,
                associated_message_guid TEXT, associated_message_type INTEGER DEFAULT 0,
                attributedBody BLOB, message_summary_info BLOB, date_edited INTEGER DEFAULT 0
             );
             CREATE TABLE chat (ROWID INTEGER PRIMARY KEY, chat_identifier TEXT, service_name TEXT, display_name TEXT);
             CREATE TABLE handle (ROWID INTEGER PRIMARY KEY, id TEXT, person_centric_id TEXT);
             CREATE TABLE chat_handle_join (chat_id INTEGER, handle_id INTEGER);
             CREATE TABLE chat_message_join (chat_id INTEGER, message_id INTEGER);
             CREATE TABLE message_attachment_join (message_id INTEGER, attachment_id INTEGER);
             CREATE TABLE attachment (ROWID INTEGER PRIMARY KEY, filename TEXT);
             CREATE TABLE chat_lookup (chat INTEGER, identifier TEXT);
             INSERT INTO handle (ROWID, id) VALUES
               (1, '+14105550142'), (2, '+14105550184'), (3, 'jamie@example.com'),
               (4, '+12025550142'), (5, '+14105550111'), (6, 'lee@example.com'),
               (7, '+14105550123');
             INSERT INTO chat VALUES
               (1, '+14105550142', 'iMessage', NULL),
               (2, '+14105550184', 'SMS', NULL),
               (3, 'jamie@example.com', 'iMessage', NULL),
               (4, '+12025550142', 'iMessage', NULL),
               (5, 'chat-synthetic-group-a', 'iMessage', 'Sunday Plans'),
               (6, 'chat-synthetic-group-b', 'iMessage', 'Sunday Plans'),
               (7, 'chat-synthetic-untitled', 'iMessage', NULL),
               (8, '+14105550123', 'iMessage', NULL);
             INSERT INTO chat_handle_join VALUES
               (1,1), (2,2), (3,3), (4,4), (5,1), (5,5),
               (6,4), (6,6), (7,1), (7,5), (7,6), (8,7);",
        )
        .unwrap();

        // The newer message has the smaller ROWID and is inserted first.
        Self::message(&db, 1, Some(1), 0, true, 86_400, "Later reply from me");
        Self::message(
            &db,
            2,
            Some(1),
            1,
            false,
            0,
            "First message 👋\nSecond line — café 🎵",
        );
        Self::message(&db, 3, Some(2), 2, false, 10, "Unsaved number message");
        Self::message(&db, 4, Some(3), 3, false, 20, "Email thread stays separate");
        Self::message(&db, 5, Some(4), 4, false, 30, "A different Jamie Rivera");
        Self::message(
            &db,
            6,
            Some(5),
            5,
            false,
            40,
            "Sam speaks in the first group",
        );
        Self::message(
            &db,
            7,
            Some(6),
            6,
            false,
            50,
            "Lee speaks in the second group",
        );
        Self::message(&db, 8, Some(7), 0, true, 60, "The untitled group message");
        Self::message(
            &db,
            9,
            Some(8),
            0,
            true,
            70,
            "Only outgoing, still addressed to Riley",
        );
    }

    fn message(
        db: &Connection,
        rowid: i32,
        chat: Option<i32>,
        handle: i32,
        from_me: bool,
        seconds: i64,
        text: &str,
    ) {
        db.execute(
            "INSERT INTO message (ROWID, guid, text, handle_id, date, is_from_me) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![rowid, format!("synthetic-message-{rowid}"), text, handle, SAMPLE_DATE + seconds * SECOND, from_me],
        )
        .unwrap();
        if let Some(chat) = chat {
            db.execute(
                "INSERT INTO chat_message_join VALUES (?1, ?2)",
                params![chat, rowid],
            )
            .unwrap();
        }
    }

    fn create_contacts(&self) {
        let db = Connection::open(self.backup.join(CONTACTS_PATH)).unwrap();
        db.execute_batch(
            "CREATE TABLE ABPerson (ROWID INTEGER PRIMARY KEY, First TEXT, Last TEXT, PersonLink INTEGER DEFAULT -1);
             CREATE TABLE ABMultiValue (UID INTEGER PRIMARY KEY, record_id INTEGER, property INTEGER, value TEXT);
             CREATE TABLE ABStore (ROWID INTEGER PRIMARY KEY, MeIdentifier INTEGER DEFAULT -1);
             CREATE TABLE ABPersonLink (ROWID INTEGER PRIMARY KEY, PreferredNamePersonID INTEGER);
             CREATE TABLE ABPersonFullTextSearch_content (docid INTEGER PRIMARY KEY);
             INSERT INTO ABPerson (ROWID, First, Last) VALUES
               (1, 'Jamie', 'Rivera'), (2, 'Jamie', 'Rivera'),
               (3, 'Sam', 'Carter'), (4, 'Lee', 'Chen'), (5, 'Riley', 'Morgan');
             INSERT INTO ABMultiValue (record_id, property, value) VALUES
               (1, 3, '+14105550142'), (1, 4, 'jamie@example.com'),
               (2, 3, '+12025550142'), (3, 3, '+14105550111'),
               (4, 4, 'lee@example.com'), (5, 3, '+14105550123');",
        )
        .unwrap();
    }

    fn options(&self, output_name: &str) -> Options {
        let mut options = Options::fake_options(ExportType::Txt);
        options.platform = Platform::iOS;
        options.db_path = self.backup.clone();
        options.export_path = self.root.join(output_name);
        options.timezone = Zone::Fixed(FixedOffset::east_opt(0).unwrap());
        options.thread_names = true;
        fs::create_dir_all(&options.export_path).unwrap();
        options
    }

    fn export(&self, output_name: &str) -> PathBuf {
        let options = self.options(output_name);
        let output = options.export_path.clone();
        let config = Config::new(options).expect("read the synthetic iOS backup");
        let mut exporter = TXT::new(&config).unwrap();
        run_export(&mut exporter).expect("render synthetic messages through upstream TXT");
        output
    }

    fn export_partial(&self, output_name: &str) -> PathBuf {
        let options = self.options(output_name);
        let output = options.export_path.clone();
        let config = Config::new(options).expect("read the synthetic iOS backup");
        let mut exporter = TXT::new(&config).unwrap();
        assert!(
            run_export(&mut exporter).is_err(),
            "partial export must return failure"
        );
        output
    }

    /// Encrypt the actual SQLite payloads and their Manifest entries using the
    /// upstream crypto primitives. Iteration counts are deliberately tiny for
    /// test speed; all keys and passwords are public, synthetic fixture values.
    fn encrypt(&self, include_contacts: bool) {
        use crabapple::backup::{
            crypto::{aes_encrypt_cbc_with_padding, derive_key_from_password},
            models::keyring::EncryptionKey,
        };
        let class_key: EncryptionKey = vec![0x31; 32].into();
        let manifest_key: EncryptionKey = vec![0x42; 32].into();
        let payload_key: EncryptionKey = vec![0x53; 32].into();
        let master_key = derive_key_from_password(
            SYNTHETIC_PASSWORD.as_bytes(),
            b"synthetic-dpsl",
            2,
            b"synthetic-salt",
            2,
        )
        .unwrap();

        let manifest_db_path = self.backup.join("Manifest.db");
        let manifest_db = Connection::open(&manifest_db_path).unwrap();
        for relative in [MESSAGES_PATH, CONTACTS_PATH] {
            let path = self.backup.join(relative);
            let file_id = relative.split_once('/').unwrap().1;
            if relative == CONTACTS_PATH && !include_contacts {
                manifest_db
                    .execute("DELETE FROM Files WHERE fileID = ?1", [file_id])
                    .unwrap();
                fs::remove_file(path).unwrap();
                continue;
            }
            let plaintext = fs::read(&path).unwrap();
            let wrapped = key_pair(&class_key, &payload_key);
            let metadata = encrypted_file_metadata(plaintext.len() as u64, wrapped);
            manifest_db
                .execute(
                    "UPDATE Files SET file = ?1 WHERE fileID = ?2",
                    params![metadata, file_id],
                )
                .unwrap();
            fs::write(
                path,
                aes_encrypt_cbc_with_padding(&plaintext, &payload_key).unwrap(),
            )
            .unwrap();
        }
        drop(manifest_db);
        let plaintext_manifest = fs::read(&manifest_db_path).unwrap();
        fs::write(
            &manifest_db_path,
            aes_encrypt_cbc_with_padding(&plaintext_manifest, &manifest_key).unwrap(),
        )
        .unwrap();

        let mut keybag = Vec::new();
        let mut tlv = |tag: &[u8; 4], bytes: &[u8]| {
            keybag.extend_from_slice(tag);
            keybag.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
            keybag.extend_from_slice(bytes);
        };
        tlv(b"TYPE", &1u32.to_be_bytes());
        tlv(b"UUID", &[0x11; 16]);
        tlv(b"WRAP", &2u32.to_be_bytes());
        tlv(b"DPSL", b"synthetic-dpsl");
        tlv(b"DPIC", &2u32.to_be_bytes());
        tlv(b"SALT", b"synthetic-salt");
        tlv(b"ITER", &2u32.to_be_bytes());
        tlv(b"UUID", &[0x22; 16]);
        tlv(b"CLAS", &1u32.to_be_bytes());
        tlv(b"WRAP", &2u32.to_be_bytes());
        tlv(b"WPKY", &wrap_key(&master_key, &class_key));

        let manifest_plist = self.backup.join("Manifest.plist");
        let mut manifest = Value::from_file(&manifest_plist).unwrap();
        let dict = manifest.as_dictionary_mut().unwrap();
        dict.insert("IsEncrypted".into(), Value::Boolean(true));
        dict.insert("BackupKeyBag".into(), Value::Data(keybag));
        dict.insert(
            "ManifestKey".into(),
            Value::Data(key_pair(&class_key, &manifest_key)),
        );
        manifest.to_file_binary(manifest_plist).unwrap();
    }

    fn make_source_read_only(&self) {
        for relative in snapshot(&self.backup).keys() {
            let path = self.backup.join(relative);
            let mut permissions = fs::metadata(&path).unwrap().permissions();
            permissions.set_readonly(true);
            fs::set_permissions(path, permissions).unwrap();
        }
    }
}

/// Test-only RFC 3394 key wrapping. CBC's first block with a zero IV is
/// AES(block), allowing use of the already locked upstream AES dependency.
fn wrap_key(key: &crabapple::backup::models::keyring::EncryptionKey, plaintext: &[u8]) -> Vec<u8> {
    use crabapple::backup::crypto::aes_encrypt_cbc_with_padding;
    assert!(plaintext.len() >= 16 && plaintext.len().is_multiple_of(8));
    let mut result = vec![0xa6; 8];
    result.extend_from_slice(plaintext);
    let count = plaintext.len() / 8;
    for pass in 0..6 {
        for index in 1..=count {
            let mut block = Vec::from(&result[..8]);
            block.extend_from_slice(&result[index * 8..(index + 1) * 8]);
            let encrypted = aes_encrypt_cbc_with_padding(&block, key).unwrap();
            let step = ((count * pass + index) as u64).to_be_bytes();
            for offset in 0..8 {
                result[offset] = encrypted[offset] ^ step[offset];
            }
            result[index * 8..(index + 1) * 8].copy_from_slice(&encrypted[8..16]);
        }
    }
    result
}

fn key_pair(
    class_key: &crabapple::backup::models::keyring::EncryptionKey,
    file_key: &[u8],
) -> Vec<u8> {
    let mut pair = 1u32.to_le_bytes().to_vec();
    pair.extend(wrap_key(class_key, file_key));
    pair
}

fn encrypted_file_metadata(size: u64, key: Vec<u8>) -> Vec<u8> {
    let mut object = Dictionary::new();
    for (name, value) in [
        ("LastModified", 1),
        ("Flags", 1),
        ("GroupID", 501),
        ("LastStatusChange", 1),
        ("Birth", 1),
        ("Size", size),
        ("Mode", 0o100644),
        ("UserID", 501),
        ("InodeNumber", 1),
        ("ProtectionClass", 1),
    ] {
        object.insert(name.into(), Value::Integer(value.into()));
    }
    object.insert("EncryptionKey".into(), Value::Uid(Uid::new(2)));
    let mut data = Dictionary::new();
    data.insert("NS.data".into(), Value::Data(key));
    let mut top = Dictionary::new();
    top.insert("root".into(), Value::Uid(Uid::new(1)));
    let mut archive = Dictionary::new();
    archive.insert("$archiver".into(), Value::String("NSKeyedArchiver".into()));
    archive.insert("$version".into(), Value::Integer(100000u64.into()));
    archive.insert("$top".into(), Value::Dictionary(top));
    archive.insert(
        "$objects".into(),
        Value::Array(vec![
            Value::String("$null".into()),
            Value::Dictionary(object),
            Value::Dictionary(data),
        ]),
    );
    let mut bytes = Vec::new();
    Value::Dictionary(archive)
        .to_writer_binary(&mut bytes)
        .unwrap();
    bytes
}

impl Drop for BackupFixture {
    fn drop(&mut self) {
        // Only modify this test's owned synthetic files when clearing Windows's
        // read-only bit for cleanup. Never enumerate the user's backup roots.
        for relative in snapshot(&self.backup).keys() {
            let path = self.backup.join(relative);
            if let Ok(metadata) = fs::metadata(&path) {
                let mut permissions = metadata.permissions();
                #[allow(clippy::permissions_set_readonly_false)]
                permissions.set_readonly(false);
                let _ = fs::set_permissions(path, permissions);
            }
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// Exact byte equality is stronger than comparing only content hashes, and
/// also detects any new WAL, SHM or journal file added under the source.
fn snapshot(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn collect(root: &Path, current: &Path, files: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in fs::read_dir(current).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                collect(root, &path, files);
            } else {
                files.insert(
                    path.strip_prefix(root).unwrap().to_path_buf(),
                    fs::read(path).unwrap(),
                );
            }
        }
    }
    let mut files = BTreeMap::new();
    collect(root, root, &mut files);
    files
}

fn text_at(output: &Path, filename: &str) -> String {
    // The pinned TXT templates use the checkout's native line endings. Compare
    // logical lines so both CRLF Windows checkouts and LF Unix checkouts pass.
    fs::read_to_string(output.join(filename))
        .unwrap_or_else(|why| panic!("{filename}: {why}"))
        .replace("\r\n", "\n")
}

#[test]
fn ios_threads_export_real_addresses_groups_outgoing_unicode_and_chronology_read_only() {
    let fixture = BackupFixture::new();
    let before = snapshot(&fixture.backup);
    fixture.make_source_read_only();
    let output = fixture.export("first-export");

    let named = text_at(&output, "Jamie Rivera - +14105550142.txt");
    assert!(
        named.contains("First message 👋\nSecond line — café 🎵"),
        "transcript: {named:?}"
    );
    assert!(named.find("First message").unwrap() < named.find("Later reply").unwrap());
    assert!(named.contains("Jamie Rivera"));
    assert!(named.contains("Me"));
    assert!(
        named.contains("2022"),
        "timestamps must remain in the upstream transcript"
    );
    assert!(text_at(&output, "+14105550184.txt").contains("Unsaved number message"));
    assert!(
        text_at(&output, "Jamie Rivera - jamie@example.com.txt")
            .contains("Email thread stays separate")
    );
    assert!(
        text_at(&output, "Jamie Rivera - +12025550142.txt").contains("A different Jamie Rivera")
    );

    let first_group = text_at(&output, "Group - Sunday Plans [thread-5].txt");
    let second_group = text_at(&output, "Group - Sunday Plans [thread-6].txt");
    for participant in ["Jamie Rivera - +14105550142", "Sam Carter - +14105550111"] {
        assert!(
            first_group.contains(participant),
            "missing group participant: {participant}"
        );
    }
    assert!(first_group.contains("\nSam Carter - +14105550111\nSam speaks"));
    assert!(second_group.contains("\nLee Chen - lee@example.com\nLee speaks"));
    assert!(second_group.contains("Jamie Rivera - +12025550142"));
    assert!(second_group.contains("Lee Chen - lee@example.com"));
    assert!(!first_group.contains("Lee speaks"));

    let untitled = snapshot(&output)
        .into_iter()
        .find(|(_, content)| {
            String::from_utf8_lossy(content).contains("The untitled group message")
        })
        .expect("untitled group has a transcript");
    assert!(untitled.0.to_string_lossy().starts_with("Group - "));
    let untitled_text = String::from_utf8(untitled.1).unwrap();
    for address in ["+14105550142", "+14105550111", "lee@example.com"] {
        assert!(untitled_text.contains(address));
    }
    let outgoing = text_at(&output, "Riley Morgan - +14105550123.txt");
    assert!(outgoing.contains("Only outgoing, still addressed to Riley"));
    assert!(outgoing.contains("Riley Morgan - +14105550123"));
    assert!(outgoing.contains("\nMe\n"));

    let report = text_at(&output, "export-report.txt");
    assert!(report.starts_with("Status: complete"));
    assert!(report.contains("Threads exported: 8"));
    assert!(
        report.contains("2022-05-18"),
        "oldest date missing: {report}"
    );
    assert!(
        report.contains("2022-05-19"),
        "newest date missing: {report}"
    );
    // The CLI parent clears this marker only after child-process exit and
    // plaintext temporary-file cleanup. Direct writer tests stop before that.
    assert!(output.join("_PARTIAL.txt").exists());
    assert!(!output.join("attachments").exists());
    assert_eq!(
        before,
        snapshot(&fixture.backup),
        "source backup changed during export"
    );

    // A new destination produces the same transcript names and bytes; it does
    // not append a second copy of the messages to a previous run's output.
    let repeated = fixture.export("second-export");
    assert_ne!(output, repeated);
    assert_eq!(named, text_at(&repeated, "Jamie Rivera - +14105550142.txt"));
    assert_eq!(
        first_group,
        text_at(&repeated, "Group - Sunday Plans [thread-5].txt")
    );
    assert_eq!(before, snapshot(&fixture.backup));
}

#[test]
fn ios_same_participant_threads_stay_distinct_unless_database_explicitly_links_them() {
    let fixture = BackupFixture::new();
    {
        let db = fixture.messages();
        db.execute_batch(
            "INSERT INTO chat VALUES (9, '+14105550142', 'SMS', NULL);
             INSERT INTO chat_handle_join VALUES (9,1);",
        )
        .unwrap();
        BackupFixture::message(&db, 10, Some(9), 1, false, 80, "Distinct SMS source thread");
    }
    let distinct = fixture.export("distinct");
    let first = text_at(&distinct, "Jamie Rivera - +14105550142 [thread-1].txt");
    let second = text_at(&distinct, "Jamie Rivera - +14105550142 [thread-9].txt");
    assert!(!first.contains("Distinct SMS source thread"));
    assert!(second.contains("Distinct SMS source thread"));
    assert!(text_at(&distinct, "export-report.txt").contains("Threads exported: 9"));

    fixture
        .messages()
        .execute_batch("INSERT INTO chat_lookup VALUES (1, 'explicit-service-link'), (9, 'explicit-service-link');")
        .unwrap();
    let linked = fixture.export("linked");
    let joined = text_at(&linked, "Jamie Rivera - +14105550142.txt");
    assert!(joined.contains("First message"));
    assert!(joined.contains("Distinct SMS source thread"));
    assert!(joined.contains("Source chat IDs: 1, 9"));
    assert!(text_at(&linked, "export-report.txt").contains("Threads exported: 8"));
}

#[test]
fn ios_unassigned_message_is_preserved_and_marks_output_partial() {
    let fixture = BackupFixture::new();
    {
        let db = fixture.messages();
        BackupFixture::message(&db, 10, None, 2, false, 90, "Unassigned synthetic message");
    }
    let output = fixture.export_partial("unassigned");
    assert!(text_at(&output, "orphaned.txt").contains("Unassigned synthetic message"));
    assert!(text_at(&output, "export-report.txt").starts_with("Status: partial"));
    assert!(output.join("_PARTIAL.txt").is_file());
    assert!(text_at(&output, "export-issues.txt").contains("row 10"));
}

#[test]
fn ios_undecodable_body_and_empty_backup_are_reported_partial() {
    let fixture = BackupFixture::new();
    fixture
        .messages()
        .execute_batch(
            "UPDATE message SET text = NULL, attributedBody = x'00ff010203' WHERE ROWID = 3;",
        )
        .unwrap();
    let output = fixture.export_partial("undecodable");
    assert!(text_at(&output, "export-report.txt").contains("Empty or undecodable bodies: 1"));
    assert!(text_at(&output, "export-issues.txt").contains("row 3"));
    assert!(output.join("_PARTIAL.txt").is_file());

    fixture
        .messages()
        .execute_batch("DELETE FROM chat_message_join; DELETE FROM message;")
        .unwrap();
    let output = fixture.export_partial("empty");
    assert!(text_at(&output, "export-report.txt").contains("Threads exported: 0"));
    assert!(output.join("_PARTIAL.txt").is_file());
}

#[test]
fn ios_reply_bodies_appear_once_in_chronological_order() {
    let fixture = BackupFixture::new();
    {
        let db = fixture.messages();
        db.execute_batch(
            "ALTER TABLE message ADD COLUMN thread_originator_guid TEXT;
             ALTER TABLE message ADD COLUMN thread_originator_part TEXT;",
        )
        .unwrap();
        BackupFixture::message(
            &db,
            10,
            Some(1),
            1,
            false,
            100,
            "Original chronological message",
        );
        BackupFixture::message(
            &db,
            11,
            Some(1),
            0,
            true,
            110,
            "Intervening chronological message",
        );
        BackupFixture::message(
            &db,
            12,
            Some(1),
            1,
            false,
            120,
            "Reply chronological message",
        );
        db.execute_batch(
            "UPDATE message SET thread_originator_guid = 'synthetic-message-10', thread_originator_part = '0' WHERE ROWID = 12;",
        ).unwrap();
    }
    let output = fixture.export("chronological-replies");
    let transcript = text_at(&output, "Jamie Rivera - +14105550142.txt");
    let messages = [
        "Original chronological message",
        "Intervening chronological message",
        "Reply chronological message",
    ];
    let mut prior = 0;
    for message in messages {
        assert_eq!(
            transcript.matches(message).count(),
            1,
            "duplicated body: {message}"
        );
        let position = transcript.find(message).unwrap();
        assert!(
            position > prior,
            "reply was rendered outside date order: {transcript}"
        );
        prior = position;
    }
}

#[test]
fn ios_undecodable_app_placeholder_marks_output_partial() {
    let fixture = BackupFixture::new();
    fixture.messages().execute_batch(
        "ALTER TABLE message ADD COLUMN balloon_bundle_id TEXT;
         ALTER TABLE message ADD COLUMN payload_data BLOB;
         UPDATE message SET text = '�', balloon_bundle_id = 'com.example.SyntheticTest', payload_data = x'00ff010203' WHERE ROWID = 3;",
    ).unwrap();
    let output = fixture.export_partial("undecodable-app");
    assert!(text_at(&output, "+14105550184.txt").contains("Unable to format app message"));
    assert!(text_at(&output, "export-report.txt").contains("Empty or undecodable bodies: 1"));
    assert!(text_at(&output, "export-issues.txt").contains("row 3"));
}

#[test]
fn ios_encrypted_input_uses_upstream_reader_rejects_wrong_password_and_keeps_source_unchanged() {
    // Keep encrypted variants sequential in one test: the locked upstream
    // crabapple version uses one process-global temporary Manifest.db path.
    for include_contacts in [true, false] {
        let fixture = BackupFixture::new();
        fixture.encrypt(include_contacts);
        let before = snapshot(&fixture.backup);
        fixture.make_source_read_only();
        let mut bad = fixture.options("wrong-password");
        bad.cleartext_password = Some("wrong-synthetic-password".into());
        let error = Config::new(bad)
            .err()
            .expect("wrong password must be rejected");
        assert!(error.to_string().contains("password was incorrect"));

        let mut options = fixture.options("encrypted");
        let output = options.export_path.clone();
        options.cleartext_password = Some(SYNTHETIC_PASSWORD.into());
        let config =
            Config::new(options).expect("decrypt the synthetic backup with upstream reader");
        assert!(config.data_source.backup.is_some());
        let temporary_messages = PathBuf::from(config.data_source.db().path().unwrap());
        let temporary_manifest = config
            .data_source
            .backup
            .as_ref()
            .unwrap()
            .manifest_db_path()
            .to_path_buf();
        let mut exporter = TXT::new(&config).unwrap();
        run_export(&mut exporter).unwrap();
        drop(exporter);
        drop(config);
        let filename = if include_contacts {
            "Jamie Rivera - +14105550142.txt"
        } else {
            "+14105550142.txt"
        };
        assert!(text_at(&output, filename).contains("First message 👋\nSecond line — café 🎵"));
        assert!(text_at(&output, "export-report.txt").starts_with("Status: complete"));
        assert!(
            !temporary_messages.exists(),
            "decrypted Messages database was left behind"
        );
        assert!(
            !temporary_manifest.exists(),
            "decrypted Manifest database was left behind"
        );
        assert_eq!(before, snapshot(&fixture.backup));
        for content in snapshot(&output).values() {
            assert!(!String::from_utf8_lossy(content).contains(SYNTHETIC_PASSWORD));
        }
    }
}

#[test]
fn ios_missing_or_non_messages_database_fails_without_creating_source_files() {
    let fixture = BackupFixture::new();
    fs::remove_file(fixture.backup.join(MESSAGES_PATH)).unwrap();
    let before = snapshot(&fixture.backup);
    assert!(Config::new(fixture.options("missing-db")).is_err());
    assert_eq!(before, snapshot(&fixture.backup));

    {
        let db = fixture.messages();
        db.execute_batch("CREATE TABLE unrelated (value TEXT);")
            .unwrap();
    }
    let before = snapshot(&fixture.backup);
    assert!(Config::new(fixture.options("unusable-db")).is_err());
    assert_eq!(before, snapshot(&fixture.backup));
}

#[test]
fn ios_absent_contacts_still_exports_actual_addresses() {
    let fixture = BackupFixture::new();
    fs::remove_file(fixture.backup.join(CONTACTS_PATH)).unwrap();
    let before = snapshot(&fixture.backup);
    let output = fixture.export("no-contacts");
    assert!(text_at(&output, "+14105550142.txt").contains("First message"));
    assert!(text_at(&output, "jamie@example.com.txt").contains("Email thread stays separate"));
    assert_eq!(before, snapshot(&fixture.backup));
}

#[test]
fn interrupted_export_retains_partial_marker_and_refuses_to_append() {
    let fixture = BackupFixture::new();
    let config = Config::new(fixture.options("interrupted")).unwrap();
    let output = config.options.export_path.clone();
    // An exporter that is dropped before finish represents interruption after
    // initialization; only a successful finish is permitted to remove the marker.
    drop(TXT::new(&config).unwrap());
    assert!(output.join("_PARTIAL.txt").is_file());
    assert!(text_at(&output, "export-report.txt").starts_with("Status: partial"));
    assert!(
        TXT::new(&config).is_err(),
        "a rerun must not append to interrupted output"
    );
}

#[test]
#[ignore = "opt-in helper for baseline/release smoke tests; requires IPHONE_EXPORT_KEEP_FIXTURE"]
fn prepare_retained_synthetic_cli_fixture() {
    let target = PathBuf::from(
        std::env::var_os("IPHONE_EXPORT_KEEP_FIXTURE")
            .expect("set IPHONE_EXPORT_KEEP_FIXTURE to a fresh local fixture directory"),
    );
    assert!(target.is_absolute());
    fs::create_dir(&target).expect("fixture destination must be fresh");
    for (name, encrypted) in [("unencrypted", false), ("encrypted", true)] {
        let fixture = BackupFixture::new();
        if encrypted {
            fixture.encrypt(true);
        }
        let destination = target.join(name);
        fs::create_dir(&destination).unwrap();
        for (relative, bytes) in snapshot(&fixture.backup) {
            let path = destination.join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
    }
    eprintln!("Synthetic CLI fixtures retained at {}", target.display());
}
