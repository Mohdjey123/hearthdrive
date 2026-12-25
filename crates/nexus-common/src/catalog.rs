//! Error codes (`HD-2001`) and the catalog of what each one says, means and
//! what to do about it: `errors.json`, which the app and
//! `docs/error-codes.md` use too.
//!
//! A code travels in the error's text, at its end: `Main is offline
//! (HD-2001)`. So it is there wherever the text goes: in logs, in the saved
//! error of a copy or sync, and from one paired device to another, whatever
//! version each runs. Errors made without a code get the general one of
//! their kind (`HD-9xxx`) when the API answers with them.
//!
//! A code never changes its meaning and is never used again for another
//! error; people look them up.

use crate::NexusError;
use serde::Deserialize;
use std::fmt::Display;
use std::sync::OnceLock;

static CATALOG: &str = include_str!("../errors.json");

/// What each action in the activity log is called (`file.moved` is
/// "Moved"): `actions.json`, which the app uses too.
pub fn actions() -> &'static std::collections::BTreeMap<String, String> {
    static ACTIONS: OnceLock<std::collections::BTreeMap<String, String>> = OnceLock::new();
    ACTIONS.get_or_init(|| serde_json::from_str(include_str!("../actions.json")).expect("actions.json is valid (a test checks it)"))
}

#[derive(Debug, Deserialize)]
pub struct Entry {
    /// `HD-2001`
    pub code: String,
    /// The [`Code`] it belongs to.
    pub name: String,
    /// The kind of error ([`NexusError::code`]), which decides the HTTP status.
    pub kind: String,
    /// What the person sees; `{name}` parts are filled in.
    pub message: String,
    pub meaning: String,
    pub fix: String,
    /// The code for every error of its kind that has none of its own.
    #[serde(default)]
    pub general: bool,
}

/// Every entry, in order.
pub fn entries() -> &'static [Entry] {
    static ENTRIES: OnceLock<Vec<Entry>> = OnceLock::new();
    ENTRIES.get_or_init(|| serde_json::from_str(CATALOG).expect("errors.json is valid (a test checks it)"))
}

macro_rules! codes {
    ($($name:ident),* $(,)?) => {
        /// An error with a code of its own. The names are those in `errors.json`.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Code { $($name),* }

        impl Code {
            pub const ALL: &'static [Code] = &[$(Code::$name),*];

            fn name(self) -> &'static str {
                match self { $(Code::$name => stringify!($name)),* }
            }
        }
    };
}

codes! {
    // People, signing in and permissions
    WrongPassword, WrongCode, AccountLocked, RoleTooLow, NotForDevices, OnlyOnDevice, LastOwner, NameTaken,
    PasswordTooShort, AlreadySetUp, SignInWrong, TwoStepRequired,
    // Files and storage
    StorageOffline, StorageReadOnly, NotEnoughSpace, NoRoomToExtract, AlreadyExists, ExistsInDestination,
    MovedMeanwhile, FolderIntoItself, StorageOverlaps, SystemLocation, OwnDataFolder, ReservedFolder, StillIndexing,
    WaitingForIndex, ScanRunning, FfmpegMissing, WrongFolderPassword, ArchiveType, EncryptedFileDamaged,
    // Devices and pairing
    DeviceUnreachable, DeviceNoAnswer, DeviceBroke, DeviceImpostor, DeviceBlocked, BlockedHere, PairingCodeBad,
    PairingCodeSpent, PairingLinkExpired, PairingWrongComputer, PairingKeyMismatch, PairingNoProof,
    PairingUnreachable, RemoteAccessOff, NotForOtherDevices, PairingLinkBad, PairingLinkNewer,
    // Transfers, sync and backup
    CopyDiffers, UploadTooLarge, UploadLost, AccountGone, PhotosNotAllowed, BackupKeyGone, RecoveryKeyWrong,
    RecoveryKeyNeeded, RecoveryKeyTypo,
    // Sharing and the internet
    GithubUnreachable, SendTooLarge, SendNeedsAccount, SendFailed, PrivateAddress,
    // Terminal and plugins
    TerminalOwnerOnly, TerminalOff, TerminalEnded, TooManyTerminals, TermuxUnreachable, TermuxKeyChanged,
    TermuxRefused, PluginOwnerOnly,
    // The app and updates
    ServiceUnreachable, ServiceMissing, ServiceSlow, ServiceNotStarted, OtherCopyRunning, UpdateTampered,
    StartupTurnedOff,
}

impl Code {
    pub fn entry(self) -> &'static Entry {
        entries().iter().find(|e| e.name == self.name()).expect("every Code is in errors.json (a test checks it)")
    }

    /// The message with its parts filled in, and the code at the end.
    pub fn text(self, parts: &[(&str, &dyn Display)]) -> String {
        let entry = self.entry();
        format!("{} ({})", fill(&entry.message, parts), entry.code)
    }

    /// The error itself, of the kind the catalog says.
    pub fn error(self) -> NexusError {
        self.with(&[])
    }

    /// Like [`Code::error`], for messages with parts to fill in.
    pub fn with(self, parts: &[(&str, &dyn Display)]) -> NexusError {
        self.wrap(self.text(parts))
    }

    /// The same error in words that fit the place better than the catalog's.
    pub fn says(self, text: impl Display) -> NexusError {
        self.wrap(format!("{text} ({})", self.entry().code))
    }

    fn wrap(self, text: String) -> NexusError {
        match self.entry().kind.as_str() {
            "invalid_input" => NexusError::InvalidInput(text),
            "path_rejected" => NexusError::PathRejected(text),
            "conflict" => NexusError::Conflict(text),
            "permission_denied" => NexusError::PermissionDenied(text),
            "unavailable" => NexusError::Unavailable(text),
            "insufficient_storage" => NexusError::InsufficientStorage(text),
            "peer_unreachable" => NexusError::PeerUnreachable(text),
            _ => NexusError::Internal(text),
        }
    }
}

/// Fills in `{name}` parts in one pass, so a part's own text is never taken
/// for another part.
fn fill(message: &str, parts: &[(&str, &dyn Display)]) -> String {
    let mut out = String::with_capacity(message.len() + 32);
    let mut rest = message;
    while let Some((before, after)) = rest.split_once('{') {
        out.push_str(before);
        let Some((name, tail)) = after.split_once('}') else {
            out.push('{');
            rest = after;
            continue;
        };
        match parts.iter().find(|(n, _)| *n == name) {
            Some((_, value)) => out.push_str(&value.to_string()),
            None => {
                debug_assert!(false, "the message part {{{name}}} was not given");
                out.push('?');
            }
        }
        rest = tail;
    }
    out.push_str(rest);
    out
}

/// The last code in an error's text, if there is one. The catalog of a newer
/// device may have codes this one does not know; they count too.
pub fn code_in(text: &str) -> Option<&str> {
    text.rmatch_indices("(HD-").find_map(|(at, _)| {
        let code = text.get(at + 1..at + 8)?;
        (code[3..].bytes().all(|b| b.is_ascii_digit()) && text.as_bytes().get(at + 8) == Some(&b')')).then_some(code)
    })
}

/// An error's text without the code at its end, to put inside another error.
pub fn without_code(text: &str) -> &str {
    match code_in(text) {
        Some(code) => text.strip_suffix(')').and_then(|t| t.strip_suffix(code)).and_then(|t| t.strip_suffix(" (")).unwrap_or(text),
        None => text,
    }
}

/// The general code of a kind of error ([`NexusError::code`]).
pub fn general(kind: &str) -> &'static str {
    let find = |kind: &str| entries().iter().find(|e| e.general && e.kind == kind).map(|e| e.code.as_str());
    find(kind).or_else(|| find("internal_error")).unwrap_or("HD-9013")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_catalog_and_the_codes_match() {
        let mut seen = std::collections::HashSet::new();
        for e in entries() {
            assert!(seen.insert(&e.code), "{} is used twice", e.code);
            assert_eq!(code_in(&format!("({})", e.code)), Some(e.code.as_str()), "{} has the wrong form", e.code);
            assert_eq!(e.general, e.code.starts_with("HD-9"), "{}", e.code);
            assert!(e.general || Code::ALL.iter().any(|c| c.name() == e.name), "{} has no Code", e.name);
            for text in [&e.message, &e.meaning, &e.fix] {
                assert!(!text.trim().is_empty(), "{} is incomplete", e.code);
            }
        }
        for code in Code::ALL {
            let entry = code.entry();
            let parts: Vec<&str> = entry.message.split('{').skip(1).filter_map(|p| p.split('}').next()).collect();
            let parts: Vec<(&str, &dyn Display)> = parts.iter().map(|p| (*p, &"x" as &dyn Display)).collect();
            assert_eq!(code.with(&parts).code(), entry.kind, "{} has a kind no error has", entry.code);
        }
    }

    #[test]
    fn every_kind_of_error_has_a_general_code() {
        let io = || std::io::Error::other("x");
        for e in [
            NexusError::NotFound("x".into()),
            NexusError::InvalidInput("x".into()),
            NexusError::PathRejected("x".into()),
            NexusError::Conflict("x".into()),
            NexusError::PermissionDenied("x".into()),
            NexusError::Unauthorized,
            NexusError::Unavailable("x".into()),
            NexusError::InsufficientStorage("x".into()),
            NexusError::RateLimited,
            NexusError::PeerUnreachable("x".into()),
            NexusError::Database("x".into()),
            NexusError::Io(io()),
            NexusError::Internal("x".into()),
        ] {
            assert!(entries().iter().any(|g| g.general && g.kind == e.code()), "{}", e.code());
            assert_eq!(e.id(), general(e.code()));
        }
    }

    #[test]
    fn codes_travel_in_the_text() {
        let e = Code::StorageOffline.with(&[("storage", &"{why}")]);
        assert!(matches!(e, NexusError::Unavailable(_)));
        assert_eq!(e.to_string(), "{why} is offline (HD-2001)");
        assert_eq!(e.id(), "HD-2001");
        // Still found after another device or a job put it in its own words.
        assert_eq!(NexusError::PeerUnreachable(format!("Laptop: {e}")).id(), "HD-2001");
        assert_eq!(NexusError::Conflict("a (HD-12) b (HD-20011) é(HD-é".into()).id(), "HD-9004");
        assert_eq!(without_code(&e.to_string()), "{why} is offline");
        assert_eq!(without_code("(HD-2001) is offline"), "(HD-2001) is offline");
        assert_eq!(Code::WrongCode.says("No").to_string(), "No (HD-1002)");
    }

    #[test]
    fn every_action_has_a_name() {
        assert_eq!(actions()["file.moved"], "Moved");
        assert!(actions().values().all(|n| !n.trim().is_empty()));
    }

    /// `docs/error-codes.md` is made from the catalog. After changing it:
    /// `UPDATE_ERROR_DOCS=1 cargo test -p nexus-common`
    #[test]
    fn the_documentation_is_up_to_date() {
        let mut doc = String::from(
            "# Error codes\n\nMost errors in the HearthDrive app end with a code such as `HD-2001`. Click it to see what it\nmeans, or look it up here or in Settings › About › Error codes.\n\nMade from `crates/nexus-common/errors.json`; change it there.\n",
        );
        let sections = [
            ("1", "People, signing in and permissions"),
            ("2", "Files and storage"),
            ("3", "Devices and pairing"),
            ("4", "Transfers, sync and backup"),
            ("5", "Sharing and the internet"),
            ("6", "Terminal and plugins"),
            ("7", "The app and updates"),
            ("9", "General"),
        ];
        for (digit, title) in sections {
            doc.push_str(&format!("\n## {title}\n\n| Code | Message | What it means | What to do |\n| --- | --- | --- | --- |\n"));
            for e in entries().iter().filter(|e| e.code[3..].starts_with(digit)) {
                let cell = |t: &str| t.replace('|', "\\|").replace('<', "&lt;");
                doc.push_str(&format!("| `{}` | {} | {} | {} |\n", e.code, cell(&e.message), cell(&e.meaning), cell(&e.fix)));
            }
        }
        assert_eq!(doc.matches("| `HD-").count(), entries().len(), "a code is outside every section");
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/error-codes.md");
        if std::env::var_os("UPDATE_ERROR_DOCS").is_some() {
            std::fs::write(path, &doc).unwrap();
        }
        let saved = std::fs::read_to_string(path).unwrap_or_default().replace("\r\n", "\n");
        assert!(saved == doc, "docs/error-codes.md is out of date: run UPDATE_ERROR_DOCS=1 cargo test -p nexus-common");
    }
}
