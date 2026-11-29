//! Plans, operations and the apply journal in the session database (design/file-engine.md
//! §2.3, §9.1, §9.2, §10): [`SessionDb::insert_plan`], [`SessionDb::journal`] and the core's
//! journal port, [`PlanStore`].

use std::fmt::Write as _;

use culla_core::decisions::Seq;
use culla_core::journal::{
    self, Detail, Entry, FailReason, Hash, Journal, Kind, Op, OpId, OpState, PauseReason, Store,
    StoreError,
};
use culla_core::plan::{KeepMode, Plan, Root};
use culla_core::volume::VolumeRecord;
use rusqlite::{Connection, OptionalExtension, params};

use super::{
    DbError, SessionDb, SessionId, SourceLock, corrupt, join, keep_mode_str, kind_from, now_ms,
    op_state_from, session_exists, split, split_checked, to_i64, upsert_volume, verdict_from,
    with_read, with_tx,
};

/// A plan's id (`plan.id`).
pub type PlanId = i64;

/// A plan's status (§9.1). `stopping` is proposed (§9.5, §13).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PlanStatus {
    /// Built for the review, not confirmed.
    Draft,
    /// Confirmed by the user, not started.
    Confirmed,
    /// Running.
    Applying,
    /// Paused (by the user or a volume error).
    Paused,
    /// Found `applying` at launch: recovery comes first.
    Interrupted,
    /// The user stopped it: every run of it cancels (proposed).
    Stopping,
    /// Closed after its last run finished.
    Completed,
    /// Closed after a stop.
    Cancelled,
    /// A draft replaced by another.
    Superseded,
}

impl PlanStatus {
    /// Every status.
    pub const ALL: [Self; 9] = [
        Self::Draft,
        Self::Confirmed,
        Self::Applying,
        Self::Paused,
        Self::Interrupted,
        Self::Stopping,
        Self::Completed,
        Self::Cancelled,
        Self::Superseded,
    ];

    /// The `plan.status` value.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Confirmed => "confirmed",
            Self::Applying => "applying",
            Self::Paused => "paused",
            Self::Interrupted => "interrupted",
            Self::Stopping => "stopping",
            Self::Completed => "completed",
            Self::Cancelled => "cancelled",
            Self::Superseded => "superseded",
        }
    }

    /// Open: its groups are locked and it is resumed at launch (§5.4, §10.1).
    pub fn is_open(self) -> bool {
        matches!(
            self,
            Self::Confirmed | Self::Applying | Self::Paused | Self::Interrupted | Self::Stopping
        )
    }

    fn from_name(s: &str) -> Result<Self, DbError> {
        Self::ALL
            .into_iter()
            .find(|p| p.as_str() == s)
            .ok_or_else(|| corrupt(format!("plan status {s}")))
    }
}

/// How [`PlanStore::close`] closes a plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Its last run finished (from `applying` or `paused`).
    Completed,
    /// It was stopped (from `stopping`).
    Cancelled,
}

/// What a plan snapshots besides its operations (§2.1 `Plan`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanHeader {
    /// The session.
    pub session: SessionId,
    /// The last decision event the plan was built from.
    pub decisions_upto_seq: Seq,
    /// Move or copy.
    pub keep_mode: KeepMode,
    /// "RAW follows JPEG".
    pub raw_follows: bool,
    /// The destination's volume and folder from its root, if any.
    pub dest: Option<(VolumeRecord, Vec<String>)>,
}

/// A stored plan's state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanInfo {
    /// Its id.
    pub id: PlanId,
    /// Its session.
    pub session: SessionId,
    /// Its status.
    pub status: PlanStatus,
    /// `plan.pause_reason` (`user`, `volume_lost`, `volume_ambiguous`, `disk_full`,
    /// `write_protected`).
    pub pause_reason: Option<String>,
    /// A redo plan (§9.6), not an apply.
    pub redo: bool,
    /// When it was built, Unix milliseconds.
    pub created_at: i64,
    /// When it was confirmed.
    pub confirmed_at: Option<i64>,
}

/// `plan` columns read by [`SessionDb::plan_info`].
type PlanRow = (SessionId, String, Option<String>, String, i64, Option<i64>);

const OPEN: [PlanStatus; 5] = [
    PlanStatus::Confirmed,
    PlanStatus::Applying,
    PlanStatus::Paused,
    PlanStatus::Interrupted,
    PlanStatus::Stopping,
];

impl SessionDb {
    /// Stores `plan` as a `draft` of `header.session`, its operations all `pending`, and returns
    /// its id with its journal ([`Journal::from_plan`]). Operation ids continue after the
    /// largest in the database, so they are never reused (they name partials, §7.2). Every
    /// operation's member must belong to its group, in the session. One transaction.
    ///
    /// # Errors
    ///
    /// [`DbError::UnknownSession`], [`DbError::UnknownMember`], [`DbError::Journal`] (a plan
    /// out of order); an SQLite error (a constraint). Nothing is stored then.
    pub fn insert_plan(
        &self,
        header: &PlanHeader,
        plan: &Plan,
    ) -> Result<(PlanId, Journal), DbError> {
        with_tx(self.conn(), |c| {
            session_exists(c, header.session)?;
            let (src_volume, src_rel): (i64, String) = c.query_row(
                "SELECT volume_id, rel_path FROM source WHERE id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            let (dest_volume, dest_rel) = match &header.dest {
                Some((v, rel)) => (Some(upsert_volume(c, v)?), Some(join(rel))),
                None => (None, None),
            };
            let first: OpId =
                c.query_row("SELECT COALESCE(MAX(id), 0) + 1 FROM operation", [], |r| {
                    r.get(0)
                })?;
            let journal = Journal::from_plan(plan, first).map_err(DbError::Journal)?;
            let id: PlanId = c.query_row(
                "INSERT INTO plan (session_id, status, created_at, decisions_upto_seq, keep_mode,
                   raw_follows, src_volume_id, src_rel_path, dest_volume_id, dest_rel_path,
                   bytes_copy, bytes_xmove)
                 VALUES (?1, 'draft', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) RETURNING id",
                params![
                    header.session,
                    now_ms(),
                    header.decisions_upto_seq,
                    keep_mode_str(header.keep_mode),
                    header.raw_follows,
                    src_volume,
                    src_rel,
                    dest_volume,
                    dest_rel,
                    to_i64(plan.bytes_copy)?,
                    to_i64(plan.bytes_xmove)?
                ],
                |r| r.get(0),
            )?;
            for (op, planned) in journal.ops().iter().zip(&plan.ops) {
                let ours: bool = c.query_row(
                    "SELECT EXISTS (SELECT 1 FROM member m JOIN photo_group g ON g.id = m.group_id
                       WHERE m.id = ?1 AND m.group_id = ?2 AND g.session_id = ?3)",
                    params![op.member, op.group, header.session],
                    |r| r.get(0),
                )?;
                if !ours {
                    return Err(DbError::UnknownMember(op.member));
                }
                c.execute(
                    "INSERT INTO operation (id, plan_id, group_id, member_id, ord, action, kind,
                       src_rel, dst_root, dst_rel, dst_key, expected_size, src_mtime_ns)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                    params![
                        op.id,
                        id,
                        op.group,
                        op.member,
                        i64::from(op.ord),
                        op.action.as_str(),
                        op.kind.as_str(),
                        join(&op.src),
                        op.root.as_str(),
                        join(&op.dst),
                        planned.dst_key,
                        to_i64(op.expected_size)?,
                        op.src_mtime_ns
                    ],
                )?;
            }
            Ok((id, journal))
        })
    }

    /// A stored plan's state.
    ///
    /// # Errors
    ///
    /// [`DbError::UnknownPlan`]; an SQLite error.
    pub fn plan_info(&self, plan: PlanId) -> Result<PlanInfo, DbError> {
        let row: Option<PlanRow> = self
            .conn()
            .query_row(
                "SELECT session_id, status, pause_reason, purpose, created_at, confirmed_at
                 FROM plan WHERE id = ?1",
                [plan],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                    ))
                },
            )
            .optional()?;
        let (session, status, pause_reason, purpose, created_at, confirmed_at) =
            row.ok_or(DbError::UnknownPlan(plan))?;
        Ok(PlanInfo {
            id: plan,
            session,
            status: PlanStatus::from_name(&status)?,
            pause_reason,
            redo: match purpose.as_str() {
                "apply" => false,
                "redo" => true,
                p => return Err(corrupt(format!("plan purpose {p}"))),
            },
            created_at,
            confirmed_at,
        })
    }

    /// The open plans of every session (§10.1), oldest first.
    ///
    /// # Errors
    ///
    /// An SQLite error.
    pub fn open_plans(&self) -> Result<Vec<PlanId>, DbError> {
        let mut st = self.conn().prepare(&format!(
            "SELECT id FROM plan WHERE status IN ({}) ORDER BY id",
            status_list(&OPEN)
        ))?;
        let ids = st
            .query_map([], |r| r.get::<_, PlanId>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ids)
    }

    /// The journal of `plan`, rebuilt from its stored operations and entries
    /// ([`Journal::replay`]), stopping when the plan is `stopping`. Fails closed: an entry the
    /// journal refuses, or an operation row whose state, attempts, H1, last error or current
    /// partial disagree with its entries, is [`DbError::Corrupt`] and the plan does not run.
    ///
    /// # Errors
    ///
    /// [`DbError::UnknownPlan`], [`DbError::Corrupt`]; an SQLite error.
    pub fn journal(&self, plan: PlanId) -> Result<Journal, DbError> {
        load_journal(self.conn(), plan)
    }

    /// The journal port for `plan`, which needs this source's lock: every plan status change
    /// and every journal write happen under it (§2.2).
    ///
    /// # Errors
    ///
    /// [`DbError::WrongLock`], [`DbError::UnknownPlan`]; an SQLite error.
    pub fn plan_store<'a>(
        &'a self,
        plan: PlanId,
        lock: &'a SourceLock,
    ) -> Result<PlanStore<'a>, DbError> {
        if lock.key() != self.key() {
            return Err(DbError::WrongLock);
        }
        plan_status(self.conn(), plan)?;
        Ok(PlanStore {
            conn: self.conn(),
            plan,
            _lock: lock,
            last_error: None,
        })
    }
}

/// The core's journal port ([`Store`]) for one plan, held under the source lock. Each append
/// is one `BEGIN IMMEDIATE` transaction, durable when it returns; every entry must be a legal
/// edge from its operation's stored state (the `journal_check` trigger checks it again), and
/// writes the operation's derived columns (attempts, partial, H1, last error) in the same
/// transaction. When a write fails, [`PlanStore::take_error`] says why.
#[derive(Debug)]
pub struct PlanStore<'a> {
    conn: &'a Connection,
    plan: PlanId,
    _lock: &'a SourceLock,
    last_error: Option<DbError>,
}

impl PlanStore<'_> {
    /// The plan.
    pub fn plan(&self) -> PlanId {
        self.plan
    }

    /// The error behind the last [`StoreError`], once.
    pub fn take_error(&mut self) -> Option<DbError> {
        self.last_error.take()
    }

    /// The plan's status.
    ///
    /// # Errors
    ///
    /// An SQLite error.
    pub fn status(&self) -> Result<PlanStatus, DbError> {
        plan_status(self.conn, self.plan)
    }

    /// `draft → confirmed`, in one transaction that also checks, so that a confirmed plan
    /// always matches the decisions it was built from (INV-04): the plan is a draft of the
    /// active session, it is the session's newest draft, it was built from the whole decision
    /// log (`decisions_upto_seq` is the log's last `seq`, 0 for none), and no other plan of
    /// the session is open (`plan_one_open`). The session's other drafts are superseded.
    ///
    /// # Errors
    ///
    /// [`DbError::PlanStatus`] (not a draft), [`DbError::SessionArchived`],
    /// [`DbError::NotNewestDraft`], [`DbError::StaleDecisions`], [`DbError::PlanOpen`]; an
    /// SQLite error. Nothing changes then.
    pub fn confirm(&mut self) -> Result<(), DbError> {
        let plan = self.plan;
        with_tx(self.conn, |c| {
            let status = plan_status(c, plan)?;
            if status != PlanStatus::Draft {
                return Err(DbError::PlanStatus { plan, status });
            }
            let (session, active, upto, newest, log): (i64, bool, Seq, i64, Seq) = c.query_row(
                "SELECT p.session_id, s.status = 'active', p.decisions_upto_seq,
                        (SELECT MAX(id) FROM plan WHERE session_id = p.session_id
                           AND status = 'draft'),
                        (SELECT COALESCE(MAX(seq), 0) FROM decision_event
                           WHERE session_id = p.session_id)
                 FROM plan p JOIN session s ON s.id = p.session_id WHERE p.id = ?1",
                [plan],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )?;
            if !active {
                return Err(DbError::SessionArchived);
            }
            if newest != plan {
                return Err(DbError::NotNewestDraft);
            }
            if upto != log {
                return Err(DbError::StaleDecisions { plan: upto, log });
            }
            let other: bool = c.query_row(
                &format!(
                    "SELECT EXISTS (SELECT 1 FROM plan WHERE id <> ?1 AND status IN ({}) AND
                       session_id = (SELECT session_id FROM plan WHERE id = ?1))",
                    status_list(&OPEN)
                ),
                [plan],
                |r| r.get(0),
            )?;
            if other {
                return Err(DbError::PlanOpen);
            }
            c.execute(
                "UPDATE plan SET status = 'superseded'
                 WHERE session_id = ?1 AND status = 'draft' AND id <> ?2",
                params![session, plan],
            )?;
            set_status(c, plan, &[PlanStatus::Draft], PlanStatus::Confirmed, None)?;
            c.execute(
                "UPDATE plan SET confirmed_at = ?2 WHERE id = ?1",
                params![plan, now_ms()],
            )?;
            Ok(())
        })
    }

    /// `draft → superseded`.
    ///
    /// # Errors
    ///
    /// [`DbError::PlanStatus`]; an SQLite error.
    pub fn supersede(&mut self) -> Result<(), DbError> {
        let plan = self.plan;
        with_tx(self.conn, |c| {
            set_status(c, plan, &[PlanStatus::Draft], PlanStatus::Superseded, None)
        })
    }

    /// Before a run: `confirmed`, `paused` or `interrupted` → `applying`; a `stopping` plan
    /// stays `stopping` (its run cancels). Clears the pause reason. Returns the status.
    ///
    /// # Errors
    ///
    /// [`DbError::PlanStatus`] for a draft or a closed plan; an SQLite error.
    pub fn start(&mut self) -> Result<PlanStatus, DbError> {
        let plan = self.plan;
        with_tx(self.conn, |c| {
            let to = if plan_status(c, plan)? == PlanStatus::Stopping {
                PlanStatus::Stopping
            } else {
                PlanStatus::Applying
            };
            set_status(
                c,
                plan,
                &[
                    PlanStatus::Confirmed,
                    PlanStatus::Paused,
                    PlanStatus::Interrupted,
                    PlanStatus::Stopping,
                ],
                to,
                None,
            )?;
            Ok(to)
        })
    }

    /// A run paused: `applying → paused` with the reason; a `stopping` plan stays `stopping`
    /// and records the reason. Returns the status.
    ///
    /// # Errors
    ///
    /// [`DbError::PlanStatus`] when the plan is not running; an SQLite error.
    pub fn pause(&mut self, reason: PauseReason) -> Result<PlanStatus, DbError> {
        let plan = self.plan;
        let reason = match reason {
            PauseReason::User => "user",
            PauseReason::VolumeLost => "volume_lost",
            PauseReason::WriteProtected => "write_protected",
            PauseReason::DiskFull => "disk_full",
        };
        with_tx(self.conn, |c| {
            let to = if plan_status(c, plan)? == PlanStatus::Stopping {
                PlanStatus::Stopping
            } else {
                PlanStatus::Paused
            };
            set_status(
                c,
                plan,
                &[PlanStatus::Applying, PlanStatus::Stopping],
                to,
                Some(reason),
            )?;
            Ok(to)
        })
    }

    /// At launch (§10.1): `applying → interrupted`; any other open status is left as it is
    /// (`stopping` never becomes `interrupted`). Returns the status.
    ///
    /// # Errors
    ///
    /// [`DbError::PlanStatus`] for a draft or a closed plan; an SQLite error.
    pub fn interrupt(&mut self) -> Result<PlanStatus, DbError> {
        let plan = self.plan;
        with_tx(self.conn, |c| {
            let status = plan_status(c, plan)?;
            match status {
                PlanStatus::Applying => {
                    set_status(
                        c,
                        plan,
                        &[PlanStatus::Applying],
                        PlanStatus::Interrupted,
                        None,
                    )?;
                    Ok(PlanStatus::Interrupted)
                }
                s if s.is_open() => Ok(s),
                status => Err(DbError::PlanStatus { plan, status }),
            }
        })
    }

    /// Records the run binding of §6.3 (`plan.src_guid`, `plan.dest_guid`).
    ///
    /// # Errors
    ///
    /// An SQLite error.
    pub fn bind(&mut self, src_guid: &str, dest_guid: Option<&str>) -> Result<(), DbError> {
        let plan = self.plan;
        with_tx(self.conn, |c| {
            c.execute(
                "UPDATE plan SET src_guid = ?2, dest_guid = ?3 WHERE id = ?1",
                params![plan, src_guid, dest_guid],
            )?;
            Ok(())
        })
    }

    /// Closes the plan (§9.1): in one transaction, the core's [`journal::close`] journals every
    /// rename still `committed` as `done`, and the status becomes `completed` (from `applying`
    /// or `paused`) or `cancelled` (from `stopping`). On an error nothing is stored, but
    /// `j` may already hold the `done` entries: reload it ([`SessionDb::journal`]).
    ///
    /// # Errors
    ///
    /// [`DbError::PlanStatus`]; [`DbError::Run`] when the core refuses to close (a group left
    /// mid-way); an SQLite error.
    pub fn close(&mut self, j: &mut Journal, outcome: Outcome) -> Result<(), DbError> {
        let plan = self.plan;
        with_tx(self.conn, |c| {
            let status = plan_status(c, plan)?;
            let (allowed, to) = match outcome {
                Outcome::Completed => (
                    matches!(status, PlanStatus::Applying | PlanStatus::Paused),
                    PlanStatus::Completed,
                ),
                Outcome::Cancelled => (status == PlanStatus::Stopping, PlanStatus::Cancelled),
            };
            if !allowed {
                return Err(DbError::PlanStatus { plan, status });
            }
            let mut tx = TxStore {
                conn: c,
                plan,
                err: None,
            };
            journal::close(j, &mut tx)
                .map_err(|e| tx.err.take().unwrap_or_else(|| DbError::Run(e)))?;
            set_status(c, plan, &[status], to, None)
        })
    }
}

impl Store for PlanStore<'_> {
    /// Refused unless the plan is `applying` or `stopping`, checked in the append's own
    /// transaction: nothing is journaled for a draft, a confirmed plan not started, a paused,
    /// interrupted or closed plan (INV-03, §5.4, §9.1).
    fn append(&mut self, entries: &[Entry]) -> Result<(), StoreError> {
        let plan = self.plan;
        let r = with_tx(self.conn, |c| {
            let status = plan_status(c, plan)?;
            if !matches!(status, PlanStatus::Applying | PlanStatus::Stopping) {
                return Err(DbError::PlanStatus { plan, status });
            }
            insert_entries(c, plan, entries)
        });
        r.map_err(|e| {
            self.last_error = Some(e);
            StoreError
        })
    }

    fn stop(&mut self) -> Result<(), StoreError> {
        let plan = self.plan;
        let r = with_tx(self.conn, |c| {
            set_status(c, plan, &OPEN, PlanStatus::Stopping, None)
        });
        r.map_err(|e| {
            self.last_error = Some(e);
            StoreError
        })
    }
}

/// The journal port inside [`PlanStore::close`]'s transaction: inserts without committing.
struct TxStore<'c> {
    conn: &'c Connection,
    plan: PlanId,
    err: Option<DbError>,
}

impl Store for TxStore<'_> {
    fn append(&mut self, entries: &[Entry]) -> Result<(), StoreError> {
        insert_entries(self.conn, self.plan, entries).map_err(|e| {
            self.err = Some(e);
            StoreError
        })
    }

    fn stop(&mut self) -> Result<(), StoreError> {
        Err(StoreError)
    }
}

fn status_list(list: &[PlanStatus]) -> String {
    list.iter()
        .map(|s| format!("'{}'", s.as_str()))
        .collect::<Vec<_>>()
        .join(",")
}

fn plan_status(c: &Connection, plan: PlanId) -> Result<PlanStatus, DbError> {
    let s: Option<String> = c
        .query_row("SELECT status FROM plan WHERE id = ?1", [plan], |r| {
            r.get(0)
        })
        .optional()?;
    PlanStatus::from_name(&s.ok_or(DbError::UnknownPlan(plan))?)
}

/// `from → to` for `plan`, with the pause reason set to `reason`.
fn set_status(
    c: &Connection,
    plan: PlanId,
    from: &[PlanStatus],
    to: PlanStatus,
    reason: Option<&str>,
) -> Result<(), DbError> {
    let n = c.execute(
        &format!(
            "UPDATE plan SET status = ?2, pause_reason = ?3 WHERE id = ?1 AND status IN ({})",
            status_list(from)
        ),
        params![plan, to.as_str(), reason],
    )?;
    if n == 1 {
        Ok(())
    } else {
        Err(DbError::PlanStatus {
            plan,
            status: plan_status(c, plan)?,
        })
    }
}

fn reason_str(r: FailReason) -> (&'static str, Option<i64>) {
    match r {
        FailReason::Io(code) => (r.as_str(), Some(i64::from(code))),
        _ => (r.as_str(), None),
    }
}

const REASONS: [FailReason; 11] = [
    FailReason::Locked,
    FailReason::Conflict,
    FailReason::PlanStale,
    FailReason::AccessDenied,
    FailReason::VerifyMismatch,
    FailReason::ShortCopy,
    FailReason::SourceChanged,
    FailReason::SourceMissing,
    FailReason::Lost,
    FailReason::FsInconsistent,
    FailReason::GroupFailed,
];

fn reason_from(name: &str, code: Option<i64>) -> Result<FailReason, DbError> {
    if name == "io" {
        let code = code.ok_or_else(|| corrupt("an io failure without its code"))?;
        return Ok(FailReason::Io(u32::try_from(code).map_err(corrupt)?));
    }
    REASONS
        .into_iter()
        .find(|r| r.as_str() == name)
        .ok_or_else(|| corrupt(format!("failure reason {name}")))
}

fn hex(h: &Hash) -> String {
    let mut s = String::with_capacity(64);
    for b in h {
        let _ = write!(s, "{b:02x}");
    }
    s
}

fn unhex(s: &str) -> Result<Hash, DbError> {
    let bad = || corrupt("a hash that is not 64 hex digits");
    if s.len() != 64 || !s.is_ascii() {
        return Err(bad());
    }
    let mut h = [0u8; 32];
    for (i, b) in h.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).map_err(|_| bad())?;
    }
    Ok(h)
}

fn hash_from_blob(b: Option<Vec<u8>>) -> Result<Option<Hash>, DbError> {
    b.map(|v| Hash::try_from(v.as_slice()).map_err(|_| corrupt("a hash that is not 32 bytes")))
        .transpose()
}

fn root_from(s: &str) -> Result<Root, DbError> {
    match s {
        "dest" => Ok(Root::Dest),
        "rejected" => Ok(Root::Rejected),
        _ => Err(corrupt(format!("target root {s}"))),
    }
}

/// Writes `entries` for operations of `plan`, with the derived columns, inside the caller's
/// transaction.
fn insert_entries(c: &Connection, plan: PlanId, entries: &[Entry]) -> Result<(), DbError> {
    for e in entries {
        let dst: String = c
            .query_row(
                "SELECT dst_rel FROM operation WHERE id = ?1 AND plan_id = ?2",
                params![e.op, plan],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(DbError::UnknownOp(e.op))?;
        let (op, ts, from, to) = (e.op, now_ms(), e.from.as_str(), e.to.as_str());
        match &e.detail {
            Detail::None => {
                c.execute(
                    "INSERT INTO journal_entry (op_id, ts, from_state, to_state, detail)
                     VALUES (?1, ?2, ?3, ?4, NULL)",
                    params![op, ts, from, to],
                )?;
            }
            Detail::Attempt { attempt } => {
                let mut parts = split(&dst);
                if let Some(name) = parts.last_mut() {
                    *name = journal::partial_name(name, op, *attempt);
                }
                let partial = join(&parts);
                c.execute(
                    "INSERT INTO journal_entry (op_id, ts, from_state, to_state, detail)
                     VALUES (?1, ?2, ?3, ?4, json_object('attempt', ?5, 'partial', ?6))",
                    params![op, ts, from, to, i64::from(*attempt), partial],
                )?;
                c.execute(
                    "UPDATE operation SET attempts = ?2, partial_rel = ?3, hash = NULL
                     WHERE id = ?1",
                    params![op, i64::from(*attempt), partial],
                )?;
            }
            Detail::Copied { hash, size } => {
                c.execute(
                    "INSERT INTO journal_entry (op_id, ts, from_state, to_state, detail)
                     VALUES (?1, ?2, ?3, ?4, json_object('hash', ?5, 'size', ?6))",
                    params![op, ts, from, to, hex(hash), to_i64(*size)?],
                )?;
                c.execute(
                    "UPDATE operation SET hash = ?2 WHERE id = ?1",
                    params![op, &hash[..]],
                )?;
            }
            Detail::Failed(r) => {
                let (name, code) = reason_str(*r);
                c.execute(
                    "INSERT INTO journal_entry (op_id, ts, from_state, to_state, detail)
                     VALUES (?1, ?2, ?3, ?4, json_object('error', ?5, 'code', ?6))",
                    params![op, ts, from, to, name, code],
                )?;
                c.execute(
                    "UPDATE operation SET last_error = ?2 WHERE id = ?1",
                    params![op, name],
                )?;
            }
        }
    }
    Ok(())
}

/// One `operation` row as stored.
struct OpRow {
    id: OpId,
    ord: i64,
    group: i64,
    member: i64,
    action: String,
    kind: String,
    src: String,
    root: String,
    dst: String,
    size: i64,
    mtime: Option<i64>,
    hash: Option<Vec<u8>>,
    state: String,
    attempts: i64,
    last_error: Option<String>,
    partial: Option<String>,
}

/// One `journal_entry` row, its detail read by SQLite's JSON functions.
struct EntryRow {
    id: i64,
    op: OpId,
    from: String,
    to: String,
    null: bool,
    attempt: Option<i64>,
    hash: Option<String>,
    size: Option<i64>,
    error: Option<String>,
    code: Option<i64>,
}

fn load_journal(conn: &Connection, plan: PlanId) -> Result<Journal, DbError> {
    with_read(conn, |c| load_journal_in(c, plan))
}

/// [`load_journal`] inside the caller's read transaction.
fn load_journal_in(c: &Connection, plan: PlanId) -> Result<Journal, DbError> {
    let status = plan_status(c, plan)?;
    let mut st = c.prepare(
        "SELECT id, ord, group_id, member_id, action, kind, src_rel, dst_root, dst_rel,
                expected_size, src_mtime_ns, hash, state, attempts, last_error, partial_rel
         FROM operation WHERE plan_id = ?1 ORDER BY ord",
    )?;
    let rows = st
        .query_map([plan], |r| {
            Ok(OpRow {
                id: r.get(0)?,
                ord: r.get(1)?,
                group: r.get(2)?,
                member: r.get(3)?,
                action: r.get(4)?,
                kind: r.get(5)?,
                src: r.get(6)?,
                root: r.get(7)?,
                dst: r.get(8)?,
                size: r.get(9)?,
                mtime: r.get(10)?,
                hash: r.get(11)?,
                state: r.get(12)?,
                attempts: r.get(13)?,
                last_error: r.get(14)?,
                partial: r.get(15)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut ops = Vec::with_capacity(rows.len());
    let mut stored_hashes = Vec::with_capacity(rows.len());
    for r in &rows {
        let kind = kind_from(&r.kind)?;
        let hash = hash_from_blob(r.hash.clone())?;
        if kind == Kind::Finish && hash.is_none() {
            return Err(corrupt(format!(
                "finish operation {} without its hash",
                r.id
            )));
        }
        ops.push(Op {
            id: r.id,
            ord: u32::try_from(r.ord).map_err(corrupt)?,
            group: r.group,
            member: r.member,
            action: verdict_from(&r.action)?,
            kind,
            src: split_checked(&r.src, false)?,
            root: root_from(&r.root)?,
            dst: split_checked(&r.dst, false)?,
            expected_size: u64::try_from(r.size).map_err(corrupt)?,
            src_mtime_ns: r.mtime,
            finish_hash: if kind == Kind::Finish { hash } else { None },
        });
        stored_hashes.push(hash);
    }
    let mut journal = Journal::new(ops).map_err(|e| corrupt(format!("plan {plan}: {e}")))?;

    let mut st = c.prepare(
        "SELECT je.id, je.op_id, je.from_state, je.to_state, je.detail IS NULL,
                json_extract(je.detail, '$.attempt'), json_extract(je.detail, '$.hash'),
                json_extract(je.detail, '$.size'), json_extract(je.detail, '$.error'),
                json_extract(je.detail, '$.code')
         FROM journal_entry je JOIN operation o ON o.id = je.op_id
         WHERE o.plan_id = ?1 ORDER BY je.id",
    )?;
    let entry_rows = st
        .query_map([plan], |r| {
            Ok(EntryRow {
                id: r.get(0)?,
                op: r.get(1)?,
                from: r.get(2)?,
                to: r.get(3)?,
                null: r.get(4)?,
                attempt: r.get(5)?,
                hash: r.get(6)?,
                size: r.get(7)?,
                error: r.get(8)?,
                code: r.get(9)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    for row in entry_rows {
        let id = row.id;
        let e = entry_from_row(row)?;
        journal
            .apply(&e)
            .map_err(|err| corrupt(format!("journal entry {id}: {err}")))?;
    }

    for (i, (row, stored_hash)) in rows.iter().zip(&stored_hashes).enumerate() {
        let op = &journal.ops()[i];
        let p = journal.progress(i);
        let partial = (p.attempts > 0).then(|| join(&op.partial(p.attempts)));
        let agrees = row.state == p.state().as_str()
            && row.attempts == i64::from(p.attempts)
            && row.last_error.as_deref() == p.last_error.map(FailReason::as_str)
            && row.partial == partial
            && *stored_hash == p.hash;
        if !agrees {
            return Err(corrupt(format!(
                "operation {} disagrees with its journal entries",
                op.id
            )));
        }
    }
    if status == PlanStatus::Stopping {
        journal.set_stopping();
    }
    Ok(journal)
}

fn entry_from_row(r: EntryRow) -> Result<Entry, DbError> {
    let from = op_state_from(&r.from)?;
    let to = op_state_from(&r.to)?;
    let bad = || {
        corrupt(format!(
            "journal entry {}: detail does not fit {from} → {to}",
            r.id
        ))
    };
    let detail = if to == OpState::Copying {
        let attempt = r.attempt.ok_or_else(bad)?;
        Detail::Attempt {
            attempt: u32::try_from(attempt).map_err(|_| bad())?,
        }
    } else if from == OpState::Copying && to == OpState::Verifying {
        Detail::Copied {
            hash: unhex(r.hash.as_deref().ok_or_else(bad)?)?,
            size: u64::try_from(r.size.ok_or_else(bad)?).map_err(|_| bad())?,
        }
    } else if to == OpState::Failed {
        Detail::Failed(reason_from(r.error.as_deref().ok_or_else(bad)?, r.code)?)
    } else if r.null {
        Detail::None
    } else {
        return Err(bad());
    };
    Ok(Entry {
        op: r.op,
        from,
        to,
        detail,
    })
}
