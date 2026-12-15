//! Opt-in, source-thread-based naming. Addresses come from chat membership, not
//! from the first incoming message or a contact's other unrelated addresses.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::Path,
};

use imessage_database::{rusqlite::Connection, tables::chat::Chat};

use super::{contacts::ContactsIndex, error::RuntimeError};

const RESERVED_FILES: [&str; 5] = [
    "export-report.txt",
    "_PARTIAL.txt",
    "_COMPLETE.txt",
    "orphaned.txt",
    "export-issues.txt",
];

/// One actual address in the source conversation, optionally labelled by Contacts.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ThreadParticipant {
    pub address: Option<String>,
    pub contact_label: Option<String>,
    pub handle_ids: BTreeSet<i32>,
}

impl ThreadParticipant {
    pub fn label(&self) -> String {
        match (&self.contact_label, &self.address) {
            (Some(name), Some(address)) if name != address => format!("{name} - {address}"),
            (_, Some(address)) => address.clone(),
            _ => format!(
                "Unknown participant (handle {}; address unavailable)",
                self.handle_ids
                    .iter()
                    .map(i32::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }
}

/// Complete naming input and resolved output for one explicitly linked thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadMetadata {
    /// Stable ID from this backup: the smallest source chat row ID.
    pub thread_id: i32,
    pub source_chat_ids: BTreeSet<i32>,
    pub title: Option<String>,
    pub is_group: bool,
    pub participants: Vec<ThreadParticipant>,
    pub filename: String,
}

impl ThreadMetadata {
    pub fn header(&self) -> String {
        let mut header = format!(
            "Conversation: {}\nThread ID: {}\nSource chat IDs: {}\nParticipants (addresses stored in this backup):\n",
            thread_basename(self),
            self.thread_id,
            self.source_chat_ids
                .iter()
                .map(i32::to_string)
                .collect::<Vec<_>>()
                .join(", "),
        );
        if self.participants.is_empty() {
            header.push_str("- Participant addresses unavailable in this backup\n");
        }
        for participant in &self.participants {
            header.push_str("- ");
            header.push_str(&participant.label());
            header.push('\n');
        }
        header.push_str("Local sender: backup owner (outgoing messages)\n\n");
        header
    }
}

/// Merge only explicit database links. Matching contacts, phone/email ownership,
/// participant sets, titles, and chat identifiers are never evidence of identity.
pub fn explicit_thread_ids(
    chats: &HashMap<i32, Chat>,
    lookup: &HashMap<i32, i32>,
) -> HashMap<i32, i32> {
    let mut graph: BTreeMap<i32, BTreeSet<i32>> =
        chats.keys().map(|id| (*id, BTreeSet::new())).collect();
    for (&id, &canonical) in lookup {
        graph.entry(id).or_default().insert(canonical);
        graph.entry(canonical).or_default().insert(id);
    }
    let mut result = HashMap::new();
    for &first in graph.keys() {
        if result.contains_key(&first) {
            continue;
        }
        let mut stack = vec![first];
        let mut members = BTreeSet::new();
        while let Some(id) = stack.pop() {
            if members.insert(id) {
                stack.extend(graph[&id].iter().copied());
            }
        }
        // Prefer a real chat row, even when a missing row bridges valid chats.
        let canonical = members
            .iter()
            .copied()
            .find(|id| chats.contains_key(id))
            .unwrap_or(first);
        result.extend(members.into_iter().map(|id| (id, canonical)));
    }
    result
}

/// Construct a readable name before filesystem sanitization and collision handling.
pub fn thread_basename(thread: &ThreadMetadata) -> String {
    if thread.is_group {
        if let Some(title) = &thread.title {
            return format!("Group - {title}");
        }
        let names: Vec<String> = thread
            .participants
            .iter()
            .take(3)
            .map(ThreadParticipant::label)
            .collect();
        let mut name = if names.is_empty() {
            "Unknown participants".into()
        } else {
            names.join(", ")
        };
        if thread.participants.len() > 3 {
            name.push_str(&format!(" and {} others", thread.participants.len() - 3));
        }
        format!("Group - {name}")
    } else if let Some(participant) = thread
        .participants
        .iter()
        .find(|participant| participant.address.is_some())
        .or_else(|| thread.participants.first())
    {
        participant.label()
    } else {
        format!("Thread {} - Unknown participant", thread.thread_id)
    }
}

/// Replace Windows-invalid characters, trim disallowed trailing punctuation,
/// and avoid device names even when they have an extension (e.g. CON.notes).
pub fn sanitize_thread_basename(name: &str) -> String {
    let replaced: String = name
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let mut result = replaced.trim().trim_end_matches(['.', ' ']).to_string();
    if result.is_empty() {
        result = "Thread".into();
    }
    let stem = result
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_uppercase();
    let reserved = matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CLOCK$" | "CONIN$" | "CONOUT$"
    ) || stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|suffix| {
            matches!(
                suffix,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        });
    if reserved {
        result.insert(0, '_');
    }
    result
}

fn fit_name(name: &str, suffix: &str, limit: usize) -> String {
    let budget = limit.saturating_sub(suffix.len() + ".txt".len());
    let end = name.floor_char_boundary(budget.min(name.len()));
    let stem = sanitize_thread_basename(&name[..end]);
    let stem = &stem[..stem.floor_char_boundary(budget.min(stem.len()))];
    format!("{stem}{suffix}.txt")
}

/// Assign every filename before writing. Collision keys include truncation and
/// case folding; IDs remain stable regardless of HashMap iteration order.
pub fn assign_filenames(
    threads: &mut BTreeMap<i32, ThreadMetadata>,
    limit: usize,
) -> Result<(), RuntimeError> {
    // Enough room for the full i32 ID, collision counter and .txt extension.
    if limit < 48 {
        return Err(RuntimeError::InvalidOptions("Output folder path is too long for safe transcript filenames. Choose a shorter output path.".into()));
    }
    for thread in threads.values_mut() {
        thread.filename.clear();
    }
    let bases: BTreeMap<i32, String> = threads
        .iter()
        .map(|(&id, thread)| (id, sanitize_thread_basename(&thread_basename(thread))))
        .collect();
    let mut counts = HashMap::<String, usize>::new();
    for base in bases.values() {
        *counts
            .entry(fit_name(base, "", limit).to_uppercase())
            .or_default() += 1;
    }
    let mut used: HashSet<String> = RESERVED_FILES
        .iter()
        .map(|name| name.to_uppercase())
        .collect();
    // Reserve unique natural names first, so an ID suffix cannot steal one.
    for (&id, base) in &bases {
        let name = fit_name(base, "", limit);
        let key = name.to_uppercase();
        if counts[&key] == 1 && used.insert(key) {
            threads.get_mut(&id).unwrap().filename = name;
        }
    }
    for (&id, base) in &bases {
        if !threads[&id].filename.is_empty() {
            continue;
        }
        let mut attempt = 0;
        loop {
            let suffix = if attempt == 0 {
                format!(" [thread-{id}]")
            } else {
                format!(" [thread-{id}-{attempt}]")
            };
            let name = fit_name(base, &suffix, limit);
            if used.insert(name.to_uppercase()) {
                threads.get_mut(&id).unwrap().filename = name;
                break;
            }
            attempt += 1;
        }
    }
    Ok(())
}

/// Resolve addresses directly through Contacts, retaining the address exactly.
pub fn participant_for_address(
    handle_id: i32,
    address: &str,
    contacts: &ContactsIndex,
) -> ThreadParticipant {
    // An address claimed by multiple unrelated contact records is ambiguous.
    let contact_label = contacts
        .identity(address)
        .and_then(|_| contacts.lookup(address))
        .map(|name| name.full)
        .filter(|name| !name.trim().is_empty());
    ThreadParticipant {
        address: Some(address.to_owned()),
        contact_label,
        handle_ids: BTreeSet::from([handle_id]),
    }
}

/// Explicit source inputs used to name transcripts without probing message bodies.
pub struct ThreadNamingInput<'a> {
    pub db: &'a Connection,
    pub chats: &'a HashMap<i32, Chat>,
    pub mapping: &'a HashMap<i32, i32>,
    pub representatives: &'a HashMap<i32, i32>,
    pub membership: &'a HashMap<i32, BTreeSet<i32>>,
    pub handles: &'a HashMap<i32, String>,
    pub contacts: &'a ContactsIndex,
    pub output: &'a Path,
}

/// Build metadata from membership without depending on incoming messages.
pub fn build_thread_metadata(
    input: ThreadNamingInput<'_>,
) -> Result<HashMap<i32, ThreadMetadata>, RuntimeError> {
    let ThreadNamingInput {
        db,
        chats,
        mapping,
        representatives,
        membership,
        handles,
        contacts,
        output,
    } = input;
    let mut groups = BTreeMap::<i32, ThreadMetadata>::new();
    let mut group_style = HashSet::new();
    let mut known_membership = membership.clone();
    // Include former group members whose incoming messages remain in history.
    let has_recovered: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name = 'chat_recoverable_message_join' AND type = 'table')",
        [], |row| row.get(0),
    )?;
    let join_tables = if has_recovered {
        &["chat_message_join", "chat_recoverable_message_join"][..]
    } else {
        &["chat_message_join"][..]
    };
    for table in join_tables {
        let mut sender_statement = db.prepare(&format!(
            "SELECT DISTINCT j.chat_id, m.handle_id FROM {table} j JOIN message m ON m.ROWID = j.message_id WHERE m.is_from_me = 0 AND m.handle_id IS NOT NULL AND m.handle_id != 0"
        ))?;
        for row in sender_statement
            .query_map([], |row| Ok((row.get::<_, i32>(0)?, row.get::<_, i32>(1)?)))?
        {
            let (chat, handle) = row?;
            known_membership.entry(chat).or_default().insert(handle);
        }
    }
    // Old databases need not have style; chat_handle_join remains authoritative.
    let mut statement = db.prepare("SELECT ROWID, * FROM chat")?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        if row.get::<_, i32>("style").ok() == Some(43)
            && let Ok(id) = row.get::<_, i32>("ROWID")
        {
            group_style.insert(id);
        }
    }
    for (&chat_id, chat) in chats {
        let id = mapping.get(&chat_id).copied().unwrap_or(chat_id);
        let representative = representatives
            .get(&chat_id)
            .and_then(|id| chats.get(id))
            .unwrap_or(chat);
        let entry = groups.entry(id).or_insert_with(|| ThreadMetadata {
            thread_id: id,
            source_chat_ids: BTreeSet::new(),
            title: representative.display_name().map(str::to_owned),
            is_group: false,
            participants: Vec::new(),
            filename: String::new(),
        });
        entry.source_chat_ids.insert(chat_id);
        let members = known_membership.get(&chat_id);
        let source_is_group = group_style.contains(&chat_id)
            || chat.display_name().is_some()
            || members.is_some_and(|members| members.iter().filter(|id| **id != 0).count() > 1);
        entry.is_group |= source_is_group;
        for &handle_id in members.into_iter().flatten().filter(|id| **id != 0) {
            let participant = match handles
                .get(&handle_id)
                .filter(|address| !address.trim().is_empty())
            {
                Some(address) => participant_for_address(handle_id, address, contacts),
                None => ThreadParticipant {
                    address: None,
                    contact_label: None,
                    handle_ids: BTreeSet::from([handle_id]),
                },
            };
            if let Some(existing) = entry.participants.iter_mut().find(|existing| {
                participant.address.is_some() && existing.address == participant.address
            }) {
                existing.handle_ids.insert(handle_id);
            } else {
                entry.participants.push(participant);
            }
        }
        // If join rows are absent, a direct-chat identifier is still a stored
        // address. Do not present an opaque group ID as a phone number.
        let identifier = &chat.chat_identifier;
        let is_address = identifier.contains('@')
            || (identifier.chars().any(|c| c.is_ascii_digit())
                && identifier
                    .chars()
                    .all(|c| c.is_ascii_digit() || matches!(c, '+' | '-' | '(' | ')' | '.' | ' ')));
        let has_member_address = members.is_some_and(|members| {
            members.iter().any(|id| {
                *id != 0
                    && handles
                        .get(id)
                        .is_some_and(|address| !address.trim().is_empty())
            })
        });
        if !source_is_group
            && !has_member_address
            && is_address
            && !entry
                .participants
                .iter()
                .any(|participant| participant.address.as_ref() == Some(identifier))
        {
            let mut participant = participant_for_address(0, identifier, contacts);
            participant.handle_ids.clear();
            entry.participants.push(participant);
        }
    }
    for thread in groups.values_mut() {
        thread.participants.sort();
    }
    // Conservative byte budget also stays below Windows UTF-16 path limits.
    let absolute = if output.is_absolute() {
        output.to_path_buf()
    } else {
        std::env::current_dir()?.join(output)
    };
    let limit = 240usize
        .saturating_sub(
            absolute
                .as_os_str()
                .to_string_lossy()
                .encode_utf16()
                .count()
                + 1,
        )
        .min(220);
    assign_filenames(&mut groups, limit)?;
    Ok(groups.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(id: i32, label: Option<&str>, address: &str) -> ThreadMetadata {
        ThreadMetadata {
            thread_id: id,
            source_chat_ids: BTreeSet::from([id]),
            title: None,
            is_group: false,
            participants: vec![ThreadParticipant {
                address: Some(address.into()),
                contact_label: label.map(str::to_owned),
                handle_ids: BTreeSet::from([id]),
            }],
            filename: String::new(),
        }
    }

    fn chat(id: i32, identifier: &str) -> Chat {
        Chat {
            rowid: id,
            chat_identifier: identifier.into(),
            service_name: Some("iMessage".into()),
            display_name: None,
            is_filtered: None,
            is_blackholed: None,
            is_pending_review: None,
        }
    }

    fn metadata_db() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE chat (ROWID INTEGER PRIMARY KEY, style INTEGER);
            CREATE TABLE message (ROWID INTEGER PRIMARY KEY, handle_id INTEGER, is_from_me INTEGER);
            CREATE TABLE chat_message_join (chat_id INTEGER, message_id INTEGER);",
        )
        .unwrap();
        db
    }

    #[test]
    fn linked_threads_keep_all_fallback_addresses_regardless_of_row_order() {
        let db = metadata_db();
        let mut previous = None;
        for order in [[1, 2], [2, 1]] {
            let chats: HashMap<_, _> = order
                .into_iter()
                .map(|id| {
                    (
                        id,
                        chat(
                            id,
                            if id == 1 {
                                "+14105550142"
                            } else {
                                "jamie@example.com"
                            },
                        ),
                    )
                })
                .collect();
            let mapping = explicit_thread_ids(&chats, &HashMap::from([(1, 2)]));
            let metadata = build_thread_metadata(ThreadNamingInput {
                db: &db,
                chats: &chats,
                mapping: &mapping,
                representatives: &HashMap::new(),
                membership: &HashMap::new(),
                handles: &HashMap::new(),
                contacts: &ContactsIndex::default(),
                output: Path::new("."),
            })
            .unwrap();
            let thread = &metadata[&1];
            assert_eq!(thread.participants.len(), 2);
            assert_eq!(thread.filename, "+14105550142.txt");
            assert!(thread.header().contains("jamie@example.com"));
            if let Some(previous) = previous {
                assert_eq!(&previous, thread);
            }
            previous = Some(thread.clone());
        }
    }

    #[test]
    fn recovered_messages_contribute_former_group_participant_addresses() {
        let db = metadata_db();
        db.execute_batch(
            "INSERT INTO chat VALUES (1, 43);
            CREATE TABLE chat_recoverable_message_join (chat_id INTEGER, message_id INTEGER);
            INSERT INTO message VALUES (10, 7, 0);
            INSERT INTO chat_recoverable_message_join VALUES (1, 10);",
        )
        .unwrap();
        let chats = HashMap::from([(1, chat(1, "chat-group-with-deleted-member"))]);
        let metadata = build_thread_metadata(ThreadNamingInput {
            db: &db,
            chats: &chats,
            mapping: &HashMap::from([(1, 1)]),
            representatives: &HashMap::new(),
            membership: &HashMap::new(),
            handles: &HashMap::from([(7, "former@example.com".into())]),
            contacts: &ContactsIndex::default(),
            output: Path::new("."),
        })
        .unwrap();
        assert!(metadata[&1].is_group);
        assert_eq!(metadata[&1].filename, "Group - former@example.com.txt");
        assert!(metadata[&1].header().contains("- former@example.com\n"));
    }

    #[test]
    fn exact_addresses_and_contact_labels_are_preserved() {
        assert_eq!(
            thread_basename(&person(1, Some("Jamie Rivera"), "+1 410-555-0142")),
            "Jamie Rivera - +1 410-555-0142"
        );
        assert_eq!(
            thread_basename(&person(2, None, "+1 410-555-0184")),
            "+1 410-555-0184"
        );
        assert_eq!(
            thread_basename(&person(3, Some("Jamie Rivera"), "jamie@example.com")),
            "Jamie Rivera - jamie@example.com"
        );
    }

    #[test]
    fn collisions_are_stable_case_insensitive_and_reserved() {
        let mut threads = BTreeMap::from([
            (1, person(1, None, "JAMIE")),
            (2, person(2, None, "jamie")),
            (3, person(3, None, "orphaned")),
            (4, person(4, None, "JAMIE [thread-1]")),
        ]);
        assign_filenames(&mut threads, 100).unwrap();
        assert_eq!(threads[&1].filename, "JAMIE [thread-1-1].txt");
        assert_eq!(threads[&2].filename, "jamie [thread-2].txt");
        assert_eq!(threads[&3].filename, "orphaned [thread-3].txt");
        assert_eq!(threads[&4].filename, "JAMIE [thread-1].txt");
    }

    #[test]
    fn truncation_cannot_merge_unicode_names() {
        let mut threads = BTreeMap::from([
            (1, person(1, None, &format!("{}A", "🌍".repeat(80)))),
            (2, person(2, None, &format!("{}B", "🌍".repeat(80)))),
        ]);
        assign_filenames(&mut threads, 70).unwrap();
        assert!(threads.values().all(|thread| thread.filename.len() <= 70));
        assert!(threads[&1].filename.ends_with(" [thread-1].txt"));
        assert!(threads[&2].filename.ends_with(" [thread-2].txt"));
    }

    #[test]
    fn windows_devices_and_invalid_characters_are_safe() {
        for name in ["CON", "con.txt", "LPT1", "COM¹", "aux.", "NUL "] {
            assert!(sanitize_thread_basename(name).starts_with('_'));
        }
        assert_eq!(
            sanitize_thread_basename("A/B\\C:D*E?F\"G<H>I|J\n"),
            "A_B_C_D_E_F_G_H_I_J_"
        );
        assert_eq!(sanitize_thread_basename("..."), "Thread");
    }

    #[test]
    fn group_header_lists_every_address_without_truncation() {
        let mut thread = person(9, Some("Jamie Rivera"), "jamie@example.com");
        thread.title = Some("Sunday Plans".into());
        thread.is_group = true;
        thread.participants.push(
            person(10, Some("Jamie Rivera"), "+14105550142")
                .participants
                .remove(0),
        );
        assert_eq!(thread_basename(&thread), "Group - Sunday Plans");
        assert!(
            thread
                .header()
                .contains("- Jamie Rivera - jamie@example.com\n- Jamie Rivera - +14105550142")
        );
    }

    #[test]
    fn explicit_links_merge_but_equal_participants_do_not() {
        let chat = |id| Chat {
            rowid: id,
            chat_identifier: "+14105550142".into(),
            service_name: Some("iMessage".into()),
            display_name: None,
            is_filtered: None,
            is_blackholed: None,
            is_pending_review: None,
        };
        let chats = HashMap::from([(7, chat(7)), (9, chat(9)), (11, chat(11)), (12, chat(12))]);
        let mapping = explicit_thread_ids(&chats, &HashMap::from([(9, 10), (11, 10)]));
        assert_eq!(mapping[&7], 7);
        assert_eq!(mapping[&9], 9);
        assert_eq!(mapping[&11], 9);
        assert_eq!(mapping[&12], 12);
    }
}
