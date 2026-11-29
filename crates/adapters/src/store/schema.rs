//! The session database schema and its migrations (design/file-engine.md §2.3).
//!
//! Each migration is one SQL batch, run with its `schema_migration` row and the new
//! `user_version` in one transaction. Migrations only ever add: a released one is never edited.

/// `PRAGMA application_id`: `CULL`.
pub(crate) const APPLICATION_ID: i64 = 0x4355_4C4C;

/// One schema step.
pub(crate) struct Migration {
    /// The `user_version` it leads to, from 1.
    pub(crate) version: i64,
    /// A short name, stored in `schema_migration`.
    pub(crate) name: &'static str,
    /// The SQL.
    pub(crate) sql: &'static str,
}

/// Every migration, in order. The newest version is the one this build writes.
pub(crate) const MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    name: "session database v1",
    sql: V1,
}];

/// The triggers the newest schema has: a database missing one was changed behind Culla's back.
pub(crate) const TRIGGERS: &[&str] = &[
    "journal_check",
    "journal_apply",
    "operation_state_guard",
    "operation_insert_pending",
    "operation_fixed",
    "operation_no_delete",
    "op_transition_no_update",
    "op_transition_no_delete",
    "plan_fixed",
    "plan_no_delete",
    "decision_event_no_update",
    "decision_event_no_delete",
    "journal_no_update",
    "journal_no_delete",
];

/// The newest schema version this build knows.
pub(crate) fn current_version() -> i64 {
    MIGRATIONS.last().map_or(0, |m| m.version)
}

/// Schema v1: design/file-engine.md §2.3, with the differences listed there (proposed, SPEC
/// §10): `schema_migration`; `member.mtime_ns` and `operation.src_mtime_ns` may be NULL (the
/// core keeps them optional); `operation.partial_rel` may be NULL for copies not started yet;
/// `op_transition` is seeded from `culla_core::journal::edges` by the code that runs this;
/// guard triggers keep operations and plans as they were built and the logs append-only.
const V1: &str = r"
CREATE TABLE schema_migration (
  version    INTEGER PRIMARY KEY,
  name       TEXT NOT NULL,
  applied_at INTEGER NOT NULL
) STRICT;

CREATE TABLE volume (
  id          INTEGER PRIMARY KEY,
  serial      INTEGER NOT NULL UNIQUE CHECK (serial BETWEEN 0 AND 4294967295),
  fs_name     TEXT NOT NULL,
  label       TEXT,
  last_mount  TEXT,
  last_guid   TEXT
) STRICT;

CREATE TABLE source (
  id         INTEGER PRIMARY KEY CHECK (id = 1),
  volume_id  INTEGER NOT NULL REFERENCES volume(id),
  rel_path   TEXT NOT NULL,
  rel_key    TEXT NOT NULL,
  created_at INTEGER NOT NULL
) STRICT;

CREATE TABLE session (
  id                 INTEGER PRIMARY KEY,
  status             TEXT NOT NULL CHECK (status IN ('active','archived')),
  created_at         INTEGER NOT NULL,
  include_subfolders INTEGER NOT NULL CHECK (include_subfolders IN (0,1)),
  raw_follows        INTEGER NOT NULL CHECK (raw_follows IN (0,1)),
  keep_mode          TEXT NOT NULL CHECK (keep_mode IN ('move','copy')),
  dest_volume_id     INTEGER REFERENCES volume(id),
  dest_rel_path      TEXT,
  order_frozen       INTEGER NOT NULL DEFAULT 0 CHECK (order_frozen IN (0,1)),
  CHECK ((dest_volume_id IS NULL) = (dest_rel_path IS NULL))
) STRICT;
CREATE UNIQUE INDEX session_one_active ON session(status) WHERE status = 'active';

CREATE TABLE scan (
  id          INTEGER PRIMARY KEY,
  session_id  INTEGER NOT NULL REFERENCES session(id),
  started_at  INTEGER NOT NULL,
  finished_at INTEGER,
  n_groups    INTEGER, n_new INTEGER, n_missing INTEGER, n_changed INTEGER
) STRICT;

CREATE TABLE scan_issue (
  scan_id  INTEGER NOT NULL REFERENCES scan(id),
  rel_path TEXT NOT NULL,
  kind     TEXT NOT NULL CHECK (kind IN ('unknown_ext','orphan_sidecar','ambiguous',
             'reparse_point','cloud_placeholder','hidden_or_system','invalid_name',
             'unreadable','foreign_partial','same_basename_unknown',
             'joins_applied_group','reverted_move',
             'too_deep','too_large','held_back')),
  detail   TEXT
) STRICT;

CREATE TABLE photo_group (
  id              INTEGER PRIMARY KEY,
  session_id      INTEGER NOT NULL REFERENCES session(id),
  folder_rel      TEXT NOT NULL,
  folder_key      TEXT NOT NULL,
  stem            TEXT NOT NULL,
  stem_key        TEXT NOT NULL,
  status          TEXT NOT NULL CHECK (status IN ('ok','ambiguous')),
  capture_time    INTEGER,
  display_ord     INTEGER,
  first_seen_scan INTEGER NOT NULL REFERENCES scan(id),
  UNIQUE (session_id, folder_key, stem_key)
) STRICT;

CREATE TABLE member (
  id             INTEGER PRIMARY KEY,
  group_id       INTEGER NOT NULL REFERENCES photo_group(id),
  kind           TEXT NOT NULL CHECK (kind IN ('jpeg','nef','sidecar')),
  role           TEXT NOT NULL CHECK (role IN ('primary','raw','sidecar')),
  sidecar_kind   TEXT CHECK (sidecar_kind IN ('xmp','pp3','file_xmp','file_pp3','nksc')),
  describes_id   INTEGER REFERENCES member(id),
  rel_path       TEXT NOT NULL,
  rel_key        TEXT NOT NULL,
  file_name      TEXT NOT NULL,
  size           INTEGER NOT NULL CHECK (size >= 0),
  mtime_ns       INTEGER,
  present        INTEGER NOT NULL CHECK (present IN (0,1)),
  changed        INTEGER NOT NULL DEFAULT 0 CHECK (changed IN (0,1)),
  last_seen_scan INTEGER NOT NULL REFERENCES scan(id),
  CHECK ((kind = 'sidecar') = (role = 'sidecar')),
  CHECK ((role = 'sidecar') = (sidecar_kind IS NOT NULL)),
  CHECK (sidecar_kind IS NULL
         OR ((sidecar_kind IN ('file_xmp','file_pp3','nksc')) = (describes_id IS NOT NULL))),
  CHECK (role <> 'raw' OR kind = 'nef')
) STRICT;
CREATE UNIQUE INDEX member_rel ON member(group_id, rel_key);
CREATE UNIQUE INDEX member_one_primary ON member(group_id) WHERE role = 'primary';

CREATE TABLE decision_event (
  seq        INTEGER PRIMARY KEY AUTOINCREMENT,
  session_id INTEGER NOT NULL REFERENCES session(id),
  ts         INTEGER NOT NULL,
  cause      TEXT NOT NULL DEFAULT 'user' CHECK (cause IN ('user','reconcile')),
  type       TEXT NOT NULL CHECK (type IN ('decided','cleared','undo','redo')),
  group_id   INTEGER REFERENCES photo_group(id),
  verdict    TEXT CHECK (verdict IN ('keep','reject')),
  target_seq INTEGER REFERENCES decision_event(seq),
  CHECK ((type = 'decided') = (verdict IS NOT NULL)),
  CHECK ((type IN ('decided','cleared')) = (group_id IS NOT NULL)),
  CHECK ((type IN ('undo','redo')) = (target_seq IS NOT NULL)),
  CHECK (cause = 'user' OR type = 'cleared')
) STRICT;
CREATE INDEX decision_event_session ON decision_event(session_id, seq);

CREATE TABLE plan (
  id                 INTEGER PRIMARY KEY,
  session_id         INTEGER NOT NULL REFERENCES session(id),
  status             TEXT NOT NULL CHECK (status IN ('draft','confirmed','applying',
                       'paused','interrupted','stopping','completed','cancelled','superseded')),
  created_at         INTEGER NOT NULL,
  confirmed_at       INTEGER,
  decisions_upto_seq INTEGER NOT NULL,
  keep_mode          TEXT NOT NULL CHECK (keep_mode IN ('move','copy')),
  raw_follows        INTEGER NOT NULL CHECK (raw_follows IN (0,1)),
  src_volume_id      INTEGER NOT NULL REFERENCES volume(id),
  src_rel_path       TEXT NOT NULL,
  dest_volume_id     INTEGER REFERENCES volume(id),
  dest_rel_path      TEXT,
  src_guid           TEXT,
  dest_guid          TEXT,
  purpose            TEXT NOT NULL DEFAULT 'apply' CHECK (purpose IN ('apply','redo')),
  pause_reason       TEXT CHECK (pause_reason IN ('user','volume_lost','volume_ambiguous',
                       'disk_full','write_protected')),
  bytes_copy         INTEGER NOT NULL DEFAULT 0,
  bytes_xmove        INTEGER NOT NULL DEFAULT 0,
  CHECK ((dest_volume_id IS NULL) = (dest_rel_path IS NULL))
) STRICT;
CREATE UNIQUE INDEX plan_one_open ON plan(session_id)
  WHERE status IN ('confirmed','applying','paused','interrupted','stopping');

CREATE TABLE operation (
  id            INTEGER PRIMARY KEY,
  plan_id       INTEGER NOT NULL REFERENCES plan(id),
  group_id      INTEGER NOT NULL REFERENCES photo_group(id),
  member_id     INTEGER NOT NULL REFERENCES member(id),
  ord           INTEGER NOT NULL CHECK (ord >= 0),
  action        TEXT NOT NULL CHECK (action IN ('keep','reject')),
  kind          TEXT NOT NULL CHECK (kind IN ('rename','copy','xmove','finish')),
  src_rel       TEXT NOT NULL,
  dst_root      TEXT NOT NULL CHECK (dst_root IN ('dest','rejected')),
  dst_rel       TEXT NOT NULL,
  dst_key       TEXT NOT NULL,
  partial_rel   TEXT,
  expected_size INTEGER NOT NULL CHECK (expected_size >= 0),
  src_mtime_ns  INTEGER,
  hash          BLOB CHECK (hash IS NULL OR length(hash) = 32),
  state         TEXT NOT NULL DEFAULT 'pending' CHECK (state IN ('pending','renaming',
                  'copying','verifying','committed','source_removed','done',
                  'copied_source_kept','failed')),
  attempts      INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
  last_error    TEXT,
  CHECK (kind IN ('copy','xmove') OR partial_rel IS NULL),
  CHECK ((partial_rel IS NULL) = (attempts = 0)),
  CHECK (action = 'keep' OR (kind IN ('rename','copy') AND dst_root = 'rejected')),
  UNIQUE (plan_id, ord),
  UNIQUE (plan_id, member_id),
  UNIQUE (plan_id, dst_root, dst_key)
) STRICT;

CREATE TABLE op_transition (
  kind TEXT NOT NULL, from_state TEXT NOT NULL, to_state TEXT NOT NULL,
  PRIMARY KEY (kind, from_state, to_state)
) STRICT, WITHOUT ROWID;

CREATE TABLE journal_entry (
  id         INTEGER PRIMARY KEY AUTOINCREMENT,
  op_id      INTEGER NOT NULL REFERENCES operation(id),
  ts         INTEGER NOT NULL,
  from_state TEXT NOT NULL,
  to_state   TEXT NOT NULL,
  detail     TEXT CHECK (detail IS NULL OR json_valid(detail))
) STRICT;
CREATE INDEX journal_entry_op ON journal_entry(op_id, id);

CREATE TRIGGER journal_check BEFORE INSERT ON journal_entry BEGIN
  SELECT RAISE(ABORT, 'illegal transition')
  WHERE NOT EXISTS (
    SELECT 1 FROM operation o JOIN op_transition t
      ON t.kind = o.kind AND t.from_state = o.state AND t.to_state = NEW.to_state
    WHERE o.id = NEW.op_id AND o.state = NEW.from_state);
END;
CREATE TRIGGER journal_apply AFTER INSERT ON journal_entry BEGIN
  UPDATE operation SET state = NEW.to_state WHERE id = NEW.op_id;
END;
CREATE TRIGGER operation_state_guard BEFORE UPDATE OF state ON operation
WHEN NEW.state IS NOT (SELECT to_state FROM journal_entry
                       WHERE op_id = NEW.id ORDER BY id DESC LIMIT 1)
BEGIN SELECT RAISE(ABORT, 'state changes only through the journal'); END;
CREATE TRIGGER operation_insert_pending BEFORE INSERT ON operation
WHEN NEW.state IS NOT 'pending' OR NEW.attempts IS NOT 0 OR NEW.last_error IS NOT NULL
BEGIN SELECT RAISE(ABORT, 'an operation starts pending'); END;
CREATE TRIGGER operation_fixed BEFORE UPDATE OF id, plan_id, group_id, member_id, ord, action,
  kind, src_rel, dst_root, dst_rel, dst_key, expected_size, src_mtime_ns ON operation
BEGIN SELECT RAISE(ABORT, 'operations are fixed at plan time'); END;
CREATE TRIGGER operation_no_delete BEFORE DELETE ON operation
  BEGIN SELECT RAISE(ABORT, 'operations are never deleted'); END;
CREATE TRIGGER op_transition_no_update BEFORE UPDATE ON op_transition
  BEGIN SELECT RAISE(ABORT, 'op_transition is seeded once'); END;
CREATE TRIGGER op_transition_no_delete BEFORE DELETE ON op_transition
  BEGIN SELECT RAISE(ABORT, 'op_transition is seeded once'); END;

CREATE TRIGGER plan_fixed BEFORE UPDATE OF id, session_id, created_at, decisions_upto_seq,
  keep_mode, raw_follows, src_volume_id, src_rel_path, dest_volume_id, dest_rel_path, purpose,
  bytes_copy, bytes_xmove ON plan
BEGIN SELECT RAISE(ABORT, 'a plan is fixed when it is built'); END;
CREATE TRIGGER plan_no_delete BEFORE DELETE ON plan
  BEGIN SELECT RAISE(ABORT, 'plans are never deleted'); END;

CREATE TRIGGER decision_event_no_update BEFORE UPDATE ON decision_event
  BEGIN SELECT RAISE(ABORT, 'append-only'); END;
CREATE TRIGGER decision_event_no_delete BEFORE DELETE ON decision_event
  BEGIN SELECT RAISE(ABORT, 'append-only'); END;
CREATE TRIGGER journal_no_update BEFORE UPDATE ON journal_entry
  BEGIN SELECT RAISE(ABORT, 'append-only'); END;
CREATE TRIGGER journal_no_delete BEFORE DELETE ON journal_entry
  BEGIN SELECT RAISE(ABORT, 'append-only'); END;
";
