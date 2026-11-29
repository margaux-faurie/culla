//! The session store: one SQLite database per source (ADR 0009, design/file-engine.md §2.2,
//! §2.3), holding the source, its sessions, groups and members, the decision event log, the
//! plans and the apply journal.
//!
//! - [`SessionsDir`] is the folder of session databases, injected (the app passes
//!   `%LOCALAPPDATA%\Culla\sessions`; tests pass a temporary folder). It names each database
//!   after its source's key and opens it ([`SessionsDir::open`]), and takes the source lock
//!   ([`SessionsDir::lock`], [`SourceLock`]).
//! - Opening fails closed: a file that is not a Culla database, is newer than this build, fails
//!   `integrity_check` or `foreign_key_check`, belongs to another source, or whose settings do
//!   not take is refused and left as it is, never recreated ([`DbError`]).
//! - Settings asserted on every open: `journal_mode=WAL`, `synchronous=FULL`,
//!   `foreign_keys=ON`, `mmap_size=0`, `trusted_schema=OFF`, a busy timeout of
//!   [`BUSY_TIMEOUT`]. The schema is versioned by `user_version` and the `schema_migration`
//!   table, which must agree.
//! - Every decision event and every journal append is its own `BEGIN IMMEDIATE` transaction,
//!   committed (and so durable, with `synchronous=FULL`) before the call returns. Writers from
//!   two connections are serialized by SQLite within the busy timeout.
//! - [`PlanStore`] is the core's [`culla_core::journal::Store`] for one plan; it needs the
//!   source lock, as every plan status change does (§2.2).
//!
//! Nothing here removes a file: SQLite manages its own `-wal` and `-shm` files.

mod key;
mod lock;
mod plans;
mod schema;

use std::collections::BTreeSet;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use culla_core::decisions::{
    BadEvent, Cause, Decisions, Event, EventBody, GroupId, NewEvent, Refused, Seq, Verdict, fold,
};
use culla_core::grouping::SidecarKind;
use culla_core::journal::{self, JournalError, Kind, OpState, RunError};
use culla_core::plan::{KeepMode, MemberId};
use culla_core::volume::{Source, SourceKey, VolumeId, VolumeRecord};
use rusqlite::config::DbConfig;
use rusqlite::{Connection, ErrorCode, OpenFlags, OptionalExtension, params};

pub use key::file_key;
pub use lock::{LockError, SourceLock};
pub use plans::{Outcome, PlanHeader, PlanId, PlanInfo, PlanStatus, PlanStore};

/// How long a statement waits for another connection's write lock before failing busy.
pub const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// A session's id (`session.id`).
pub type SessionId = i64;

/// A scan's id (`scan.id`).
pub type ScanId = i64;

/// Why the store refused or failed.
#[derive(Debug)]
#[non_exhaustive]
pub enum DbError {
    /// The sessions folder could not be created.
    Io(io::Error),
    /// The file is an SQLite database but not a Culla session database (another
    /// `application_id`). Left as it is.
    NotCulla,
    /// Written by a newer Culla (its schema version is above this build's). Left as it is.
    TooNew {
        /// The file's version.
        found: i64,
        /// The newest version this build knows.
        supported: i64,
    },
    /// The file is damaged: SQLite cannot read it, `integrity_check` or `foreign_key_check`
    /// failed, or a stored value breaks a rule the code relies on. Left as it is, never
    /// recreated.
    Corrupt(String),
    /// The database at this source's key holds another source.
    OtherSource,
    /// The volume record given is not the source's volume.
    WrongVolume,
    /// Another connection held the write lock past [`BUSY_TIMEOUT`].
    Busy,
    /// A setting did not take (named).
    Setting(&'static str),
    /// The stored decision log breaks a precondition at this event (file-engine §5.1): nothing
    /// more is appended to it.
    CorruptLog(BadEvent),
    /// No such session.
    UnknownSession(SessionId),
    /// No such group in the session.
    UnknownGroup(GroupId),
    /// No such member in the group.
    UnknownMember(MemberId),
    /// No such plan.
    UnknownPlan(PlanId),
    /// No such operation in the plan.
    UnknownOp(journal::OpId),
    /// The session has an open plan: finish or cancel it first (§6.1).
    PlanOpen,
    /// The plan's session is archived: its plans cannot be confirmed.
    SessionArchived,
    /// A newer draft of the session exists: only the newest draft can be confirmed.
    NotNewestDraft,
    /// The decision log moved on since the plan was built (INV-04): build it again.
    StaleDecisions {
        /// The last event the plan was built from.
        plan: Seq,
        /// The last event of the session's log (0 for none).
        log: Seq,
    },
    /// The lock given is not this source's.
    WrongLock,
    /// The plan's status does not allow this change.
    PlanStatus {
        /// The plan.
        plan: PlanId,
        /// Its status.
        status: PlanStatus,
    },
    /// The journal refused the plan or an entry.
    Journal(JournalError),
    /// Closing the plan failed in the core.
    Run(RunError),
    /// Any other SQLite error.
    Sqlite(rusqlite::Error),
}

impl fmt::Display for DbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "the sessions folder could not be created: {e}"),
            Self::NotCulla => f.write_str("the file is not a Culla session database"),
            Self::TooNew { found, supported } => write!(
                f,
                "the session database has version {found}; this Culla reads up to {supported}"
            ),
            Self::Corrupt(d) => write!(f, "the session database is damaged: {d}"),
            Self::OtherSource => f.write_str("the session database belongs to another folder"),
            Self::WrongVolume => f.write_str("the volume is not the source's volume"),
            Self::Busy => f.write_str("the session database is busy"),
            Self::Setting(s) => write!(f, "the session database refused the setting {s}"),
            Self::CorruptLog(e) => write!(f, "the decision log is damaged at {e}"),
            Self::UnknownSession(id) => write!(f, "no session {id}"),
            Self::UnknownGroup(id) => write!(f, "no group {id} in the session"),
            Self::UnknownMember(id) => write!(f, "no member {id} in the group"),
            Self::UnknownPlan(id) => write!(f, "no plan {id}"),
            Self::UnknownOp(id) => write!(f, "no operation {id} in the plan"),
            Self::PlanOpen => f.write_str("the session has an open plan"),
            Self::SessionArchived => f.write_str("the plan's session is archived"),
            Self::NotNewestDraft => f.write_str("a newer plan of the session exists"),
            Self::StaleDecisions { plan, log } => write!(
                f,
                "the plan was built from decisions up to {plan}, the log is at {log}"
            ),
            Self::WrongLock => f.write_str("the lock is for another source"),
            Self::PlanStatus { plan, status } => {
                write!(f, "plan {plan} is {}", status.as_str())
            }
            Self::Journal(e) => write!(f, "the journal refused: {e}"),
            Self::Run(e) => write!(f, "{e}"),
            Self::Sqlite(e) => write!(f, "SQLite: {e}"),
        }
    }
}

impl std::error::Error for DbError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            Self::Sqlite(e) => Some(e),
            _ => None,
        }
    }
}

impl From<rusqlite::Error> for DbError {
    fn from(e: rusqlite::Error) -> Self {
        match e.sqlite_error_code() {
            Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt) => {
                Self::Corrupt(e.to_string())
            }
            Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => Self::Busy,
            _ => Self::Sqlite(e),
        }
    }
}

/// A stored value the code cannot read: the file is damaged or was written by something else.
fn corrupt(what: impl fmt::Display) -> DbError {
    DbError::Corrupt(what.to_string())
}

/// Now, Unix milliseconds (UTC).
fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

/// Runs `f` in a `BEGIN IMMEDIATE` transaction: committed when `f` returns `Ok`, rolled back
/// when it returns `Err`, panics, or the commit fails.
fn with_tx<T, E: From<rusqlite::Error>>(
    conn: &Connection,
    f: impl FnOnce(&Connection) -> Result<T, E>,
) -> Result<T, E> {
    in_tx(conn, "BEGIN IMMEDIATE", f)
}

/// Runs `f` in one read transaction (`BEGIN DEFERRED`): every read sees the same snapshot.
fn with_read<T, E: From<rusqlite::Error>>(
    conn: &Connection,
    f: impl FnOnce(&Connection) -> Result<T, E>,
) -> Result<T, E> {
    in_tx(conn, "BEGIN DEFERRED", f)
}

fn in_tx<T, E: From<rusqlite::Error>>(
    conn: &Connection,
    begin: &str,
    f: impl FnOnce(&Connection) -> Result<T, E>,
) -> Result<T, E> {
    struct Guard<'c> {
        conn: &'c Connection,
        open: bool,
    }
    impl Drop for Guard<'_> {
        fn drop(&mut self) {
            if self.open {
                let _ = self.conn.execute_batch("ROLLBACK");
            }
        }
    }
    conn.execute_batch(begin)?;
    let mut g = Guard { conn, open: true };
    let v = f(conn)?;
    conn.execute_batch("COMMIT")?;
    g.open = false;
    Ok(v)
}

fn join(components: &[String]) -> String {
    components.join("\\")
}

fn split(path: &str) -> Vec<String> {
    if path.is_empty() {
        Vec::new()
    } else {
        path.split('\\').map(str::to_owned).collect()
    }
}

/// A stored relative path, every component checked as a Windows name
/// (`culla_core::names::validate_component`, design/file-engine.md §3.4): a stored path is
/// never trusted to stay under its root (threat model T1, T14). `''` is the root itself, allowed
/// only when `may_be_root`.
fn split_checked(path: &str, may_be_root: bool) -> Result<Vec<String>, DbError> {
    let parts = split(path);
    if parts.is_empty() && !may_be_root {
        return Err(corrupt("an empty stored path"));
    }
    for c in &parts {
        culla_core::names::validate_component(c)
            .map_err(|e| corrupt(format!("a stored path component is not a valid name: {e}")))?;
    }
    Ok(parts)
}

fn to_i64(v: u64) -> Result<i64, DbError> {
    i64::try_from(v).map_err(|_| corrupt(format!("{v} does not fit a database integer")))
}

/// The folder of session databases: `%LOCALAPPDATA%\Culla\sessions` in the app, always on the
/// internal disk, never on the card (§2.2). Injected, never looked up here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionsDir {
    root: PathBuf,
}

impl SessionsDir {
    /// The folder at `root` (created on the first [`SessionsDir::open`]).
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// The folder.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// `<root>\<key>.sqlite` for the source with `key` ([`file_key`]).
    pub fn database_path(&self, key: &SourceKey) -> PathBuf {
        self.root.join(format!("{}.sqlite", file_key(key)))
    }

    /// `<root>\<key>.lock` for the source with `key`.
    pub fn lock_path(&self, key: &SourceKey) -> PathBuf {
        self.root.join(format!("{}.lock", file_key(key)))
    }

    /// Opens the database of `source`, creating the folder and the database if missing, and
    /// records what was last seen of its volume (`volume`, the source's volume).
    ///
    /// # Errors
    ///
    /// [`DbError::WrongVolume`] when `volume` is another volume; [`DbError::Io`] when the
    /// folder cannot be created; otherwise as [`SessionDb::open_at`].
    pub fn open(&self, source: &Source, volume: &VolumeRecord) -> Result<SessionDb, DbError> {
        if volume.id != source.volume() {
            return Err(DbError::WrongVolume);
        }
        std::fs::create_dir_all(&self.root).map_err(DbError::Io)?;
        SessionDb::open_at(&self.database_path(&source.key()), source, volume)
    }

    /// Takes the source lock without waiting (§2.2), creating the folder if missing.
    ///
    /// # Errors
    ///
    /// [`LockError::Busy`] when another holder has it.
    pub fn lock(&self, key: &SourceKey) -> Result<SourceLock, LockError> {
        std::fs::create_dir_all(&self.root).map_err(LockError::Io)?;
        SourceLock::acquire(self.lock_path(key), key.clone())
    }
}

/// An open session database (one connection).
#[derive(Debug)]
pub struct SessionDb {
    conn: Connection,
    key: SourceKey,
}

/// A session's stored options (`session` row).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionOptions {
    /// Include subfolders.
    pub include_subfolders: bool,
    /// "RAW follows JPEG".
    pub raw_follows: bool,
    /// Move or copy for kept groups.
    pub keep_mode: KeepMode,
    /// The destination: its volume and the folder from the volume root.
    pub dest: Option<(VolumeRecord, Vec<String>)>,
}

/// A stored session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionInfo {
    /// Its id.
    pub id: SessionId,
    /// Active (at most one) or archived by "Start fresh".
    pub active: bool,
    /// When it was created, Unix milliseconds.
    pub created_at: i64,
    /// Include subfolders.
    pub include_subfolders: bool,
    /// "RAW follows JPEG".
    pub raw_follows: bool,
    /// Move or copy.
    pub keep_mode: KeepMode,
    /// The destination's volume and folder.
    pub dest: Option<(VolumeId, Vec<String>)>,
    /// The display order is frozen (the user started swiping).
    pub order_frozen: bool,
}

/// A group to store (`photo_group` row).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewGroup {
    /// The folder from the source root.
    pub folder: Vec<String>,
    /// The stem.
    pub stem: String,
    /// Ambiguous (§3.3).
    pub ambiguous: bool,
    /// Capture time, ms (ADR 0028).
    pub capture_time: Option<i64>,
    /// Display order.
    pub display_ord: Option<i64>,
}

/// What a member is (`member.kind`, `role`, `sidecar_kind`, `describes_id`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemberKind {
    /// The JPEG of a group.
    PrimaryJpeg,
    /// The NEF of a lone NEF.
    PrimaryNef,
    /// The NEF next to a JPEG.
    RawNef,
    /// A sidecar; `describes` is the member it describes (file sidecars and `.nksc`) or `None`
    /// (bare `X.xmp`, `X.pp3`).
    Sidecar {
        /// Its kind.
        kind: SidecarKind,
        /// The member it describes.
        describes: Option<MemberId>,
    },
}

/// A member to store (`member` row).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewMember {
    /// What it is.
    pub kind: MemberKind,
    /// Its path from the source root (folder and file name).
    pub rel: Vec<String>,
    /// Size in bytes.
    pub size: u64,
    /// Modification time.
    pub mtime_ns: Option<i64>,
    /// Present on disk at the scan.
    pub present: bool,
}

/// What [`SessionDb::record`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Recorded {
    /// The event was appended and committed; `decisions` is the fold with it.
    Appended {
        /// The stored event, with its `seq` and `ts`.
        event: Event,
        /// The fold of the log with the event.
        decisions: Box<Decisions>,
    },
    /// The command refused: nothing was appended (INV-17).
    Refused(Refused),
}

impl SessionDb {
    /// Opens the database at `path` for `source`, creating it when the file does not exist.
    ///
    /// An existing file is checked through a read-only connection before anything is written
    /// to it: it must be a Culla database (or an empty one a crashed first open left), not
    /// newer than this build, and pass `integrity_check` and `foreign_key_check`. Only then is
    /// it opened for writing, the settings applied and checked, the schema migrated in one
    /// transaction, the whole schema compared with this build's, and the stored source
    /// compared. Every connection is defensive (`SQLITE_DBCONFIG_DEFENSIVE`), does not trust
    /// the schema (`trusted_schema=OFF`) and maps no memory (`mmap_size=0`), set before its
    /// first read.
    ///
    /// # Errors
    ///
    /// [`DbError::Corrupt`], [`DbError::NotCulla`], [`DbError::TooNew`],
    /// [`DbError::OtherSource`], [`DbError::Setting`], [`DbError::Busy`]; the file is then left
    /// as it was.
    pub fn open_at(path: &Path, source: &Source, volume: &VolumeRecord) -> Result<Self, DbError> {
        if volume.id != source.volume() {
            return Err(DbError::WrongVolume);
        }
        let exists = path.try_exists().map_err(DbError::Io)?;
        if exists && empty_with_wal(path)? {
            return Err(DbError::Corrupt(
                "an empty database file with a leftover -wal".to_owned(),
            ));
        }
        if exists {
            // Checked through a read-only connection first: nothing is written to the file
            // (its main file or its -wal) before it passed.
            let ro = Connection::open_with_flags(
                path,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )?;
            harden(&ro)?;
            check_existing(&ro)?;
        }
        let mut flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        if !exists {
            flags |= OpenFlags::SQLITE_OPEN_CREATE;
        }
        let conn = Connection::open_with_flags(path, flags)?;
        harden(&conn)?;
        if !exists {
            check_existing(&conn)?;
        }
        apply_settings(&conn)?;
        migrate(&conn)?;
        check_schema(&conn)?;
        let key = source.key();
        bind_source(&conn, source, volume)?;
        Ok(Self { conn, key })
    }

    /// The source key this database is for.
    pub fn key(&self) -> &SourceKey {
        &self.key
    }

    /// The schema version (`user_version`).
    ///
    /// # Errors
    ///
    /// An SQLite error.
    pub fn schema_version(&self) -> Result<i64, DbError> {
        Ok(self
            .conn
            .pragma_query_value(None, "user_version", |r| r.get(0))?)
    }

    /// Records what was last seen of a volume (the `volume` row, by serial) and returns its row
    /// id.
    ///
    /// # Errors
    ///
    /// An SQLite error.
    pub fn observe_volume(&self, volume: &VolumeRecord) -> Result<i64, DbError> {
        with_tx(&self.conn, |c| upsert_volume(c, volume))
    }

    /// The active session, if any.
    ///
    /// # Errors
    ///
    /// An SQLite error, or a stored value this build cannot read.
    pub fn active_session(&self) -> Result<Option<SessionInfo>, DbError> {
        let id: Option<SessionId> = self
            .conn
            .query_row("SELECT id FROM session WHERE status = 'active'", [], |r| {
                r.get(0)
            })
            .optional()?;
        id.map(|id| self.session(id)).transpose()
    }

    /// A stored session.
    ///
    /// # Errors
    ///
    /// [`DbError::UnknownSession`]; an SQLite error.
    pub fn session(&self, id: SessionId) -> Result<SessionInfo, DbError> {
        let row = self
            .conn
            .query_row(
                "SELECT s.status, s.created_at, s.include_subfolders, s.raw_follows, s.keep_mode,
                        v.serial, s.dest_rel_path, s.order_frozen
                 FROM session s LEFT JOIN volume v ON v.id = s.dest_volume_id
                 WHERE s.id = ?1",
                [id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, bool>(2)?,
                        r.get::<_, bool>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, Option<i64>>(5)?,
                        r.get::<_, Option<String>>(6)?,
                        r.get::<_, bool>(7)?,
                    ))
                },
            )
            .optional()?
            .ok_or(DbError::UnknownSession(id))?;
        let (status, created_at, include_subfolders, raw_follows, keep, serial, dest, frozen) = row;
        let dest = match (serial, dest) {
            (Some(s), Some(p)) => Some((
                VolumeId::new(u32::try_from(s).map_err(corrupt)?),
                split_checked(&p, true)?,
            )),
            (None, None) => None,
            _ => return Err(corrupt("a session destination without its volume")),
        };
        Ok(SessionInfo {
            id,
            active: match status.as_str() {
                "active" => true,
                "archived" => false,
                s => return Err(corrupt(format!("session status {s}"))),
            },
            created_at,
            include_subfolders,
            raw_follows,
            keep_mode: keep_mode_from(&keep)?,
            dest,
            order_frozen: frozen,
        })
    }

    /// Starts a session with `options`: "Start fresh" archives the active one first, in the
    /// same transaction (its events and journal stay). Refused while the active session has an
    /// open plan (§6.1, step 3).
    ///
    /// # Errors
    ///
    /// [`DbError::PlanOpen`]; an SQLite error.
    pub fn start_session(&self, options: &SessionOptions) -> Result<SessionInfo, DbError> {
        let id = with_tx(&self.conn, |c| {
            let open: bool = c.query_row(
                "SELECT EXISTS (SELECT 1 FROM plan p JOIN session s ON s.id = p.session_id
                   WHERE s.status = 'active' AND p.status IN
                   ('confirmed','applying','paused','interrupted','stopping'))",
                [],
                |r| r.get(0),
            )?;
            if open {
                return Err(DbError::PlanOpen);
            }
            // A draft of the session being archived must never be confirmed later.
            c.execute(
                "UPDATE plan SET status = 'superseded' WHERE status = 'draft' AND session_id IN
                   (SELECT id FROM session WHERE status = 'active')",
                [],
            )?;
            c.execute(
                "UPDATE session SET status = 'archived' WHERE status = 'active'",
                [],
            )?;
            let (dest_volume, dest_rel) = match &options.dest {
                Some((v, rel)) => (Some(upsert_volume(c, v)?), Some(join(rel))),
                None => (None, None),
            };
            let id: SessionId = c.query_row(
                "INSERT INTO session (status, created_at, include_subfolders, raw_follows,
                   keep_mode, dest_volume_id, dest_rel_path)
                 VALUES ('active', ?1, ?2, ?3, ?4, ?5, ?6) RETURNING id",
                params![
                    now_ms(),
                    options.include_subfolders,
                    options.raw_follows,
                    keep_mode_str(options.keep_mode),
                    dest_volume,
                    dest_rel
                ],
                |r| r.get(0),
            )?;
            Ok(id)
        })?;
        self.session(id)
    }

    /// Starts a scan of `session` and returns its id.
    ///
    /// # Errors
    ///
    /// [`DbError::UnknownSession`]; an SQLite error.
    pub fn begin_scan(&self, session: SessionId) -> Result<ScanId, DbError> {
        with_tx(&self.conn, |c| {
            session_exists(c, session)?;
            Ok(c.query_row(
                "INSERT INTO scan (session_id, started_at) VALUES (?1, ?2) RETURNING id",
                params![session, now_ms()],
                |r| r.get(0),
            )?)
        })
    }

    /// Adds a group first seen by `scan` to `session`.
    ///
    /// # Errors
    ///
    /// An SQLite error (a constraint: the same folder and stem twice, an unknown scan).
    pub fn add_group(
        &self,
        session: SessionId,
        scan: ScanId,
        group: &NewGroup,
    ) -> Result<GroupId, DbError> {
        let folder_key = group
            .folder
            .iter()
            .map(|c| culla_core::names::fold(c))
            .collect::<Vec<_>>()
            .join("\\");
        let status = if group.ambiguous { "ambiguous" } else { "ok" };
        with_tx(&self.conn, |c| {
            session_exists(c, session)?;
            Ok(c.query_row(
                "INSERT INTO photo_group (session_id, folder_rel, folder_key, stem, stem_key,
                   status, capture_time, display_ord, first_seen_scan)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) RETURNING id",
                params![
                    session,
                    join(&group.folder),
                    folder_key,
                    group.stem,
                    culla_core::names::fold(&group.stem),
                    status,
                    group.capture_time,
                    group.display_ord,
                    scan
                ],
                |r| r.get(0),
            )?)
        })
    }

    /// Adds a member to `group`, last seen by `scan`.
    ///
    /// # Errors
    ///
    /// [`DbError::UnknownMember`] when a sidecar describes a member of another group; an
    /// SQLite error (a constraint).
    pub fn add_member(
        &self,
        group: GroupId,
        scan: ScanId,
        member: &NewMember,
    ) -> Result<MemberId, DbError> {
        let (kind, role, sidecar, describes) = match member.kind {
            MemberKind::PrimaryJpeg => ("jpeg", "primary", None, None),
            MemberKind::PrimaryNef => ("nef", "primary", None, None),
            MemberKind::RawNef => ("nef", "raw", None, None),
            MemberKind::Sidecar { kind, describes } => {
                ("sidecar", "sidecar", Some(kind.as_str()), describes)
            }
        };
        let rel_key = member
            .rel
            .iter()
            .map(|c| culla_core::names::fold(c))
            .collect::<Vec<_>>()
            .join("\\");
        let name = member.rel.last().cloned().unwrap_or_default();
        let size = to_i64(member.size)?;
        with_tx(&self.conn, |c| {
            if let Some(d) = describes {
                let same: bool = c.query_row(
                    "SELECT EXISTS (SELECT 1 FROM member WHERE id = ?1 AND group_id = ?2)",
                    params![d, group],
                    |r| r.get(0),
                )?;
                if !same {
                    return Err(DbError::UnknownMember(d));
                }
            }
            Ok(c.query_row(
                "INSERT INTO member (group_id, kind, role, sidecar_kind, describes_id, rel_path,
                   rel_key, file_name, size, mtime_ns, present, last_seen_scan)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12) RETURNING id",
                params![
                    group,
                    kind,
                    role,
                    sidecar,
                    describes,
                    join(&member.rel),
                    rel_key,
                    name,
                    size,
                    member.mtime_ns,
                    member.present,
                    scan
                ],
                |r| r.get(0),
            )?)
        })
    }

    /// The decision events of `session`, in `seq` order.
    ///
    /// # Errors
    ///
    /// [`DbError::Corrupt`] for a row this build cannot read; an SQLite error.
    pub fn events(&self, session: SessionId) -> Result<Vec<Event>, DbError> {
        load_events(&self.conn, session)
    }

    /// The fold of `session`'s log (file-engine §5.3).
    ///
    /// # Errors
    ///
    /// [`DbError::CorruptLog`] when the log breaks a precondition; as [`SessionDb::events`].
    pub fn decisions(&self, session: SessionId) -> Result<Decisions, DbError> {
        let events = load_events(&self.conn, session)?;
        fold(&events).map_err(|e| DbError::CorruptLog(e.event))
    }

    /// The groups of `session` whose decision cannot change (§5.4): with an operation in an
    /// open plan (locked), or with an operation that ever reached `committed` (applied).
    ///
    /// # Errors
    ///
    /// An SQLite error.
    pub fn locked_groups(&self, session: SessionId) -> Result<BTreeSet<GroupId>, DbError> {
        locked_groups(&self.conn, session)
    }

    /// Runs one decision command and appends the event it returns, in one `BEGIN IMMEDIATE`
    /// transaction: the log is folded and the locks read inside it, so two writers cannot both
    /// pass a precondition only one may (§5.1). `command` gets the fold and the lock predicate
    /// and returns the event, or a refusal (then nothing is appended). The store gives the
    /// event its `seq` and `ts`.
    ///
    /// # Errors
    ///
    /// [`DbError::CorruptLog`] when the stored log is corrupt (nothing is appended to it);
    /// [`DbError::UnknownGroup`] when the event names a group of another session; an SQLite
    /// error. Nothing is appended then.
    pub fn record(
        &self,
        session: SessionId,
        command: impl FnOnce(&Decisions, &dyn Fn(GroupId) -> bool) -> Result<NewEvent, Refused>,
    ) -> Result<Recorded, DbError> {
        with_tx(&self.conn, |c| {
            session_exists(c, session)?;
            let events = load_events(c, session)?;
            let mut d = fold(&events).map_err(|e| DbError::CorruptLog(e.event))?;
            let locked = locked_groups(c, session)?;
            let new = match command(&d, &|g| locked.contains(&g)) {
                Ok(e) => e,
                Err(r) => return Ok(Recorded::Refused(r)),
            };
            let event = insert_event(c, session, new)?;
            d.apply(&event).map_err(DbError::CorruptLog)?;
            Ok(Recorded::Appended {
                event,
                decisions: Box::new(d),
            })
        })
    }

    pub(crate) fn conn(&self) -> &Connection {
        &self.conn
    }
}

/// A main file of 0 bytes next to a `-wal` that is not empty: not a crashed first open (that
/// leaves no frames) but a database emptied from outside. Refused, so SQLite never replays the
/// leftover `-wal` onto a new database.
fn empty_with_wal(path: &Path) -> Result<bool, DbError> {
    if std::fs::metadata(path).map_err(DbError::Io)?.len() != 0 {
        return Ok(false);
    }
    let mut wal = path.as_os_str().to_owned();
    wal.push("-wal");
    Ok(std::fs::metadata(PathBuf::from(wal)).is_ok_and(|m| m.len() > 0))
}

/// Before anything is written: a file that exists must be a Culla database this build can read
/// and that passes SQLite's own checks. An empty database (no schema, both header fields 0) is
/// the one a crash during the first open left: it is set up as new.
fn check_existing(conn: &Connection) -> Result<(), DbError> {
    let app: i64 = conn.pragma_query_value(None, "application_id", |r| r.get(0))?;
    let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    let objects: i64 = conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get(0))?;
    if app == 0 && version == 0 && objects == 0 {
        return Ok(());
    }
    if app != schema::APPLICATION_ID {
        return Err(DbError::NotCulla);
    }
    let supported = schema::current_version();
    if version > supported {
        return Err(DbError::TooNew {
            found: version,
            supported,
        });
    }
    let mut st = conn.prepare("PRAGMA integrity_check")?;
    let rows = st
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    if rows != ["ok"] {
        return Err(DbError::Corrupt(rows.join("; ")));
    }
    let mut st = conn.prepare("PRAGMA foreign_key_check")?;
    let broken = st
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    if !broken.is_empty() {
        return Err(DbError::Corrupt(format!(
            "foreign keys broken in {}",
            broken.join(", ")
        )));
    }
    Ok(())
}

/// Before the first read of any file: the busy timeout, defensive mode, no trust in the
/// schema's functions, no memory mapping, each read back. Extension loading stays off: it is
/// off by default in SQLite, rusqlite's `load_extension` feature is not enabled, and rusqlite
/// exposes no `SQLITE_DBCONFIG_ENABLE_LOAD_EXTENSION` to set (a test checks it is refused).
fn harden(conn: &Connection) -> Result<(), DbError> {
    conn.busy_timeout(BUSY_TIMEOUT)?;
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)?;
    if !conn.db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE)? {
        return Err(DbError::Setting("SQLITE_DBCONFIG_DEFENSIVE"));
    }
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false)?;
    if conn.db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA)? {
        return Err(DbError::Setting("trusted_schema=OFF"));
    }
    set_checked(
        conn,
        &[
            ("trusted_schema", 0, "trusted_schema=OFF"),
            ("mmap_size", 0, "mmap_size=0"),
        ],
    )
}

/// Each pragma set, then read back.
fn set_checked(conn: &Connection, checks: &[(&str, i64, &'static str)]) -> Result<(), DbError> {
    for &(name, value, label) in checks {
        conn.pragma_update(None, name, value)?;
        let got: i64 = conn.pragma_query_value(None, name, |r| r.get(0))?;
        if got != value {
            return Err(DbError::Setting(label));
        }
    }
    Ok(())
}

/// The connection settings of §2.2 that need a writable connection, each read back.
fn apply_settings(conn: &Connection) -> Result<(), DbError> {
    let mode: String = conn.pragma_update_and_check(None, "journal_mode", "WAL", |r| r.get(0))?;
    if !mode.eq_ignore_ascii_case("wal") {
        return Err(DbError::Setting("journal_mode=WAL"));
    }
    set_checked(
        conn,
        &[
            ("synchronous", 2, "synchronous=FULL"),
            ("foreign_keys", 1, "foreign_keys=ON"),
        ],
    )
}

/// Runs the migrations above the stored version, all in one transaction.
fn migrate(conn: &Connection) -> Result<(), DbError> {
    with_tx(conn, |c| {
        let version: i64 = c.pragma_query_value(None, "user_version", |r| r.get(0))?;
        let supported = schema::current_version();
        if version > supported {
            return Err(DbError::TooNew {
                found: version,
                supported,
            });
        }
        for m in schema::MIGRATIONS.iter().filter(|m| m.version > version) {
            c.execute_batch(m.sql)?;
            if m.version == 1 {
                c.pragma_update(None, "application_id", schema::APPLICATION_ID)?;
                seed_transitions(c)?;
            }
            c.execute(
                "INSERT INTO schema_migration (version, name, applied_at) VALUES (?1, ?2, ?3)",
                params![m.version, m.name, now_ms()],
            )?;
            c.pragma_update(None, "user_version", m.version)?;
        }
        Ok(())
    })
}

const KINDS: [Kind; 4] = [Kind::Rename, Kind::Copy, Kind::XMove, Kind::Finish];

/// Seeds `op_transition` with the edges of §9.2 from the core (`journal::edges`).
fn seed_transitions(c: &Connection) -> Result<(), DbError> {
    let mut st =
        c.prepare("INSERT INTO op_transition (kind, from_state, to_state) VALUES (?1, ?2, ?3)")?;
    for kind in KINDS {
        for (from, to) in journal::edges(kind) {
            st.execute(params![kind.as_str(), from.as_str(), to.as_str()])?;
        }
    }
    Ok(())
}

/// After migrating: `schema_migration` lists every version up to `user_version`, the
/// application id is set, `op_transition` holds exactly the core's edges (the database
/// trigger and the core then refuse the same transitions), and every trigger is there.
fn check_schema(conn: &Connection) -> Result<(), DbError> {
    let app: i64 = conn.pragma_query_value(None, "application_id", |r| r.get(0))?;
    if app != schema::APPLICATION_ID {
        return Err(DbError::NotCulla);
    }
    let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    let mut st = conn.prepare("SELECT version FROM schema_migration ORDER BY version")?;
    let applied = st
        .query_map([], |r| r.get::<_, i64>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    if applied != (1..=version).collect::<Vec<_>>() || version != schema::current_version() {
        return Err(corrupt(format!(
            "schema version {version} with migrations {applied:?}"
        )));
    }
    let mut st = conn.prepare("SELECT kind, from_state, to_state FROM op_transition")?;
    let stored = st
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?
        .collect::<Result<BTreeSet<_>, _>>()?;
    let expected: BTreeSet<(String, String, String)> = KINDS
        .iter()
        .flat_map(|k| {
            journal::edges(*k).iter().map(move |(f, t)| {
                (
                    k.as_str().to_owned(),
                    f.as_str().to_owned(),
                    t.as_str().to_owned(),
                )
            })
        })
        .collect();
    if stored != expected {
        return Err(corrupt("op_transition differs from this build's edges"));
    }
    let mut st = conn.prepare("SELECT name FROM sqlite_master WHERE type = 'trigger'")?;
    let triggers = st
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<Result<BTreeSet<_>, _>>()?;
    if schema_objects(conn)? != reference_schema()? {
        return Err(corrupt(
            "the schema (tables, indexes, triggers) differs from this build's",
        ));
    }
    if let Some(missing) = schema::TRIGGERS.iter().find(|t| !triggers.contains(**t)) {
        return Err(corrupt(format!("trigger {missing} is missing")));
    }
    Ok(())
}

/// `(type, name, sql)` of every schema object.
type SchemaObjects = BTreeSet<(String, String, Option<String>)>;

/// Every table, index and trigger with its SQL text, SQLite's own objects left out.
fn schema_objects(conn: &Connection) -> Result<SchemaObjects, DbError> {
    let mut st = conn.prepare(
        "SELECT type, name, sql FROM sqlite_master WHERE name NOT LIKE 'sqlite\\_%' ESCAPE '\\'",
    )?;
    let objects = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<BTreeSet<_>, _>>()?;
    Ok(objects)
}

/// The schema this build writes: the migrations run in a database in memory.
fn reference_schema() -> Result<SchemaObjects, DbError> {
    let mem = Connection::open_in_memory()?;
    for m in schema::MIGRATIONS {
        mem.execute_batch(m.sql)?;
    }
    schema_objects(&mem)
}

/// Inserts or refreshes the `volume` row of `v` (identity: the serial) and returns its id.
fn upsert_volume(c: &Connection, v: &VolumeRecord) -> Result<i64, DbError> {
    Ok(c.query_row(
        "INSERT INTO volume (serial, fs_name, label, last_mount, last_guid)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (serial) DO UPDATE SET fs_name = excluded.fs_name,
           label = excluded.label, last_mount = excluded.last_mount,
           last_guid = excluded.last_guid
         RETURNING id",
        params![
            i64::from(v.id.serial),
            v.fs_name,
            v.label,
            v.last_mount,
            v.last_guid.as_ref().map(|g| g.as_str())
        ],
        |r| r.get(0),
    )?)
}

/// Stores the source in a new database, or checks that the stored one is `source`, and
/// refreshes its volume row.
fn bind_source(conn: &Connection, source: &Source, volume: &VolumeRecord) -> Result<(), DbError> {
    let key = source.key();
    with_tx(conn, |c| {
        let stored: Option<(i64, String)> = c
            .query_row(
                "SELECT v.serial, s.rel_key FROM source s JOIN volume v ON v.id = s.volume_id",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        match stored {
            Some((serial, rel_key)) => {
                if serial != i64::from(key.serial) || rel_key != key.rel_key {
                    return Err(DbError::OtherSource);
                }
                upsert_volume(c, volume)?;
            }
            None => {
                let vid = upsert_volume(c, volume)?;
                c.execute(
                    "INSERT INTO source (id, volume_id, rel_path, rel_key, created_at)
                     VALUES (1, ?1, ?2, ?3, ?4)",
                    params![vid, source.rel_path(), key.rel_key, now_ms()],
                )?;
            }
        }
        Ok(())
    })
}

fn session_exists(c: &Connection, session: SessionId) -> Result<(), DbError> {
    let found: bool = c.query_row(
        "SELECT EXISTS (SELECT 1 FROM session WHERE id = ?1)",
        [session],
        |r| r.get(0),
    )?;
    if found {
        Ok(())
    } else {
        Err(DbError::UnknownSession(session))
    }
}

fn keep_mode_str(m: KeepMode) -> &'static str {
    match m {
        KeepMode::Move => "move",
        KeepMode::Copy => "copy",
    }
}

fn keep_mode_from(s: &str) -> Result<KeepMode, DbError> {
    match s {
        "move" => Ok(KeepMode::Move),
        "copy" => Ok(KeepMode::Copy),
        _ => Err(corrupt(format!("keep mode {s}"))),
    }
}

fn verdict_from(s: &str) -> Result<Verdict, DbError> {
    match s {
        "keep" => Ok(Verdict::Keep),
        "reject" => Ok(Verdict::Reject),
        _ => Err(corrupt(format!("verdict {s}"))),
    }
}

fn locked_groups(c: &Connection, session: SessionId) -> Result<BTreeSet<GroupId>, DbError> {
    let mut st = c.prepare(
        "SELECT DISTINCT o.group_id FROM operation o JOIN plan p ON p.id = o.plan_id
         WHERE p.session_id = ?1
           AND (p.status IN ('confirmed','applying','paused','interrupted','stopping')
                OR EXISTS (SELECT 1 FROM journal_entry j
                           WHERE j.op_id = o.id AND j.to_state = 'committed'))",
    )?;
    let groups = st
        .query_map([session], |r| r.get::<_, GroupId>(0))?
        .collect::<Result<BTreeSet<_>, _>>()?;
    Ok(groups)
}

type EventRow = (
    Seq,
    i64,
    String,
    String,
    Option<GroupId>,
    Option<String>,
    Option<Seq>,
);

fn load_events(c: &Connection, session: SessionId) -> Result<Vec<Event>, DbError> {
    let mut st = c.prepare(
        "SELECT seq, ts, cause, type, group_id, verdict, target_seq FROM decision_event
         WHERE session_id = ?1 ORDER BY seq",
    )?;
    let rows = st
        .query_map([session], |r| -> rusqlite::Result<EventRow> {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    rows.into_iter().map(event_from_row).collect()
}

fn event_from_row(row: EventRow) -> Result<Event, DbError> {
    let (seq, ts, cause, ty, group, verdict, target) = row;
    let cause = match cause.as_str() {
        "user" => Cause::User,
        "reconcile" => Cause::Reconcile,
        s => return Err(corrupt(format!("event {seq}: cause {s}"))),
    };
    let bad = || corrupt(format!("event {seq}: columns do not fit its type {ty}"));
    let body = match (ty.as_str(), group, verdict, target) {
        ("decided", Some(group), Some(v), None) => EventBody::Decided {
            group,
            verdict: verdict_from(&v)?,
        },
        ("cleared", Some(group), None, None) => EventBody::Cleared { group },
        ("undo", None, None, Some(target)) => EventBody::Undo { target },
        ("redo", None, None, Some(target)) => EventBody::Redo { target },
        _ => return Err(bad()),
    };
    Ok(Event {
        seq,
        ts,
        cause,
        body,
    })
}

fn insert_event(c: &Connection, session: SessionId, e: NewEvent) -> Result<Event, DbError> {
    let (group, verdict, target) = match e.body {
        EventBody::Decided { group, verdict } => (Some(group), Some(verdict.as_str()), None),
        EventBody::Cleared { group } => (Some(group), None, None),
        EventBody::Undo { target } | EventBody::Redo { target } => (None, None, Some(target)),
    };
    if let Some(g) = group {
        let ours: bool = c.query_row(
            "SELECT EXISTS (SELECT 1 FROM photo_group WHERE id = ?1 AND session_id = ?2)",
            params![g, session],
            |r| r.get(0),
        )?;
        if !ours {
            return Err(DbError::UnknownGroup(g));
        }
    }
    let ts = now_ms();
    let seq: Seq = c.query_row(
        "INSERT INTO decision_event (session_id, ts, cause, type, group_id, verdict, target_seq)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) RETURNING seq",
        params![
            session,
            ts,
            e.cause.as_str(),
            e.body.type_str(),
            group,
            verdict,
            target
        ],
        |r| r.get(0),
    )?;
    Ok(e.at(seq, ts))
}

fn op_state_from(s: &str) -> Result<OpState, DbError> {
    OpState::ALL
        .into_iter()
        .find(|o| o.as_str() == s)
        .ok_or_else(|| corrupt(format!("operation state {s}")))
}

fn kind_from(s: &str) -> Result<Kind, DbError> {
    KINDS
        .into_iter()
        .find(|k| k.as_str() == s)
        .ok_or_else(|| corrupt(format!("operation kind {s}")))
}
