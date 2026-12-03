use std::ops::Deref;
use std::path::{
    Path,
    PathBuf,
};
use std::sync::{
    Arc,
    OnceLock,
};
use std::time::{
    Duration,
    Instant,
};

use fig_util::directories::fig_data_dir;
use parking_lot::{
    Mutex,
    MutexGuard,
};
use rusqlite::types::FromSql;
use rusqlite::{
    Connection,
    Error,
    ToSql,
    TransactionBehavior,
    params,
};
use serde_json::Map;
use tracing::info;

use crate::Result;
use crate::error::DbOpenError;

/// The statements this module runs, spelled out instead of `format!`ed from a table name on every
/// call: `prepare_cached` keys on the SQL text, so a freshly formatted string allocated and hashed
/// per statement for no reason. `state` is the only table these touch.
const SELECT_STATE: &str = "SELECT value FROM state WHERE key = ?1";
const SELECT_ALL_STATE: &str = "SELECT key, value FROM state";
const UPSERT_STATE: &str = "INSERT OR REPLACE INTO state (key, value) VALUES (?1, ?2)";
const DELETE_STATE: &str = "DELETE FROM state WHERE key = ?1";

static DATABASE: OnceLock<Db> = OnceLock::new();
static DATABASE_INIT: Mutex<()> = Mutex::new(());

pub(crate) fn database() -> Result<&'static Db, DbOpenError> {
    if let Some(db) = DATABASE.get() {
        return Ok(db);
    }
    let _guard = DATABASE_INIT.lock();
    if let Some(db) = DATABASE.get() {
        return Ok(db);
    }
    let db = Db::new().map_err(|e| DbOpenError(e.to_string()))?;
    db.migrate().map_err(|e| DbOpenError(e.to_string()))?;
    Ok(DATABASE.get_or_init(|| db))
}

#[derive(Debug)]
struct Migration {
    name: &'static str,
    sql: &'static str,
}

macro_rules! migrations {
    ($($name:expr),*) => {{
        &[
            $(
                Migration {
                    name: $name,
                    sql: include_str!(concat!("migrations/", $name, ".sql")),
                }
            ),*
        ]
    }};
}

const MIGRATIONS: &[Migration] = migrations![
    "000_migration_table",
    "001_history_table",
    "002_drop_history_in_ssh_docker",
    "003_improved_history_timing",
    "004_state_table",
    "005_auth_table"
];

/// One mutex-owned connection per process. Transactions arbitrate writes between processes;
/// the mutex alone only protects callers sharing this connection.
#[derive(Debug, Clone)]
pub struct Db {
    conn: Arc<Mutex<Connection>>,
}

impl Db {
    fn path() -> Result<PathBuf> {
        Ok(fig_data_dir()?.join("data.sqlite3"))
    }

    fn new() -> Result<Self> {
        Self::open(&Self::path()?)
    }

    fn open(path: &Path) -> Result<Self> {
        // make the parent dir if it doesnt exist
        if let Some(parent) = path.parent()
            && !parent.exists()
        {
            std::fs::create_dir_all(parent)?;
        }

        let conn = Connection::open(path)?;
        Self::configure(&conn)?;

        // Check the unix permissions of the database file, set them to 0600 if they are not
        {
            use std::os::unix::fs::PermissionsExt;
            let metadata = std::fs::metadata(path)?;
            let mut permissions = metadata.permissions();
            if permissions.mode() & 0o777 != 0o600 {
                permissions.set_mode(0o600);
                std::fs::set_permissions(path, permissions)?;
            }
        }

        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    /// WAL keeps readers concurrent with writers. NORMAL preserves process-crash consistency;
    /// a power loss can still lose the last UI-state transactions.
    fn configure(conn: &Connection) -> Result<()> {
        const BUDGET: Duration = Duration::from_secs(5);
        conn.busy_timeout(BUDGET)?;
        let already_wal = conn
            .query_row("PRAGMA journal_mode;", [], |row| row.get::<_, String>(0))
            .is_ok_and(|mode| mode.eq_ignore_ascii_case("wal"));
        if !already_wal {
            let start = Instant::now();
            loop {
                conn.busy_timeout(BUDGET.saturating_sub(start.elapsed()))?;
                match conn.execute_batch("PRAGMA journal_mode = WAL;") {
                    // Concurrent first opens can fail a journal-mode lock upgrade without invoking
                    // SQLite's busy handler. Retry outside a transaction with one total budget.
                    Err(Error::SqliteFailure(error, _))
                        if error.code == rusqlite::ErrorCode::DatabaseBusy && start.elapsed() < BUDGET =>
                    {
                        std::thread::sleep(Duration::from_millis(10).min(BUDGET.saturating_sub(start.elapsed())));
                    },
                    result => {
                        result?;
                        break;
                    },
                }
            }
            conn.busy_timeout(BUDGET)?;
        }
        conn.execute_batch("PRAGMA synchronous = NORMAL;")?;
        Ok(())
    }

    pub(crate) fn mock() -> Self {
        let conn = Connection::open_in_memory().unwrap();
        Self::configure(&conn).unwrap();
        Self {
            conn: Arc::new(Mutex::new(conn)),
        }
    }

    pub(crate) fn conn(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock()
    }

    pub(crate) fn migrate(&self) -> Result<()> {
        let mut conn = self.conn();
        // Fast path: skip the exclusive writer reservation when all migrations are already present.
        let max_version = max_migration_version(&conn);
        if max_version.is_some() && (0..MIGRATIONS.len()).all(|v| has_migration(&conn, v, max_version).unwrap_or(false))
        {
            return Ok(());
        }

        // Acquire the writer reservation before reading migration state. A deferred read-to-write
        // upgrade can return SQLITE_BUSY_SNAPSHOT immediately, bypassing the busy timeout.
        let transaction = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

        let max_version = max_migration_version(&transaction);

        for (version, migration) in MIGRATIONS.iter().enumerate() {
            if has_migration(&transaction, version, max_version)? {
                continue;
            }

            // execute the migration
            transaction.execute_batch(migration.sql)?;

            info!(%version, name =% migration.name, "Applying migration");

            // insert the migration entry
            transaction.execute(
                "INSERT INTO migrations (version, migration_time) VALUES (?1, strftime('%s', 'now'));",
                // `version` indexes the MIGRATIONS constant, so the cast cannot lose anything;
                // rusqlite 0.34 dropped the usize ToSql impl.
                params![version as i64],
            )?;
        }

        // commit the transaction
        transaction.commit()?;

        Ok(())
    }

    fn get_value<T: FromSql>(&self, key: impl AsRef<str>) -> Result<Option<T>> {
        let conn = self.conn();
        let mut stmt = conn.prepare_cached(SELECT_STATE)?;
        match stmt.query_row([key.as_ref()], |row| row.get(0)) {
            Ok(data) => Ok(Some(data)),
            Err(Error::QueryReturnedNoRows) => Ok(None),
            Err(err) => Err(err.into()),
        }
    }

    pub(crate) fn get_state_value(&self, key: impl AsRef<str>) -> Result<Option<serde_json::Value>> {
        self.get_value(key)
    }

    fn set_value<T: ToSql>(&self, key: impl AsRef<str>, value: T) -> Result<()> {
        self.conn()
            .prepare_cached(UPSERT_STATE)?
            .execute(params![key.as_ref(), value])?;
        Ok(())
    }

    pub(crate) fn set_state_value(&self, key: impl AsRef<str>, value: impl Into<serde_json::Value>) -> Result<()> {
        self.set_value(key, value.into())
    }

    fn unset_value(&self, key: impl AsRef<str>) -> Result<()> {
        self.conn().prepare_cached(DELETE_STATE)?.execute([key.as_ref()])?;
        Ok(())
    }

    pub(crate) fn unset_state_value(&self, key: impl AsRef<str>) -> Result<()> {
        self.unset_value(key)
    }

    fn is_value_set(&self, key: impl AsRef<str>) -> Result<bool> {
        let conn = self.conn();
        let mut stmt = conn.prepare_cached(SELECT_STATE)?;
        match stmt.query_row([key.as_ref()], |_| Ok(())) {
            Ok(()) => Ok(true),
            Err(Error::QueryReturnedNoRows) => Ok(false),
            Err(err) => Err(err.into()),
        }
    }

    pub fn is_state_value_set(&self, key: impl AsRef<str>) -> Result<bool> {
        self.is_value_set(key)
    }

    fn all_values(&self) -> Result<Map<String, serde_json::Value>> {
        let conn = self.conn();
        let mut stmt = conn.prepare_cached(SELECT_ALL_STATE)?;
        let rows = stmt.query_map([], |row| {
            let key: String = row.get(0)?;
            let value: serde_json::Value = row.get(1)?;
            Ok((key, value))
        })?;

        let mut map = Map::new();
        for (key, value) in rows.flatten() {
            map.insert(key, value);
        }

        Ok(map)
    }

    pub(crate) fn all_state_values(&self) -> Result<Map<String, serde_json::Value>> {
        self.all_values()
    }

    // atomic style operations

    fn atomic_op<T: FromSql + ToSql>(
        &self,
        key: impl AsRef<str>,
        op: impl FnOnce(&Option<T>) -> Option<T>,
    ) -> Result<Option<T>> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

        let value = tx.query_row::<Option<T>, _, _>(SELECT_STATE, [key.as_ref()], |row| row.get(0));

        let value_0: Option<T> = match value {
            Ok(value) => value,
            Err(Error::QueryReturnedNoRows) => None,
            Err(err) => return Err(err.into()),
        };

        let value_1 = op(&value_0);

        if let Some(value) = value_1 {
            tx.execute(UPSERT_STATE, params![key.as_ref(), value])?;
        } else {
            tx.execute(DELETE_STATE, [key.as_ref()])?;
        }

        tx.commit()?;

        Ok(value_0)
    }

    /// Atomically get the value of a key, then perform an or operation on it
    /// and set the new value. If the key does not exist, set it to the or value.
    pub fn atomic_bool_or(&self, key: impl AsRef<str>, or: bool) -> Result<bool> {
        self.atomic_op::<serde_json::Value>(key, |val| match val {
            // Some(val) => Some(serde_json::Value::Bool( || or)),
            Some(serde_json::Value::Bool(b)) => Some(serde_json::Value::Bool(*b || or)),
            Some(_) | None => Some(serde_json::Value::Bool(or)),
        })
        .map(|val| val.and_then(|val| val.as_bool()).unwrap_or(false))
    }
}

fn max_migration_version<C: Deref<Target = Connection>>(conn: &C) -> Option<i64> {
    let mut stmt = conn.prepare("SELECT MAX(version) FROM migrations").ok()?;
    stmt.query_row([], |row| row.get(0)).ok()
}

fn has_migration<C: Deref<Target = Connection>>(conn: &C, version: usize, max_version: Option<i64>) -> Result<bool> {
    // IMPORTANT: Due to a bug with the first 7 migrations, we have to check manually
    //
    // Background: the migrations table stores two identifying keys: the sqlite auto-generated
    // auto-incrementing key `id`, and the `version` which is the index of the `MIGRATIONS`
    // constant.
    //
    // Checking whether a migration exists would compare id with version, but since id is 1-indexed
    // and version is 0-indexed, we would actually skip the last migration! Therefore, it's
    // possible users are missing a critical migration (namely, auth_kv table creation) when
    // upgrading from a build that predates two of them. Hence, we have to check all migrations
    // until version 7 to make sure that nothing is missed.
    if version <= 7 {
        let mut stmt = match conn.prepare("SELECT COUNT(*) FROM migrations WHERE version = ?1") {
            Ok(stmt) => stmt,
            // If the migrations table does not exist, then we can reasonably say no migrations
            // will exist.
            Err(Error::SqliteFailure(_, Some(msg))) if msg.contains("no such table") => {
                return Ok(false);
            },
            Err(err) => return Err(err.into()),
        };
        let count: i32 = stmt.query_row([version as i64], |row| row.get(0))?;
        return Ok(count >= 1);
    }

    // Continuing from the previously implemented logic - any migrations after the 7th can have a
    // simple maximum version check, since we can reasonably assume if any version >=7 will have all
    // migrations prior to it.
    #[allow(clippy::match_like_matches_macro)]
    Ok(match max_version {
        Some(max_version) if max_version >= version as i64 => true,
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mock() -> Db {
        let db = Db::mock();
        db.migrate().unwrap();
        db
    }

    #[test]
    fn test_migrate() {
        let db = mock();

        // assert migration count is correct
        let max_migration = max_migration_version(&&*db.conn());
        assert_eq!(max_migration, Some(MIGRATIONS.len() as i64 - 1));
    }

    #[test]
    fn list_migrations() {
        // Assert the migrations are in order
        assert!(MIGRATIONS.windows(2).all(|w| w[0].name <= w[1].name));

        // Assert the migrations start with their index
        assert!(
            MIGRATIONS
                .iter()
                .enumerate()
                .all(|(i, m)| m.name.starts_with(&format!("{:03}_", i)))
        );

        // Assert all the files in migrations/ are in the list
        let migration_folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/sqlite/migrations");
        let migration_count = std::fs::read_dir(migration_folder).unwrap().count();
        assert_eq!(MIGRATIONS.len(), migration_count);
    }

    #[test]
    fn state_table_tests() {
        let db = mock();

        // set
        db.set_state_value("test", "test").unwrap();
        db.set_state_value("int", 1).unwrap();
        db.set_state_value("float", 1.0).unwrap();
        db.set_state_value("bool", true).unwrap();
        db.set_state_value("null", ()).unwrap();
        db.set_state_value("array", vec![1, 2, 3]).unwrap();
        db.set_state_value("object", serde_json::json!({ "test": "test" }))
            .unwrap();
        db.set_state_value("binary", b"test".to_vec()).unwrap();

        // get
        assert_eq!(db.get_state_value("test").unwrap().unwrap(), "test");
        assert_eq!(db.get_state_value("int").unwrap().unwrap(), 1);
        assert_eq!(db.get_state_value("float").unwrap().unwrap(), 1.0);
        assert_eq!(db.get_state_value("bool").unwrap().unwrap(), true);
        assert_eq!(db.get_state_value("null").unwrap().unwrap(), serde_json::Value::Null);
        assert_eq!(
            db.get_state_value("array").unwrap().unwrap(),
            serde_json::json!([1, 2, 3])
        );
        assert_eq!(
            db.get_state_value("object").unwrap().unwrap(),
            serde_json::json!({ "test": "test" })
        );
        assert_eq!(
            db.get_state_value("binary").unwrap().unwrap(),
            serde_json::json!(b"test".to_vec())
        );

        // unset
        db.unset_state_value("test").unwrap();
        db.unset_state_value("int").unwrap();

        // is_set
        assert!(!db.is_state_value_set("test").unwrap());
        assert!(!db.is_state_value_set("int").unwrap());
        assert!(db.is_state_value_set("float").unwrap());
        assert!(db.is_state_value_set("bool").unwrap());
    }

    #[test]
    fn db_open_time() {
        let tempdir = tempfile::tempdir().unwrap();
        let path = tempdir.path().join("data.sqlite3");

        // init the db
        let db = Db::open(&path).unwrap();
        db.migrate().unwrap();
        drop(db);

        let test_count = 100;

        let instant = std::time::Instant::now();
        let db = Db::open(&path).unwrap();
        for _ in 0..test_count {
            db.set_state_value("test", "test").unwrap();
            db.get_state_value("test").unwrap().unwrap();
        }
        let elapsed = instant.elapsed() / test_count;
        println!("time: {:?}", elapsed);
    }

    #[test]
    fn test_atomic_bool() {
        let key = "test";
        let db = mock();

        let cases = [
            (None, false, false, false),
            (None, true, false, true),
            (Some(false), false, false, false),
            (Some(false), true, false, true),
            (Some(true), false, true, true),
            (Some(true), true, true, true),
        ];

        for (a, b, c, d) in cases {
            db.set_state_value(key, a).unwrap();
            assert_eq!(db.atomic_bool_or(key, b).unwrap(), c);
            assert_eq!(db.get_state_value(key).unwrap().unwrap(), d);
            db.unset_state_value(key).unwrap();
        }
    }
    #[test]
    fn concurrent_fresh_connections_migrate_and_write_without_losing_updates() {
        for _ in 0..3 {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("fresh.sqlite3");
            let start = std::sync::Barrier::new(8);
            std::thread::scope(|scope| {
                let workers: Vec<_> = (0..8)
                    .map(|_| {
                        scope.spawn(|| {
                            start.wait();
                            let db = Db::open(&path).unwrap();
                            db.migrate().unwrap();
                            for _ in 0..10 {
                                db.atomic_op::<serde_json::Value>("counter", |value| {
                                    // Widen the read-to-write interval to expose deferred
                                    // transaction upgrades.
                                    std::thread::sleep(Duration::from_millis(1));
                                    Some(serde_json::json!(
                                        value.as_ref().and_then(serde_json::Value::as_i64).unwrap_or(0) + 1
                                    ))
                                })
                                .unwrap();
                            }
                        })
                    })
                    .collect();
                for worker in workers {
                    worker.join().unwrap();
                }
            });
            let db = Db::open(&path).unwrap();
            assert_eq!(db.get_state_value("counter").unwrap(), Some(serde_json::json!(80)));
        }
    }
}
