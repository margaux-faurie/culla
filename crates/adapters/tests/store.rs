//! The SQLite session store (`culla_adapters::store`) over databases in a temporary folder:
//! create and reopen, migrations, settings, the decision log, plans, every journal state
//! round-tripped, the core's executor running through the store with stops and reopens,
//! fail-closed opens (garbage, foreign, newer, damaged, tampered), uncommitted transactions,
//! the source lock and concurrent writers.
//!
//! Temporary folders live under `std::env::temp_dir()` with a unique name and are removed by
//! [`TempTree`] on drop: the only removal in this file, inside its own temp folder (the lint
//! may be switched off in `crates/*/tests/`, scripts/ci/check_lint_allows.py).

use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use culla_adapters::store::{
    BUSY_TIMEOUT, DbError, LockError, MemberKind, NewGroup, NewMember, Outcome, PlanHeader, PlanId,
    PlanStatus, PlanStore, Recorded, SessionDb, SessionId, SessionOptions, SessionsDir, SourceLock,
    file_key,
};
use culla_core::decisions::{Decisions, EventBody, GroupId, NewEvent, Refused, Verdict, fold};
use culla_core::journal::{
    At, Copied, Detail, Disk, DiskError, End, Entry, FailReason, FileSeen, Halt, Hash, Journal, Op,
    OpId, OpState, PauseReason, RunError, Seen, Store, run,
};
use culla_core::plan::{KeepMode, MemberId, OpKind, Plan, PlannedOp, Root};
use culla_core::preflight::TimeRule;
use culla_core::volume::{Source, SourceKey, VolumeId, VolumeRecord};
use rusqlite::Connection;

/// A uniquely named folder under the system temp folder, removed with everything in it on drop.
struct TempTree(PathBuf);

impl TempTree {
    fn new(test: &str) -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!(
            "culla-store-{test}-{}-{nanos}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn sessions(&self) -> SessionsDir {
        SessionsDir::new(self.0.join("sessions"))
    }
}

impl Drop for TempTree {
    #[allow(clippy::disallowed_methods, reason = "test temp folder only")]
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Writes a new file (never an existing one).
fn write_new(path: &Path, bytes: &[u8]) {
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .unwrap();
    f.write_all(bytes).unwrap();
    f.sync_all().unwrap();
}

/// Copies the database and its WAL, as they are on disk at this instant, into `to` (a crash
/// image: SQLite's recovery sees what a crash would leave).
fn crash_image(db: &Path, to: &Path) -> PathBuf {
    fs::create_dir_all(to).unwrap();
    let name = db.file_name().unwrap().to_str().unwrap().to_owned();
    let target = to.join(&name);
    write_new(&target, &fs::read(db).unwrap());
    let wal = db.with_file_name(format!("{name}-wal"));
    if wal.exists() {
        write_new(&to.join(format!("{name}-wal")), &fs::read(&wal).unwrap());
    }
    target
}

fn card() -> VolumeRecord {
    VolumeRecord {
        id: VolumeId::new(0x1A2B_3C4D),
        fs_name: "exFAT".to_owned(),
        label: Some("NIKON Z6".to_owned()),
        last_mount: Some("E:\\".to_owned()),
        last_guid: None,
    }
}

fn drive() -> VolumeRecord {
    VolumeRecord {
        id: VolumeId::new(0x0BAD_F00D),
        fs_name: "NTFS".to_owned(),
        label: Some("Photos".to_owned()),
        last_mount: Some("D:\\".to_owned()),
        last_guid: None,
    }
}

fn source() -> Source {
    Source::new(card().id, vec!["DCIM".to_owned(), "100NIKON".to_owned()]).unwrap()
}

fn options() -> SessionOptions {
    SessionOptions {
        include_subfolders: true,
        raw_follows: true,
        keep_mode: KeepMode::Move,
        dest: Some((drive(), vec!["Photos".to_owned(), "2026".to_owned()])),
    }
}

fn open(t: &TempTree) -> SessionDb {
    t.sessions().open(&source(), &card()).unwrap()
}

/// A session with `n` groups of `per` members each (a JPEG, then a raw NEF): the group ids and
/// their member ids.
fn session_with_groups(
    db: &SessionDb,
    n: usize,
    per: usize,
) -> (SessionId, Vec<(GroupId, Vec<MemberId>)>) {
    let s = db.start_session(&options()).unwrap();
    let scan = db.begin_scan(s.id).unwrap();
    let mut out = Vec::new();
    for i in 0..n {
        let stem = format!("DSC_{i:04}");
        let g = db
            .add_group(
                s.id,
                scan,
                &NewGroup {
                    folder: Vec::new(),
                    stem: stem.clone(),
                    ambiguous: false,
                    capture_time: None,
                    display_ord: Some(i64::try_from(i).unwrap()),
                },
            )
            .unwrap();
        let mut members = Vec::new();
        for k in 0..per {
            let (kind, ext) = if k == 0 {
                (MemberKind::PrimaryJpeg, "JPG")
            } else {
                (MemberKind::RawNef, "NEF")
            };
            members.push(
                db.add_member(
                    g,
                    scan,
                    &NewMember {
                        kind,
                        rel: vec![format!("{stem}.{ext}")],
                        size: 1000 + u64::try_from(i * 10 + k).unwrap(),
                        mtime_ns: Some(1_700_000_000_000_000_000),
                        present: true,
                    },
                )
                .unwrap(),
            );
        }
        out.push((g, members));
    }
    (s.id, out)
}

fn planned(ord: u32, group: GroupId, member: MemberId, kind: OpKind, action: Verdict) -> PlannedOp {
    let name = format!("F{member}.JPG");
    PlannedOp {
        ord,
        group,
        member,
        action,
        kind,
        src: vec![name.clone()],
        root: if action == Verdict::Keep {
            Root::Dest
        } else {
            Root::Rejected
        },
        dst: vec!["sub".to_owned(), name.clone()],
        dst_key: format!("SUB\\{}", name.to_uppercase()),
        expected_size: 1000 + u64::try_from(member).unwrap(),
        src_mtime_ns: Some(1_700_000_000_000_000_000),
    }
}

/// A plan: one entry per group, every member of the group with that kind and action.
fn plan_of(groups: &[(GroupId, Vec<MemberId>)], spec: &[(OpKind, Verdict)]) -> Plan {
    let mut ops = Vec::new();
    for ((g, members), (kind, action)) in groups.iter().zip(spec) {
        for m in members {
            let ord = u32::try_from(ops.len()).unwrap();
            ops.push(planned(ord, *g, *m, *kind, *action));
        }
    }
    Plan {
        ops,
        ..Plan::default()
    }
}

fn header(session: SessionId) -> PlanHeader {
    header_at(session, 0)
}

/// A plan header built from the decision log up to `upto`.
fn header_at(session: SessionId, upto: i64) -> PlanHeader {
    PlanHeader {
        session,
        decisions_upto_seq: upto,
        keep_mode: KeepMode::Move,
        raw_follows: true,
        dest: Some((drive(), vec!["Photos".to_owned()])),
    }
}

fn entry(op: OpId, from: OpState, to: OpState, detail: Detail) -> Entry {
    Entry {
        op,
        from,
        to,
        detail,
    }
}

fn raw(db_path: &Path) -> Connection {
    Connection::open(db_path).unwrap()
}

#[test]
fn creates_the_database_named_by_key_with_its_settings() {
    let t = TempTree::new("create");
    let db = open(&t);
    let path = t.sessions().database_path(&source().key());
    assert!(path.exists());
    assert_eq!(path.parent().unwrap(), t.sessions().root());
    assert_eq!(db.schema_version().unwrap(), 1);
    drop(db);

    let c = raw(&path);
    let mode: String = c
        .pragma_query_value(None, "journal_mode", |r| r.get(0))
        .unwrap();
    assert_eq!(mode.to_lowercase(), "wal");
    let app: i64 = c
        .pragma_query_value(None, "application_id", |r| r.get(0))
        .unwrap();
    assert_eq!(app, 0x4355_4C4C);
    let migrations: i64 = c
        .query_row("SELECT count(*) FROM schema_migration", [], |r| r.get(0))
        .unwrap();
    assert_eq!(migrations, 1);
    let (serial, rel, key): (i64, String, String) = c
        .query_row(
            "SELECT v.serial, s.rel_path, s.rel_key FROM source s JOIN volume v ON v.id = s.volume_id",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(serial, 0x1A2B_3C4D);
    assert_eq!(rel, "DCIM\\100NIKON");
    assert_eq!(key, "DCIM\\100NIKON");
    // Every edge of the core is seeded, and only those.
    let edges: i64 = c
        .query_row("SELECT count(*) FROM op_transition", [], |r| r.get(0))
        .unwrap();
    let expected: usize = [
        culla_core::journal::Kind::Rename,
        culla_core::journal::Kind::Copy,
        culla_core::journal::Kind::XMove,
        culla_core::journal::Kind::Finish,
    ]
    .iter()
    .map(|k| culla_core::journal::edges(*k).len())
    .sum();
    assert_eq!(usize::try_from(edges).unwrap(), expected);
}

#[test]
fn the_key_ignores_the_drive_letter_and_case_but_not_the_serial() {
    let a = Source::new(card().id, vec!["DCIM".to_owned()]).unwrap();
    let b = Source::new(card().id, vec!["dcim".to_owned()]).unwrap();
    let c = Source::new(VolumeId::new(7), vec!["DCIM".to_owned()]).unwrap();
    assert_eq!(file_key(&a.key()), file_key(&b.key()));
    assert_ne!(file_key(&a.key()), file_key(&c.key()));
    let k = file_key(&a.key());
    assert_eq!(k.len(), 32);
    assert!(
        k.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    );

    // The same card under another letter opens the same database.
    let t = TempTree::new("letter");
    let db = open(&t);
    let (sid, _) = session_with_groups(&db, 1, 1);
    drop(db);
    let mut moved = card();
    moved.last_mount = Some("F:\\".to_owned());
    let db = t.sessions().open(&source(), &moved).unwrap();
    assert_eq!(db.active_session().unwrap().unwrap().id, sid);
}

#[test]
fn reopening_is_idempotent_and_keeps_everything() {
    let t = TempTree::new("reopen");
    let db = open(&t);
    let (sid, groups) = session_with_groups(&db, 3, 1);
    for (g, _) in &groups {
        let r = db
            .record(sid, |d, locked| d.decide(*g, Verdict::Keep, locked))
            .unwrap();
        assert!(matches!(r, Recorded::Appended { .. }));
    }
    let events = db.events(sid).unwrap();
    drop(db);
    for _ in 0..3 {
        let db = open(&t);
        assert_eq!(db.schema_version().unwrap(), 1);
        assert_eq!(db.events(sid).unwrap(), events);
        let s = db.active_session().unwrap().unwrap();
        assert_eq!(s.id, sid);
        assert_eq!(s.keep_mode, KeepMode::Move);
        assert_eq!(
            s.dest,
            Some((drive().id, vec!["Photos".to_owned(), "2026".to_owned()]))
        );
    }
    let c = raw(&t.sessions().database_path(&source().key()));
    let n: i64 = c
        .query_row("SELECT count(*) FROM schema_migration", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 1);
}

#[test]
fn another_source_at_the_same_path_is_refused() {
    let t = TempTree::new("other");
    let path = t.sessions().database_path(&source().key());
    drop(open(&t));
    let other = Source::new(card().id, vec!["DCIM".to_owned(), "101NIKON".to_owned()]).unwrap();
    let err = SessionDb::open_at(&path, &other, &card()).unwrap_err();
    assert!(matches!(err, DbError::OtherSource), "{err}");
    let err = t.sessions().open(&source(), &drive()).unwrap_err();
    assert!(matches!(err, DbError::WrongVolume), "{err}");
}

/// Opening `path` fails with an error `ok` accepts, and leaves the file's bytes as they were.
fn refused_unchanged(path: &Path, ok: impl Fn(&DbError) -> bool) {
    let before = fs::read(path).unwrap();
    let err = SessionDb::open_at(path, &source(), &card()).unwrap_err();
    assert!(ok(&err), "unexpected error: {err}");
    assert_eq!(
        fs::read(path).unwrap(),
        before,
        "a refused file must not change"
    );
    // And again: refusing is stable, nothing was recreated.
    let err = SessionDb::open_at(path, &source(), &card()).unwrap_err();
    assert!(ok(&err), "unexpected error: {err}");
}

#[test]
fn a_file_that_is_not_a_database_fails_closed() {
    let t = TempTree::new("garbage");
    let dir = t.sessions();
    fs::create_dir_all(dir.root()).unwrap();
    let path = dir.database_path(&source().key());
    write_new(&path, &[0x5Au8; 8192]);
    refused_unchanged(&path, |e| matches!(e, DbError::Corrupt(_)));
}

#[test]
fn another_applications_database_is_refused() {
    let t = TempTree::new("foreign");
    let dir = t.sessions();
    fs::create_dir_all(dir.root()).unwrap();
    let path = dir.database_path(&source().key());
    let c = Connection::open(&path).unwrap();
    c.execute_batch("CREATE TABLE notes (body TEXT); INSERT INTO notes VALUES ('hello');")
        .unwrap();
    drop(c);
    refused_unchanged(&path, |e| matches!(e, DbError::NotCulla));
}

#[test]
fn a_newer_schema_is_refused() {
    let t = TempTree::new("newer");
    let path = t.sessions().database_path(&source().key());
    drop(open(&t));
    let c = raw(&path);
    c.pragma_update(None, "user_version", 2).unwrap();
    drop(c);
    refused_unchanged(&path, |e| {
        matches!(
            e,
            DbError::TooNew {
                found: 2,
                supported: 1
            }
        )
    });
}

#[test]
fn damaged_pages_fail_closed() {
    let t = TempTree::new("damaged");
    let path = t.sessions().database_path(&source().key());
    let db = open(&t);
    let (sid, groups) = session_with_groups(&db, 40, 2);
    for (g, _) in &groups {
        db.record(sid, |d, l| d.decide(*g, Verdict::Reject, l))
            .unwrap();
    }
    drop(db);
    // The last connection checkpoints the WAL into the file on close.
    let len = fs::metadata(&path).unwrap().len();
    assert!(len > 3 * 4096, "the database should span several pages");
    let mut f = OpenOptions::new().write(true).open(&path).unwrap();
    f.seek(SeekFrom::Start(4096)).unwrap();
    f.write_all(&vec![0xA5u8; usize::try_from(len - 4096).unwrap()])
        .unwrap();
    f.sync_all().unwrap();
    drop(f);
    refused_unchanged(&path, |e| matches!(e, DbError::Corrupt(_)));
}

#[test]
fn a_tampered_operation_row_fails_closed() {
    let t = TempTree::new("tampered");
    let path = t.sessions().database_path(&source().key());
    let db = open(&t);
    let (sid, groups) = session_with_groups(&db, 1, 1);
    let (plan, _) = db
        .insert_plan(
            &header(sid),
            &plan_of(&groups, &[(OpKind::Rename, Verdict::Reject)]),
        )
        .unwrap();
    drop(db);
    let c = raw(&path);
    // The triggers refuse a state change outside the journal...
    assert!(
        c.execute("UPDATE operation SET state = 'done'", [])
            .is_err()
    );
    assert!(c.execute("DELETE FROM operation", []).is_err());
    // ...and a column they do not guard, changed behind the journal's back, is caught when
    // the journal is read.
    c.execute("UPDATE operation SET last_error = 'lost'", [])
        .unwrap();
    drop(c);
    let db = open(&t);
    let err = db.journal(plan).unwrap_err();
    assert!(matches!(err, DbError::Corrupt(_)), "{err}");
    drop(db);
    // A trigger taken away makes the whole database refused.
    raw(&path)
        .execute_batch("DROP TRIGGER operation_state_guard;")
        .unwrap();
    let err = t.sessions().open(&source(), &card()).unwrap_err();
    assert!(matches!(err, DbError::Corrupt(_)), "{err}");
}

/// A trigger put back with the same name but another body is caught: the whole schema, SQL
/// text included, must be this build's (threat model T14, INV-16).
#[test]
fn a_trigger_with_another_body_fails_closed() {
    let t = TempTree::new("trigger-body");
    let path = t.sessions().database_path(&source().key());
    drop(open(&t));
    raw(&path)
        .execute_batch(
            "DROP TRIGGER journal_no_delete;
             CREATE TRIGGER journal_no_delete BEFORE DELETE ON journal_entry
               WHEN 0 BEGIN SELECT RAISE(ABORT, 'append-only'); END;",
        )
        .unwrap();
    let err = t.sessions().open(&source(), &card()).unwrap_err();
    assert!(matches!(err, DbError::Corrupt(_)), "{err}");
}

/// A stored path is never trusted (threat model T1, T14): an operation whose target has a
/// component that is not a valid Windows name (here `..`) makes its plan refuse to load.
#[test]
fn a_stored_path_that_leaves_its_root_fails_closed() {
    let t = TempTree::new("bad-path");
    let path = t.sessions().database_path(&source().key());
    let db = open(&t);
    let (sid, groups) = session_with_groups(&db, 2, 1);
    let (plan, _) = db
        .insert_plan(
            &header(sid),
            &plan_of(&groups[..1], &[(OpKind::Rename, Verdict::Reject)]),
        )
        .unwrap();
    drop(db);
    raw(&path)
        .execute(
            "INSERT INTO operation (id, plan_id, group_id, member_id, ord, action, kind, src_rel,
               dst_root, dst_rel, dst_key, expected_size)
             VALUES (100, ?1, ?2, ?3, 1, 'reject', 'rename', 'B.JPG', 'rejected',
               '..\\..\\Windows\\B.JPG', 'X', 1)",
            [plan, groups[1].0, groups[1].1[0]],
        )
        .unwrap();
    let db = open(&t);
    let err = db.journal(plan).unwrap_err();
    assert!(matches!(err, DbError::Corrupt(_)), "{err}");
}

/// INV-16: the event log and the journal are append-only, and plans and operations keep what
/// they were built with; the triggers refuse every other change, even from a connection that
/// is not Culla's.
#[test]
fn the_logs_are_append_only_and_plans_fixed() {
    let t = TempTree::new("append-only");
    let path = t.sessions().database_path(&source().key());
    let db = open(&t);
    let lock = t.sessions().lock(&source().key()).unwrap();
    let (sid, groups) = session_with_groups(&db, 1, 1);
    db.record(sid, |d, l| d.decide(groups[0].0, Verdict::Reject, l))
        .unwrap();
    let upto = db.events(sid).unwrap().last().unwrap().seq;
    let (plan, j) = db
        .insert_plan(
            &header_at(sid, upto),
            &plan_of(&groups, &[(OpKind::Rename, Verdict::Reject)]),
        )
        .unwrap();
    let mut ps = db.plan_store(plan, &lock).unwrap();
    ps.confirm().unwrap();
    ps.start().unwrap();
    ps.append(&[entry(
        j.ops()[0].id,
        OpState::Pending,
        OpState::Renaming,
        Detail::None,
    )])
    .unwrap();
    drop(ps);
    drop(db);
    let c = raw(&path);
    for sql in [
        "UPDATE journal_entry SET to_state = 'done'",
        "UPDATE journal_entry SET detail = NULL",
        "DELETE FROM journal_entry",
        "UPDATE decision_event SET verdict = 'keep'",
        "DELETE FROM decision_event",
        "UPDATE operation SET dst_rel = 'elsewhere.JPG'",
        "DELETE FROM operation",
        "UPDATE plan SET src_rel_path = 'elsewhere'",
        "UPDATE plan SET dest_rel_path = 'elsewhere'",
        "UPDATE plan SET keep_mode = 'copy'",
        "UPDATE plan SET decisions_upto_seq = 0",
        "DELETE FROM plan",
        "DELETE FROM op_transition",
    ] {
        assert!(c.execute(sql, []).is_err(), "{sql} must be refused");
    }
    drop(c);
    assert_eq!(open(&t).events(sid).unwrap().len(), 1);
}

/// The bundled SQLite is new enough for RUSTSEC-2026-0459 (3.54), and refuses
/// `load_extension()` (extension loading is never turned on).
#[test]
fn the_bundled_sqlite_is_patched_and_loads_no_extension() {
    assert!(
        rusqlite::version_number() >= 3_054_000,
        "{}",
        rusqlite::version()
    );
    let c = Connection::open_in_memory().unwrap();
    assert!(
        c.query_row("SELECT load_extension('x')", [], |r| r.get::<_, i64>(0))
            .is_err()
    );
}

/// An empty main file is a crashed first open and is set up as new, unless a leftover `-wal`
/// is next to it: then both are refused and left as they are (file-engine §2.2).
#[test]
fn an_empty_file_is_new_unless_a_wal_is_left_next_to_it() {
    let t = TempTree::new("empty");
    let dir = t.sessions();
    fs::create_dir_all(dir.root()).unwrap();
    let path = dir.database_path(&source().key());
    write_new(&path, b"");
    assert_eq!(open(&t).schema_version().unwrap(), 1);

    let t = TempTree::new("empty-wal");
    let dir = t.sessions();
    fs::create_dir_all(dir.root()).unwrap();
    let path = dir.database_path(&source().key());
    write_new(&path, b"");
    let wal = path.with_file_name(format!(
        "{}-wal",
        path.file_name().unwrap().to_str().unwrap()
    ));
    write_new(&wal, &[0x37u8; 4096]);
    let err = SessionDb::open_at(&path, &source(), &card()).unwrap_err();
    assert!(matches!(err, DbError::Corrupt(_)), "{err}");
    assert!(fs::read(&path).unwrap().is_empty());
    assert_eq!(fs::read(&wal).unwrap(), vec![0x37u8; 4096]);
}

/// The read-only check before any write (file-engine §2.2): a refused file with a live
/// `-wal` (written by a connection still open) keeps both files byte for byte.
#[test]
fn a_refused_file_with_a_live_wal_is_left_as_it_is() {
    let t = TempTree::new("live-wal");
    let path = t.sessions().database_path(&source().key());
    let db = open(&t);
    let (sid, groups) = session_with_groups(&db, 3, 1);
    drop(db);
    let c = raw(&path);
    c.execute(
        "INSERT INTO decision_event (session_id, ts, type, group_id, verdict)
         VALUES (?1, 0, 'decided', ?2, 'keep')",
        [sid, groups[0].0],
    )
    .unwrap();
    c.pragma_update(None, "user_version", 9).unwrap();
    let wal = path.with_file_name(format!(
        "{}-wal",
        path.file_name().unwrap().to_str().unwrap()
    ));
    let (main, log) = (fs::read(&path).unwrap(), fs::read(&wal).unwrap());
    assert!(!log.is_empty(), "the write should still be in the -wal");
    let err = SessionDb::open_at(&path, &source(), &card()).unwrap_err();
    assert!(
        matches!(
            err,
            DbError::TooNew {
                found: 9,
                supported: 1
            }
        ),
        "{err}"
    );
    assert_eq!(
        fs::read(&path).unwrap(),
        main,
        "the main file must not change"
    );
    assert_eq!(fs::read(&wal).unwrap(), log, "the -wal must not change");
    drop(c);
}

#[test]
fn an_uncommitted_transaction_is_invisible_after_a_crash() {
    let t = TempTree::new("uncommitted");
    let path = t.sessions().database_path(&source().key());
    let db = open(&t);
    let (sid, groups) = session_with_groups(&db, 2, 1);
    db.record(sid, |d, l| d.decide(groups[0].0, Verdict::Keep, l))
        .unwrap();
    let committed = db.events(sid).unwrap();
    assert_eq!(committed.len(), 1);

    // Another connection starts writing and "crashes" before its commit.
    let c = raw(&path);
    c.execute_batch(&format!(
        "BEGIN IMMEDIATE; INSERT INTO decision_event (session_id, ts, type, group_id, verdict)
         VALUES ({sid}, 0, 'decided', {}, 'reject');",
        groups[1].0
    ))
    .unwrap();
    let image = crash_image(&path, &t.path().join("crash"));
    drop(c); // the connection goes away without COMMIT
    drop(db);

    for p in [&image, &path] {
        let db = SessionDb::open_at(p, &source(), &card()).unwrap();
        assert_eq!(db.events(sid).unwrap(), committed);
    }
}

type Cmd = dyn Fn(&Decisions, &dyn Fn(GroupId) -> bool) -> Result<NewEvent, Refused>;

fn cmd(
    f: impl Fn(&Decisions, &dyn Fn(GroupId) -> bool) -> Result<NewEvent, Refused> + 'static,
) -> Box<Cmd> {
    Box::new(f)
}

#[test]
fn the_decision_log_round_trips_and_matches_the_core_fold() {
    let t = TempTree::new("decisions");
    let db = open(&t);
    let (sid, groups) = session_with_groups(&db, 3, 1);
    let (a, b, c) = (groups[0].0, groups[1].0, groups[2].0);
    let steps: Vec<Box<Cmd>> = vec![
        cmd(move |d, l| d.decide(a, Verdict::Keep, l)),
        cmd(move |d, l| d.decide(b, Verdict::Reject, l)),
        cmd(move |d, l| d.clear(a, l)),
        cmd(|d, l| d.undo(l)),
        cmd(|d, l| d.undo(l)),
        cmd(|d, l| d.redo(l)),
        cmd(move |d, l| d.decide(c, Verdict::Keep, l)),
        cmd(move |d, l| d.reconcile_clear(c, l)),
    ];
    let mut last = None;
    for step in &steps {
        match db.record(sid, |d, l| step(d, l)).unwrap() {
            Recorded::Appended { event, decisions } => {
                assert!(last.is_none_or(|s| event.seq > s));
                assert!(event.ts > 0);
                last = Some(event.seq);
                assert_eq!(*decisions, db.decisions(sid).unwrap());
            }
            Recorded::Refused(r) => panic!("refused: {r}"),
        }
    }
    let events = db.events(sid).unwrap();
    assert_eq!(events.len(), steps.len());
    assert_eq!(fold(&events).unwrap(), db.decisions(sid).unwrap());
    assert!(matches!(
        events.last().unwrap().body,
        EventBody::Cleared { .. }
    ));
    // A refused command appends nothing (INV-17).
    let r = db
        .record(sid, |d, l| d.decide(b, Verdict::Keep, l))
        .unwrap();
    assert_eq!(r, Recorded::Refused(Refused::AlreadyDecided { group: b }));
    assert_eq!(db.events(sid).unwrap(), events);
    // An event for a group of no session is refused by the store.
    let err = db
        .record(sid, |d, l| d.decide(9999, Verdict::Keep, l))
        .unwrap_err();
    assert!(matches!(err, DbError::UnknownGroup(9999)), "{err}");
    assert_eq!(db.events(sid).unwrap(), events);
}

#[test]
fn a_corrupt_decision_log_is_reported_and_never_appended_to() {
    let t = TempTree::new("corrupt-log");
    let path = t.sessions().database_path(&source().key());
    let db = open(&t);
    let (sid, groups) = session_with_groups(&db, 2, 1);
    let g = groups[0].0;
    db.record(sid, |d, l| d.decide(g, Verdict::Keep, l))
        .unwrap();
    // A second `decided` on a decided group passes the table's checks but not the fold.
    raw(&path)
        .execute(
            "INSERT INTO decision_event (session_id, ts, type, group_id, verdict)
             VALUES (?1, 0, 'decided', ?2, 'reject')",
            [sid, g],
        )
        .unwrap();
    let before = db.events(sid).unwrap();
    assert!(matches!(db.decisions(sid), Err(DbError::CorruptLog(_))));
    let other = groups[1].0;
    let err = db
        .record(sid, |d, l| d.decide(other, Verdict::Keep, l))
        .unwrap_err();
    assert!(matches!(err, DbError::CorruptLog(_)), "{err}");
    assert_eq!(db.events(sid).unwrap(), before);
}

#[test]
fn start_fresh_archives_and_waits_for_an_open_plan() {
    let t = TempTree::new("fresh");
    let db = open(&t);
    let lock = t.sessions().lock(&source().key()).unwrap();
    let (first, groups) = session_with_groups(&db, 1, 1);
    let (plan, _) = db
        .insert_plan(
            &header(first),
            &plan_of(&groups, &[(OpKind::Rename, Verdict::Reject)]),
        )
        .unwrap();
    db.plan_store(plan, &lock).unwrap().confirm().unwrap();
    assert_eq!(db.open_plans().unwrap(), vec![plan]);
    let err = db.start_session(&options()).unwrap_err();
    assert!(matches!(err, DbError::PlanOpen), "{err}");
    assert_eq!(db.active_session().unwrap().unwrap().id, first);

    let mut ps = db.plan_store(plan, &lock).unwrap();
    assert_eq!(ps.start().unwrap(), PlanStatus::Applying);
    let mut j = db.journal(plan).unwrap();
    ps.close(&mut j, Outcome::Completed).unwrap();
    let second = db.start_session(&options()).unwrap();
    assert_ne!(second.id, first);
    assert!(!db.session(first).unwrap().active);
    assert!(db.session(second.id).unwrap().active);
}

/// INV-04: "Start fresh" leaves no draft of the archived session that could still be
/// confirmed; a draft forced back by another connection is refused as archived.
#[test]
fn start_fresh_supersedes_the_archived_sessions_drafts() {
    let t = TempTree::new("fresh-draft");
    let path = t.sessions().database_path(&source().key());
    let db = open(&t);
    let lock = t.sessions().lock(&source().key()).unwrap();
    let (first, groups) = session_with_groups(&db, 1, 1);
    let (draft, _) = db
        .insert_plan(
            &header(first),
            &plan_of(&groups, &[(OpKind::Rename, Verdict::Reject)]),
        )
        .unwrap();
    db.start_session(&options()).unwrap();
    assert_eq!(db.plan_info(draft).unwrap().status, PlanStatus::Superseded);
    let mut ps = db.plan_store(draft, &lock).unwrap();
    assert!(matches!(
        ps.confirm(),
        Err(DbError::PlanStatus {
            status: PlanStatus::Superseded,
            ..
        })
    ));
    raw(&path)
        .execute("UPDATE plan SET status = 'draft' WHERE id = ?1", [draft])
        .unwrap();
    assert!(matches!(ps.confirm(), Err(DbError::SessionArchived)));
    assert_eq!(ps.status().unwrap(), PlanStatus::Draft);
}

/// INV-04: a plan is confirmed only if it was built from the whole decision log; a decision
/// made after it was built makes it stale.
#[test]
fn a_plan_built_from_stale_decisions_is_refused() {
    let t = TempTree::new("stale");
    let db = open(&t);
    let lock = t.sessions().lock(&source().key()).unwrap();
    let (sid, groups) = session_with_groups(&db, 2, 1);
    let p = plan_of(&groups[..1], &[(OpKind::Rename, Verdict::Reject)]);
    db.record(sid, |d, l| d.decide(groups[0].0, Verdict::Reject, l))
        .unwrap();
    let first = db.events(sid).unwrap()[0].seq;
    let (plan, _) = db.insert_plan(&header_at(sid, first), &p).unwrap();
    // The user decides once more before confirming.
    db.record(sid, |d, l| d.decide(groups[1].0, Verdict::Keep, l))
        .unwrap();
    let last = db.events(sid).unwrap()[1].seq;
    let mut ps = db.plan_store(plan, &lock).unwrap();
    let err = ps.confirm().unwrap_err();
    assert!(
        matches!(err, DbError::StaleDecisions { plan: pl, log: lg } if pl == first && lg == last),
        "{err}"
    );
    assert_eq!(ps.status().unwrap(), PlanStatus::Draft);
    // A plan with no decision at all against a log that has some is stale too.
    let (zero, _) = db.insert_plan(&header(sid), &p).unwrap();
    assert!(matches!(
        db.plan_store(zero, &lock).unwrap().confirm(),
        Err(DbError::StaleDecisions { plan: 0, .. })
    ));
    // Rebuilt from the whole log, it confirms, and the older drafts are superseded.
    let (fresh, _) = db.insert_plan(&header_at(sid, last), &p).unwrap();
    db.plan_store(fresh, &lock).unwrap().confirm().unwrap();
    assert_eq!(db.plan_info(fresh).unwrap().status, PlanStatus::Confirmed);
    assert_eq!(db.plan_info(plan).unwrap().status, PlanStatus::Superseded);
    assert_eq!(db.plan_info(zero).unwrap().status, PlanStatus::Superseded);
}

#[test]
fn plan_status_changes_follow_the_plan_states() {
    let t = TempTree::new("status");
    let db = open(&t);
    let lock = t.sessions().lock(&source().key()).unwrap();
    let (sid, groups) = session_with_groups(&db, 2, 1);
    let p = plan_of(&groups, &[(OpKind::Rename, Verdict::Reject); 2]);
    let (old, _) = db.insert_plan(&header(sid), &p).unwrap();
    let (a, _) = db.insert_plan(&header(sid), &p).unwrap();
    let mut po = db.plan_store(old, &lock).unwrap();
    let mut pa = db.plan_store(a, &lock).unwrap();
    // A draft cannot start; only the newest draft is confirmed (INV-04), and confirming it
    // supersedes the others.
    assert!(matches!(pa.start(), Err(DbError::PlanStatus { .. })));
    assert!(matches!(po.confirm(), Err(DbError::NotNewestDraft)));
    pa.confirm().unwrap();
    assert_eq!(po.status().unwrap(), PlanStatus::Superseded);
    // Only one plan of a session is open.
    let (b, _) = db.insert_plan(&header(sid), &p).unwrap();
    let mut pb = db.plan_store(b, &lock).unwrap();
    assert!(matches!(pb.confirm(), Err(DbError::PlanOpen)));
    pb.supersede().unwrap();
    assert_eq!(pb.status().unwrap(), PlanStatus::Superseded);
    // Groups in an open plan are locked.
    assert_eq!(
        db.locked_groups(sid).unwrap(),
        groups.iter().map(|g| g.0).collect::<BTreeSet<_>>()
    );
    let r = db
        .record(sid, |d, l| d.decide(groups[0].0, Verdict::Keep, l))
        .unwrap();
    assert_eq!(r, Recorded::Refused(Refused::Locked { group: groups[0].0 }));

    assert_eq!(pa.start().unwrap(), PlanStatus::Applying);
    assert_eq!(pa.interrupt().unwrap(), PlanStatus::Interrupted);
    assert_eq!(pa.start().unwrap(), PlanStatus::Applying);
    assert_eq!(
        pa.pause(PauseReason::VolumeLost).unwrap(),
        PlanStatus::Paused
    );
    assert_eq!(
        db.plan_info(a).unwrap().pause_reason.as_deref(),
        Some("volume_lost")
    );
    assert_eq!(pa.start().unwrap(), PlanStatus::Applying);
    assert_eq!(db.plan_info(a).unwrap().pause_reason, None);
    // A stop is recorded once and every later start stays stopping.
    pa.stop().unwrap();
    assert_eq!(pa.status().unwrap(), PlanStatus::Stopping);
    assert!(db.journal(a).unwrap().stopping());
    assert_eq!(pa.start().unwrap(), PlanStatus::Stopping);
    assert_eq!(pa.interrupt().unwrap(), PlanStatus::Stopping);
    assert_eq!(
        pa.pause(PauseReason::DiskFull).unwrap(),
        PlanStatus::Stopping
    );
    let mut j = db.journal(a).unwrap();
    assert!(matches!(
        pa.close(&mut j, Outcome::Completed),
        Err(DbError::PlanStatus { .. })
    ));
    pa.close(&mut j, Outcome::Cancelled).unwrap();
    assert_eq!(pa.status().unwrap(), PlanStatus::Cancelled);
    assert!(db.open_plans().unwrap().is_empty());
    assert!(db.locked_groups(sid).unwrap().is_empty());
    assert!(pa.stop().is_err());
}

/// INV-03 (§5.4, §9.1): the journal is written only while the plan runs (`applying` or
/// `stopping`); a draft, a confirmed plan not started, a paused or interrupted plan and a
/// closed plan get no entry, checked in the append's own transaction.
#[test]
fn the_journal_is_written_only_while_the_plan_runs() {
    let t = TempTree::new("append-status");
    let db = open(&t);
    let lock = t.sessions().lock(&source().key()).unwrap();
    let (sid, groups) = session_with_groups(&db, 1, 1);
    let (plan, j) = db
        .insert_plan(
            &header(sid),
            &plan_of(&groups, &[(OpKind::Rename, Verdict::Reject)]),
        )
        .unwrap();
    let op = j.ops()[0].id;
    let mut ps = db.plan_store(plan, &lock).unwrap();
    fn refused(ps: &mut PlanStore<'_>, e: Entry, status: PlanStatus) {
        assert!(ps.append(&[e]).is_err());
        assert!(
            matches!(ps.take_error(), Some(DbError::PlanStatus { status: s, .. }) if s == status),
            "expected a refusal in {status:?}"
        );
    }
    let intent = entry(op, OpState::Pending, OpState::Renaming, Detail::None);
    refused(&mut ps, intent.clone(), PlanStatus::Draft);
    ps.confirm().unwrap();
    refused(&mut ps, intent.clone(), PlanStatus::Confirmed);
    ps.start().unwrap();
    ps.pause(PauseReason::User).unwrap();
    refused(&mut ps, intent.clone(), PlanStatus::Paused);
    ps.start().unwrap();
    ps.interrupt().unwrap();
    refused(&mut ps, intent.clone(), PlanStatus::Interrupted);
    ps.start().unwrap();
    ps.append(&[intent]).unwrap();
    ps.append(&[entry(
        op,
        OpState::Renaming,
        OpState::Committed,
        Detail::None,
    )])
    .unwrap();
    let mut live = db.journal(plan).unwrap();
    ps.close(&mut live, Outcome::Completed).unwrap();
    refused(
        &mut ps,
        entry(op, OpState::Done, OpState::Pending, Detail::None),
        PlanStatus::Completed,
    );
    assert_eq!(db.journal(plan).unwrap().progress(0).state(), OpState::Done);
}

/// Appends `e` through the store and to the live journal, then checks that the journal read
/// back from the database equals the live one.
fn step(
    db: &SessionDb,
    store: &mut impl Store,
    plan: PlanId,
    live: &mut Journal,
    e: Entry,
    seen: &mut BTreeSet<OpState>,
) {
    live.check(&e).unwrap();
    store.append(std::slice::from_ref(&e)).unwrap();
    live.apply(&e).unwrap();
    seen.insert(e.to);
    assert_eq!(&db.journal(plan).unwrap(), live);
}

#[test]
fn every_journal_state_round_trips() {
    use OpState::{
        Committed, CopiedSourceKept, Copying, Done, Failed, Pending, Renaming, SourceRemoved,
        Verifying,
    };
    let t = TempTree::new("states");
    let db = open(&t);
    let lock = t.sessions().lock(&source().key()).unwrap();
    let (sid, groups) = session_with_groups(&db, 5, 1);
    let p = plan_of(
        &groups,
        &[
            (OpKind::Rename, Verdict::Reject),
            (OpKind::XMove, Verdict::Keep),
            (OpKind::XMove, Verdict::Keep),
            (OpKind::XMove, Verdict::Keep),
            (OpKind::Copy, Verdict::Reject),
        ],
    );
    let (plan, mut live) = db.insert_plan(&header(sid), &p).unwrap();
    assert_eq!(db.journal(plan).unwrap(), live);
    let ids: Vec<OpId> = live.ops().iter().map(|o| o.id).collect();
    let (r, x1, x2, x3, cp) = (ids[0], ids[1], ids[2], ids[3], ids[4]);
    let mut ps = db.plan_store(plan, &lock).unwrap();
    ps.confirm().unwrap();
    ps.start().unwrap();
    let h1: Hash = [0x11; 32];
    let h2: Hash = [0xEE; 32];
    let size = |id: OpId| live.get(id).unwrap().0.expected_size;
    let (sx1, sx2, scp) = (size(x1), size(x2), size(cp));
    let mut seen = BTreeSet::from([Pending]);
    let script = vec![
        entry(r, Pending, Renaming, Detail::None),
        entry(r, Renaming, Committed, Detail::None),
        entry(x1, Pending, Copying, Detail::Attempt { attempt: 1 }),
        entry(
            x1,
            Copying,
            Verifying,
            Detail::Copied {
                hash: h1,
                size: sx1,
            },
        ),
        entry(x1, Verifying, Committed, Detail::None),
        entry(x1, Committed, SourceRemoved, Detail::None),
        entry(x1, SourceRemoved, Done, Detail::None),
        entry(x2, Pending, Copying, Detail::Attempt { attempt: 1 }),
        entry(x2, Copying, Pending, Detail::None),
        entry(x2, Pending, Copying, Detail::Attempt { attempt: 2 }),
        entry(
            x2,
            Copying,
            Verifying,
            Detail::Copied {
                hash: h2,
                size: sx2,
            },
        ),
        entry(x2, Verifying, Committed, Detail::None),
        entry(x2, Committed, CopiedSourceKept, Detail::None),
        entry(x3, Pending, Copying, Detail::Attempt { attempt: 1 }),
        entry(x3, Copying, Failed, Detail::Failed(FailReason::Io(1117))),
        entry(cp, Pending, Copying, Detail::Attempt { attempt: 1 }),
        entry(
            cp,
            Copying,
            Verifying,
            Detail::Copied {
                hash: h1,
                size: scp,
            },
        ),
        entry(
            cp,
            Verifying,
            Failed,
            Detail::Failed(FailReason::VerifyMismatch),
        ),
        entry(cp, Failed, Pending, Detail::None),
        entry(
            cp,
            Pending,
            Failed,
            Detail::Failed(FailReason::SourceMissing),
        ),
    ];
    for e in script {
        step(&db, &mut ps, plan, &mut live, e, &mut seen);
    }
    // The held rename is journaled `done` when the plan closes, in the same transaction.
    ps.close(&mut live, Outcome::Completed).unwrap();
    seen.insert(Done);
    assert_eq!(db.journal(plan).unwrap(), live);
    assert_eq!(seen, OpState::ALL.into_iter().collect::<BTreeSet<_>>());

    // Derived columns as file-engine §2.3 names them.
    drop(ps);
    let c = raw(&t.sessions().database_path(&source().key()));
    let (attempts, partial, hash): (i64, String, Vec<u8>) = c
        .query_row(
            "SELECT attempts, partial_rel, hash FROM operation WHERE id = ?1",
            [x2],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(attempts, 2);
    assert_eq!(
        partial,
        format!("sub\\F{}.JPG.{x2}-2.culla-partial", groups[2].1[0])
    );
    assert_eq!(hash, h2.to_vec());
    let (err, detail): (String, String) = c
        .query_row(
            "SELECT o.last_error, j.detail FROM operation o JOIN journal_entry j ON j.op_id = o.id
             WHERE o.id = ?1 AND j.to_state = 'failed'",
            [x3],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(err, "io");
    assert!(detail.contains("1117"), "{detail}");
}

#[test]
fn a_batch_is_all_or_nothing_and_illegal_entries_are_refused() {
    let t = TempTree::new("batch");
    let db = open(&t);
    let lock = t.sessions().lock(&source().key()).unwrap();
    let (sid, groups) = session_with_groups(&db, 2, 1);
    let p = plan_of(&groups, &[(OpKind::Rename, Verdict::Reject); 2]);
    let (plan, j) = db.insert_plan(&header(sid), &p).unwrap();
    let (a, b) = (j.ops()[0].id, j.ops()[1].id);
    let mut ps = db.plan_store(plan, &lock).unwrap();
    ps.confirm().unwrap();
    ps.start().unwrap();
    let ok = entry(a, OpState::Pending, OpState::Renaming, Detail::None);
    let illegal = entry(b, OpState::Pending, OpState::Done, Detail::None);
    assert!(ps.append(&[ok.clone(), illegal]).is_err());
    assert!(matches!(ps.take_error(), Some(DbError::Sqlite(_))));
    assert_eq!(db.journal(plan).unwrap(), j, "nothing of the batch is kept");
    // Not from the current state.
    let stale = entry(a, OpState::Renaming, OpState::Committed, Detail::None);
    assert!(ps.append(&[stale]).is_err());
    // An operation of no plan of this store.
    assert!(
        ps.append(&[entry(
            9999,
            OpState::Pending,
            OpState::Renaming,
            Detail::None
        )])
        .is_err()
    );
    assert!(matches!(ps.take_error(), Some(DbError::UnknownOp(9999))));
    ps.append(&[ok]).unwrap();
    assert_eq!(
        db.journal(plan).unwrap().get(a).unwrap().1.state(),
        OpState::Renaming
    );
}

/// INV-23: at most one holder of a source's lock; plan status changes and journal writes
/// need this source's lock.
#[test]
fn the_source_lock_is_exclusive_and_required() {
    let t = TempTree::new("lock");
    let dir = t.sessions();
    let key = source().key();
    let held = dir.lock(&key).unwrap();
    assert!(matches!(dir.lock(&key), Err(LockError::Busy)));
    let other_key = SourceKey {
        serial: 1,
        rel_key: String::new(),
    };
    let other = dir.lock(&other_key).unwrap();
    drop(held);
    let again = dir.lock(&key).unwrap();
    assert_eq!(again.key(), &key);
    assert!(again.path().exists());

    let db = open(&t);
    let (sid, groups) = session_with_groups(&db, 1, 1);
    let (plan, _) = db
        .insert_plan(
            &header(sid),
            &plan_of(&groups, &[(OpKind::Rename, Verdict::Reject)]),
        )
        .unwrap();
    assert!(matches!(
        db.plan_store(plan, &other),
        Err(DbError::WrongLock)
    ));
    assert!(db.plan_store(plan, &again).is_ok());
    assert!(matches!(
        db.plan_store(plan + 1, &again),
        Err(DbError::UnknownPlan(_))
    ));
}

#[test]
fn concurrent_writers_are_serialized() {
    let t = TempTree::new("concurrent");
    let db = open(&t);
    let (sid, groups) = session_with_groups(&db, 41, 1);
    let ids: Vec<GroupId> = groups.iter().map(|g| g.0).collect();
    let contested = ids[40];
    let dir = t.sessions();
    let won: usize = std::thread::scope(|s| {
        let handles: Vec<_> = [&ids[..20], &ids[20..40]]
            .into_iter()
            .map(|mine| {
                let dir = dir.clone();
                s.spawn(move || {
                    let db = dir.open(&source(), &card()).unwrap();
                    for g in mine {
                        let r = db
                            .record(sid, |d, l| d.decide(*g, Verdict::Keep, l))
                            .unwrap();
                        assert!(matches!(r, Recorded::Appended { .. }));
                    }
                    let r = db
                        .record(sid, |d, l| d.decide(contested, Verdict::Reject, l))
                        .unwrap();
                    usize::from(matches!(r, Recorded::Appended { .. }))
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).sum()
    });
    assert_eq!(won, 1, "exactly one writer decides the contested group");
    let events = db.events(sid).unwrap();
    assert_eq!(events.len(), 41);
    assert!(events.windows(2).all(|w| w[0].seq < w[1].seq));
    assert_eq!(db.decisions(sid).unwrap().decided().count(), 41);
}

#[test]
fn a_held_write_lock_makes_an_append_fail_then_the_store_carries_on() {
    let t = TempTree::new("busy");
    let path = t.sessions().database_path(&source().key());
    let db = open(&t);
    let lock = t.sessions().lock(&source().key()).unwrap();
    let (sid, groups) = session_with_groups(&db, 1, 1);
    let (plan, j) = db
        .insert_plan(
            &header(sid),
            &plan_of(&groups, &[(OpKind::Rename, Verdict::Reject)]),
        )
        .unwrap();
    let op = j.ops()[0].id;
    let mut ps = db.plan_store(plan, &lock).unwrap();
    ps.confirm().unwrap();
    ps.start().unwrap();
    let c = raw(&path);
    c.execute_batch("BEGIN IMMEDIATE").unwrap();
    let start = std::time::Instant::now();
    let e = entry(op, OpState::Pending, OpState::Renaming, Detail::None);
    assert!(ps.append(std::slice::from_ref(&e)).is_err());
    assert!(start.elapsed() >= BUSY_TIMEOUT / 2, "it waits for the lock");
    assert!(matches!(ps.take_error(), Some(DbError::Busy)));
    c.execute_batch("ROLLBACK").unwrap();
    ps.append(std::slice::from_ref(&e)).unwrap();
    assert_eq!(
        db.journal(plan).unwrap().get(op).unwrap().1.state(),
        OpState::Renaming
    );
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Loc {
    Src,
    Dst,
    Partial(Vec<String>),
}

/// A disk call, for the crash checks.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Call {
    Look,
    Rename,
    Copy(Vec<String>),
    Verify,
    Commit,
    RemoveSource,
    RemovePartial,
}

/// A crash at disk call `at` (from 1): the database and its `-wal` are copied as they are at
/// that instant (`image`), the call's effect happens or not (`applied`), and the run ends
/// there, before anything more is journaled.
struct Crash {
    at: usize,
    applied: bool,
    db: PathBuf,
    image_dir: PathBuf,
    plan: PlanId,
    image: Option<PathBuf>,
}

/// A disk where every operation has its own files and all steps succeed. The call `fail_at`
/// (from 1) reports the volume lost (the run pauses; nothing changes at that call); `crash`
/// cuts the run as above; `block_at` makes another connection take the database's write lock
/// at that call and hold it (`blocker`), so the next journal append fails.
struct ToyDisk {
    files: BTreeSet<(OpId, Loc)>,
    calls: usize,
    fail_at: Option<usize>,
    crash: Option<Crash>,
    block_at: Option<(usize, PathBuf)>,
    blocker: Option<Connection>,
}

impl ToyDisk {
    fn new(ops: &[Op]) -> Self {
        Self {
            files: ops.iter().map(|o| (o.id, Loc::Src)).collect(),
            calls: 0,
            fail_at: None,
            crash: None,
            block_at: None,
            blocker: None,
        }
    }
}

fn hash_of(op: &Op) -> Hash {
    [u8::try_from(op.id % 251).unwrap(); 32]
}

fn seen_file(op: &Op) -> FileSeen {
    FileSeen {
        file: true,
        size: op.expected_size,
        mtime_ns: op.src_mtime_ns,
    }
}

/// INV-13, write-ahead (file-engine §2.2, §9.2): the crash image taken inside a disk step
/// already holds the entry that names the step (the intent before a rename or a copy, H1
/// before the verify and the commit, the removed operation's own commit before a source
/// removal), so the journal is durable before the step can change the disk. That every member
/// of the group is committed first (INV-12) is asserted by the core's fake, not here.
fn assert_write_ahead(image: &Path, plan: PlanId, op: &Op, call: &Call) {
    let db = SessionDb::open_at(image, &source(), &card()).unwrap();
    let j = db.journal(plan).unwrap();
    let (_, p) = j.get(op.id).unwrap();
    let st = p.state();
    let ok = match call {
        Call::Look | Call::RemovePartial => true,
        Call::Rename => st == OpState::Renaming,
        Call::Copy(partial) => {
            st == OpState::Copying && p.attempts > 0 && *partial == op.partial(p.attempts)
        }
        Call::Verify => st == OpState::Verifying && p.hash.is_some(),
        Call::Commit => {
            matches!(
                st,
                OpState::Verifying | OpState::Committed | OpState::SourceRemoved
            ) && p.hash.is_some()
        }
        Call::RemoveSource => matches!(st, OpState::Committed | OpState::SourceRemoved),
    };
    assert!(
        ok,
        "{call:?} of operation {} found {st} in the crash image",
        op.id
    );
}

impl ToyDisk {
    /// Counts a call. `Ok(true)`: the crash is now, after the call's effect.
    fn tick(&mut self, op: &Op, call: Call) -> Result<bool, DiskError> {
        self.calls += 1;
        if Some(self.calls) == self.fail_at {
            return Err(DiskError::VolumeLost);
        }
        if let Some((at, db)) = &self.block_at
            && *at == self.calls
        {
            let c = raw(db);
            c.execute_batch("BEGIN IMMEDIATE").unwrap();
            self.blocker = Some(c);
        }
        if let Some(c) = self.crash.as_mut()
            && c.at == self.calls
        {
            let image = crash_image(&c.db, &c.image_dir);
            assert_write_ahead(&image, c.plan, op, &call);
            c.image = Some(image);
            return if c.applied {
                Ok(true)
            } else {
                Err(DiskError::VolumeLost)
            };
        }
        Ok(false)
    }

    /// After a call's effect: the crash, if it is now.
    fn done(crash_now: bool) -> Result<(), DiskError> {
        if crash_now {
            Err(DiskError::VolumeLost)
        } else {
            Ok(())
        }
    }

    fn has(&self, op: &Op, loc: Loc) -> bool {
        self.files.contains(&(op.id, loc))
    }

    fn put(&mut self, op: &Op, loc: Loc) {
        self.files.insert((op.id, loc));
    }

    fn take(&mut self, op: &Op, loc: Loc) {
        self.files.remove(&(op.id, loc));
    }
}

impl Disk for ToyDisk {
    fn probe(&mut self, op: &Op, partials: &[Vec<String>]) -> Result<Seen, DiskError> {
        Self::done(self.tick(op, Call::Look)?)?;
        Ok(Seen {
            rule: TimeRule::Exact,
            source: self.has(op, Loc::Src).then(|| seen_file(op)),
            target: self.has(op, Loc::Dst).then(|| seen_file(op)),
            partials: partials
                .iter()
                .map(|p| self.has(op, Loc::Partial(p.clone())))
                .collect(),
        })
    }

    fn matches(&mut self, op: &Op, at: At<'_>, hash: &Hash) -> Result<bool, DiskError> {
        Self::done(self.tick(op, Call::Look)?)?;
        let present = match at {
            At::Partial(p) => self.has(op, Loc::Partial(p.to_vec())),
            At::Target => self.has(op, Loc::Dst),
        };
        Ok(present && *hash == hash_of(op))
    }

    fn rename(&mut self, op: &Op) -> Result<(), DiskError> {
        let now = self.tick(op, Call::Rename)?;
        if self.has(op, Loc::Dst) {
            return Err(DiskError::Exists);
        }
        self.take(op, Loc::Src);
        self.put(op, Loc::Dst);
        Self::done(now)
    }

    fn copy(&mut self, op: &Op, partial: &[String]) -> Result<Copied, DiskError> {
        let now = self.tick(op, Call::Copy(partial.to_vec()))?;
        if self.has(op, Loc::Partial(partial.to_vec())) {
            return Err(DiskError::Exists);
        }
        self.put(op, Loc::Partial(partial.to_vec()));
        Self::done(now)?;
        Ok(Copied {
            hash: hash_of(op),
            size: op.expected_size,
        })
    }

    fn verify(&mut self, op: &Op, partial: &[String], hash: &Hash) -> Result<bool, DiskError> {
        Self::done(self.tick(op, Call::Verify)?)?;
        Ok(self.has(op, Loc::Partial(partial.to_vec()))
            && self.has(op, Loc::Src)
            && *hash == hash_of(op))
    }

    fn commit(&mut self, op: &Op, partial: &[String]) -> Result<(), DiskError> {
        let now = self.tick(op, Call::Commit)?;
        if self.has(op, Loc::Dst) {
            return Err(DiskError::Exists);
        }
        self.take(op, Loc::Partial(partial.to_vec()));
        self.put(op, Loc::Dst);
        Self::done(now)
    }

    fn prove(&mut self, op: &Op, hash: &Hash) -> Result<bool, DiskError> {
        Self::done(self.tick(op, Call::Look)?)?;
        Ok(self.has(op, Loc::Src) && self.has(op, Loc::Dst) && *hash == hash_of(op))
    }

    fn remove_source(&mut self, op: &Op) -> Result<(), DiskError> {
        let now = self.tick(op, Call::RemoveSource)?;
        self.take(op, Loc::Src);
        Self::done(now)
    }

    fn remove_partial(&mut self, op: &Op, partial: &[String]) -> Result<(), DiskError> {
        let now = self.tick(op, Call::RemovePartial)?;
        self.take(op, Loc::Partial(partial.to_vec()));
        Self::done(now)
    }

    fn flush_target(&mut self, op: &Op) -> Result<(), DiskError> {
        Self::done(self.tick(op, Call::Look)?)
    }

    fn flush_dirs(&mut self, op: &Op) -> Result<(), DiskError> {
        Self::done(self.tick(op, Call::Look)?)
    }

    fn release(&mut self, _op: &Op) {}
}

/// The executor test's plan: a cross-volume move, a reject, a copy and another move, two
/// files each. Confirmed, not started.
fn executor_plan(t: &TempTree, lock: &SourceLock) -> (SessionId, Vec<GroupId>, PlanId, Vec<Op>) {
    let db = open(t);
    let (sid, groups) = session_with_groups(&db, 4, 2);
    let p = plan_of(
        &groups,
        &[
            (OpKind::XMove, Verdict::Keep),
            (OpKind::Rename, Verdict::Reject),
            (OpKind::Copy, Verdict::Keep),
            (OpKind::XMove, Verdict::Keep),
        ],
    );
    let (plan, j) = db.insert_plan(&header(sid), &p).unwrap();
    db.plan_store(plan, lock).unwrap().confirm().unwrap();
    (
        sid,
        groups.iter().map(|g| g.0).collect(),
        plan,
        j.ops().to_vec(),
    )
}

/// INV-14: the end state of an uninterrupted apply: every operation `done`, a copy at both
/// places, a move and a reject at the target only, no partial left.
fn assert_end_state(j: &Journal, disk: &ToyDisk) {
    for (i, op) in j.ops().iter().enumerate() {
        assert_eq!(j.progress(i).state(), OpState::Done, "operation {}", op.id);
        let at: BTreeSet<Loc> = disk
            .files
            .iter()
            .filter(|(id, _)| *id == op.id)
            .map(|(_, l)| l.clone())
            .collect();
        let expected = match op.kind {
            culla_core::journal::Kind::Copy => BTreeSet::from([Loc::Src, Loc::Dst]),
            _ => BTreeSet::from([Loc::Dst]),
        };
        assert_eq!(at, expected, "operation {}", op.id);
    }
}

/// The launch after a crash (file-engine §10.1): the plan is found `applying`, set
/// `interrupted`, started again and rolled forward to the end, then closed.
fn launch_and_finish(
    db: &SessionDb,
    lock: &SourceLock,
    plan: PlanId,
    disk: &mut ToyDisk,
) -> Journal {
    let mut ps = db.plan_store(plan, lock).unwrap();
    assert_eq!(ps.status().unwrap(), PlanStatus::Applying, "found applying");
    assert_eq!(ps.interrupt().unwrap(), PlanStatus::Interrupted);
    assert_eq!(ps.start().unwrap(), PlanStatus::Applying);
    let mut j = db.journal(plan).unwrap();
    disk.calls = 0;
    disk.fail_at = None;
    disk.crash = None;
    disk.block_at = None;
    assert_eq!(
        run(&mut j, disk, &mut ps, &mut || None).unwrap(),
        End::Finished
    );
    ps.close(&mut j, Outcome::Completed).unwrap();
    assert_eq!(db.journal(plan).unwrap().ops(), j.ops());
    j
}

/// INV-13, INV-14: the run is cut at every disk call in turn, with the call's effect lost or
/// done, and nothing recorded after it (no pause: the plan stays `applying`, as after a
/// crash). The crash image taken inside the call holds the step's write-ahead entry; the
/// launch from that image rolls the plan forward to the uninterrupted end state.
#[test]
fn a_crash_at_any_disk_call_rolls_forward_from_the_crash_image() {
    let mut cut = 0;
    for applied in [false, true] {
        for at in 1.. {
            let t = TempTree::new("crash");
            let lock = t.sessions().lock(&source().key()).unwrap();
            let (_, _, plan, ops) = executor_plan(&t, &lock);
            let path = t.sessions().database_path(&source().key());
            let mut disk = ToyDisk::new(&ops);
            disk.crash = Some(Crash {
                at,
                applied,
                db: path.clone(),
                image_dir: t.path().join("image"),
                plan,
                image: None,
            });
            let image = {
                let db = open(&t);
                let mut j = db.journal(plan).unwrap();
                let mut ps = db.plan_store(plan, &lock).unwrap();
                ps.start().unwrap();
                let end = run(&mut j, &mut disk, &mut ps, &mut || None).unwrap();
                match disk.crash.take().and_then(|c| c.image) {
                    Some(image) => {
                        assert_eq!(end, End::Paused(PauseReason::VolumeLost));
                        image
                    }
                    None => {
                        assert_eq!(end, End::Finished);
                        break;
                    }
                }
            };
            cut += 1;
            let db = SessionDb::open_at(&image, &source(), &card()).unwrap();
            let j = launch_and_finish(&db, &lock, plan, &mut disk);
            assert_end_state(&j, &disk);
        }
    }
    assert!(cut > 40, "every call should have been cut ({cut})");
}

/// A journal write that fails mid-run (another connection holds the write lock past the busy
/// timeout) stops the run with `RunError::Store`; the stored journal is the live one without
/// the refused entry, and the launch after it rolls forward to the end state.
#[test]
fn a_journal_write_that_fails_mid_run_stops_and_resumes() {
    let t = TempTree::new("store-fails");
    let lock = t.sessions().lock(&source().key()).unwrap();
    let (_, _, plan, ops) = executor_plan(&t, &lock);
    let path = t.sessions().database_path(&source().key());
    let mut disk = ToyDisk::new(&ops);
    disk.block_at = Some((7, path));
    let db = open(&t);
    let mut j = db.journal(plan).unwrap();
    {
        let mut ps = db.plan_store(plan, &lock).unwrap();
        ps.start().unwrap();
        let err = run(&mut j, &mut disk, &mut ps, &mut || None).unwrap_err();
        assert!(matches!(err, RunError::Store(_)), "{err}");
        assert!(matches!(ps.take_error(), Some(DbError::Busy)));
    }
    let blocker = disk.blocker.take().expect("the write lock was taken");
    blocker.execute_batch("ROLLBACK").unwrap();
    drop(blocker);
    assert_eq!(db.journal(plan).unwrap(), j);
    drop(db);
    let db = open(&t);
    let j = launch_and_finish(&db, &lock, plan, &mut disk);
    assert_end_state(&j, &disk);
}

/// The core's executor runs through the SQLite store; the volume is lost at a different call
/// in each run, the database is reopened and the journal read back before each resume. The
/// stored journal always equals the live one, and the end state is the uninterrupted one.
#[test]
fn the_executor_runs_and_resumes_through_the_store() {
    let t = TempTree::new("executor");
    let lock = t.sessions().lock(&source().key()).unwrap();
    let (sid, groups, plan, ops) = executor_plan(&t, &lock);
    let mut disk = ToyDisk::new(&ops);
    let mut pauses = 0;
    let mut fail_at = 2;
    let end = loop {
        // A restart: a new connection, the journal from the database only.
        let db = open(&t);
        let mut j = db.journal(plan).unwrap();
        let mut ps = db.plan_store(plan, &lock).unwrap();
        assert_eq!(ps.start().unwrap(), PlanStatus::Applying);
        disk.calls = 0;
        disk.fail_at = Some(fail_at);
        fail_at += 3;
        match run(&mut j, &mut disk, &mut ps, &mut || None).unwrap() {
            End::Paused(reason) => {
                assert_eq!(reason, PauseReason::VolumeLost);
                pauses += 1;
                ps.pause(reason).unwrap();
                drop(ps);
                drop(db);
                assert_eq!(open(&t).journal(plan).unwrap(), j);
            }
            End::Finished => {
                ps.close(&mut j, Outcome::Completed).unwrap();
                drop(ps);
                break (j, db);
            }
            End::Cancelled => panic!("nothing cancels"),
        }
    };
    let (j, db) = end;
    assert!(pauses > 3, "the run should have been cut several times");
    assert_eq!(db.journal(plan).unwrap(), j);
    assert_eq!(db.plan_info(plan).unwrap().status, PlanStatus::Completed);
    assert_end_state(&j, &disk);
    // Every group is applied now: its decision cannot change.
    assert_eq!(
        db.locked_groups(sid).unwrap(),
        groups.into_iter().collect::<BTreeSet<_>>()
    );
}

/// A cancel is recorded before its first step (`stopping`), survives a reopen, and the plan
/// closes `cancelled` after the run that settles it.
#[test]
fn a_cancel_is_recorded_and_survives_a_reopen() {
    let t = TempTree::new("cancel");
    let lock = t.sessions().lock(&source().key()).unwrap();
    let db = open(&t);
    let (sid, groups) = session_with_groups(&db, 3, 1);
    let p = plan_of(&groups, &[(OpKind::Rename, Verdict::Reject); 3]);
    let (plan, mut j) = db.insert_plan(&header(sid), &p).unwrap();
    let mut disk = ToyDisk::new(j.ops());
    let mut ps = db.plan_store(plan, &lock).unwrap();
    ps.confirm().unwrap();
    ps.start().unwrap();
    let mut asks = 0;
    let mut halt = || {
        asks += 1;
        (asks == 3).then_some(Halt::Cancel)
    };
    assert_eq!(
        run(&mut j, &mut disk, &mut ps, &mut halt).unwrap(),
        End::Cancelled
    );
    assert_eq!(ps.status().unwrap(), PlanStatus::Stopping);
    drop(ps);
    drop(db);
    let db = open(&t);
    let mut stored = db.journal(plan).unwrap();
    assert!(stored.stopping());
    assert_eq!(stored, j);
    let mut ps = db.plan_store(plan, &lock).unwrap();
    assert_eq!(ps.start().unwrap(), PlanStatus::Stopping);
    assert_eq!(
        run(&mut stored, &mut disk, &mut ps, &mut || None).unwrap(),
        End::Cancelled
    );
    ps.close(&mut stored, Outcome::Cancelled).unwrap();
    assert_eq!(ps.status().unwrap(), PlanStatus::Cancelled);
    // Read back after the close: the same operations and progress; a closed plan is no longer
    // `stopping`.
    let closed = db.journal(plan).unwrap();
    assert!(!closed.stopping());
    assert_eq!(closed.ops(), stored.ops());
    for i in 0..stored.ops().len() {
        assert_eq!(closed.progress(i), stored.progress(i));
        assert!(
            stored.progress(i).state().is_final() || stored.progress(i).state() == OpState::Pending
        );
    }
}
