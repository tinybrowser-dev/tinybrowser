use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use net::{Cookie, CookieDomain, SameSite, Site};
use rusqlite::{Connection, ErrorCode, OptionalExtension, params};

use crate::private_fs;

const IDB_META_PREFIX: &str = "m\0";
const IDB_RECORD_PREFIX: &str = "r\0";

const SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS cookies (
    name TEXT NOT NULL,
    value TEXT NOT NULL,
    expiry_ms INTEGER,
    domain TEXT NOT NULL,
    path TEXT NOT NULL,
    created_ms INTEGER NOT NULL,
    last_access_ms INTEGER NOT NULL,
    host_only INTEGER NOT NULL,
    secure INTEGER NOT NULL,
    http_only INTEGER NOT NULL,
    same_site TEXT NOT NULL,
    partition_key TEXT NOT NULL,
    PRIMARY KEY (name, domain, path, partition_key, host_only)
);
CREATE TABLE IF NOT EXISTS local_storage (
    origin TEXT NOT NULL,
    key TEXT NOT NULL,
    value TEXT NOT NULL,
    PRIMARY KEY (origin, key)
);
CREATE TABLE IF NOT EXISTS indexed_db_databases (
    origin TEXT NOT NULL,
    db_name TEXT NOT NULL,
    meta TEXT NOT NULL,
    PRIMARY KEY (origin, db_name)
);
CREATE TABLE IF NOT EXISTS indexed_db_records (
    origin TEXT NOT NULL,
    db_name TEXT NOT NULL,
    store_name TEXT NOT NULL,
    record_key TEXT NOT NULL,
    value TEXT NOT NULL,
    PRIMARY KEY (origin, db_name, store_name, record_key)
);
CREATE TABLE IF NOT EXISTS indexed_db_entries (
    origin TEXT NOT NULL,
    key TEXT NOT NULL,
    value TEXT NOT NULL,
    PRIMARY KEY (origin, key)
);
CREATE TABLE IF NOT EXISTS extension_storage (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    payload TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS extension_prefs (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    payload TEXT NOT NULL
);
";

enum IndexedDbKey<'a> {
    Database {
        db_name: &'a str,
    },
    Record {
        db_name: &'a str,
        store_name: &'a str,
        record_key: &'a str,
    },
    Raw(&'a str),
}

fn parse_idb_key(key: &str) -> IndexedDbKey<'_> {
    if let Some(db_name) = key.strip_prefix(IDB_META_PREFIX) {
        return IndexedDbKey::Database { db_name };
    }
    if let Some(rest) = key.strip_prefix(IDB_RECORD_PREFIX)
        && let Some((db_name, after_db)) = rest.split_once('\0')
        && let Some((store_name, record_key)) = after_db.split_once('\0')
    {
        return IndexedDbKey::Record {
            db_name,
            store_name,
            record_key,
        };
    }
    IndexedDbKey::Raw(key)
}

pub(super) struct SqliteProfileDb {
    conn: Mutex<Connection>,
}

impl SqliteProfileDb {
    pub(super) fn open(root: &Path) -> io::Result<Self> {
        let path = root.join("profile.sqlite");
        let conn = match open_and_init(&path) {
            Ok(conn) => conn,
            Err(error) if is_corrupt(&error) => {
                quarantine_corrupt(&path)?;
                open_and_init(&path).map_err(sqlite_io_error)?
            }
            Err(error) => return Err(sqlite_io_error(error)),
        };
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn load_cookies(&self) -> io::Result<Vec<Cookie>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(
                "SELECT name, value, expiry_ms, domain, path, created_ms, last_access_ms, \
                 host_only, secure, http_only, same_site, partition_key FROM cookies",
            )
            .map_err(sqlite_io_error)?;
        let rows = stmt
            .query_map([], |row| {
                let name: String = row.get(0)?;
                let value: String = row.get(1)?;
                let expiry_ms: Option<i64> = row.get(2)?;
                let domain: String = row.get(3)?;
                let path: String = row.get(4)?;
                let created_ms: i64 = row.get(5)?;
                let last_access_ms: i64 = row.get(6)?;
                let host_only: i64 = row.get(7)?;
                let secure: i64 = row.get(8)?;
                let http_only: i64 = row.get(9)?;
                let same_site: String = row.get(10)?;
                let partition_key: String = row.get(11)?;
                Ok((
                    name,
                    value,
                    expiry_ms,
                    domain,
                    path,
                    created_ms,
                    last_access_ms,
                    host_only,
                    secure,
                    http_only,
                    same_site,
                    partition_key,
                ))
            })
            .map_err(sqlite_io_error)?;
        let mut records = Vec::new();
        for row in rows {
            let (
                name,
                value,
                expiry_ms,
                domain,
                path,
                created_ms,
                last_access_ms,
                host_only,
                secure,
                http_only,
                same_site,
                partition_key,
            ) = row.map_err(sqlite_io_error)?;
            let same_site = parse_same_site(&same_site)?;
            let partition_key = if partition_key.is_empty() {
                None
            } else {
                Some(Site::parse(&partition_key).ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidData, "cookie partition key")
                })?)
            };
            let domain = if host_only != 0 {
                CookieDomain::HostOnly(domain)
            } else {
                CookieDomain::Domain(domain)
            };
            records.push(Cookie {
                name,
                value,
                expiry: expiry_ms.map(millis_to_time),
                domain,
                path,
                created: millis_to_time(created_ms),
                last_access: millis_to_time(last_access_ms),
                secure: secure != 0,
                http_only: http_only != 0,
                same_site,
                partition_key,
            });
        }
        Ok(records)
    }

    pub(super) fn replace_cookies(&self, records: &[Cookie]) -> io::Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(sqlite_io_error)?;
        tx.execute("DELETE FROM cookies", [])
            .map_err(sqlite_io_error)?;
        {
            let mut stmt = tx
                .prepare(
                    "INSERT OR REPLACE INTO cookies \
                     (name, value, expiry_ms, domain, path, created_ms, last_access_ms, \
                      host_only, secure, http_only, same_site, partition_key) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                )
                .map_err(sqlite_io_error)?;
            for record in records {
                let partition_key = record
                    .partition_key
                    .as_ref()
                    .map_or_default(ToString::to_string);
                stmt.execute(params![
                    record.name,
                    record.value,
                    record.expiry.map(unix_millis),
                    record.domain.host(),
                    record.path,
                    unix_millis(record.created),
                    unix_millis(record.last_access),
                    i64::from(record.domain.is_host_only()),
                    i64::from(record.secure),
                    i64::from(record.http_only),
                    same_site_token(record.same_site),
                    partition_key,
                ])
                .map_err(sqlite_io_error)?;
            }
        }
        tx.commit().map_err(sqlite_io_error)
    }

    pub(super) fn load_local_storage(&self) -> io::Result<Vec<(String, String, String)>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare("SELECT origin, key, value FROM local_storage ORDER BY origin, key")
            .map_err(sqlite_io_error)?;
        let rows = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .map_err(sqlite_io_error)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(sqlite_io_error)?);
        }
        Ok(out)
    }

    pub(super) fn put_local_storage(&self, origin: &str, key: &str, value: &str) -> io::Result<()> {
        let conn = self.lock();
        conn.execute(
            "INSERT OR REPLACE INTO local_storage (origin, key, value) VALUES (?1, ?2, ?3)",
            params![origin, key, value],
        )
        .map_err(sqlite_io_error)?;
        Ok(())
    }

    pub(super) fn remove_local_storage(&self, origin: &str, key: &str) -> io::Result<()> {
        let conn = self.lock();
        conn.execute(
            "DELETE FROM local_storage WHERE origin = ?1 AND key = ?2",
            params![origin, key],
        )
        .map_err(sqlite_io_error)?;
        Ok(())
    }

    pub(super) fn clear_local_storage_origin(&self, origin: &str) -> io::Result<()> {
        let conn = self.lock();
        conn.execute(
            "DELETE FROM local_storage WHERE origin = ?1",
            params![origin],
        )
        .map_err(sqlite_io_error)?;
        Ok(())
    }

    pub(super) fn clear_local_storage_all(&self) -> io::Result<()> {
        let conn = self.lock();
        conn.execute("DELETE FROM local_storage", [])
            .map_err(sqlite_io_error)?;
        Ok(())
    }

    pub(super) fn replace_local_storage(
        &self,
        rows: &[(String, String, String)],
    ) -> io::Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(sqlite_io_error)?;
        tx.execute("DELETE FROM local_storage", [])
            .map_err(sqlite_io_error)?;
        {
            let mut stmt = tx
                .prepare(
                    "INSERT OR REPLACE INTO local_storage (origin, key, value) VALUES (?1, ?2, ?3)",
                )
                .map_err(sqlite_io_error)?;
            for (origin, key, value) in rows {
                stmt.execute(params![origin, key, value])
                    .map_err(sqlite_io_error)?;
            }
        }
        tx.commit().map_err(sqlite_io_error)
    }

    pub(super) fn load_indexed_db(&self) -> io::Result<Vec<(String, String, String)>> {
        let conn = self.lock();
        let mut out = Vec::new();
        {
            let mut stmt = conn
                .prepare("SELECT origin, db_name, meta FROM indexed_db_databases ORDER BY origin, db_name")
                .map_err(sqlite_io_error)?;
            let rows = stmt
                .query_map([], |row| {
                    let origin: String = row.get(0)?;
                    let db_name: String = row.get(1)?;
                    let meta: String = row.get(2)?;
                    Ok((origin, format!("{IDB_META_PREFIX}{db_name}"), meta))
                })
                .map_err(sqlite_io_error)?;
            for row in rows {
                out.push(row.map_err(sqlite_io_error)?);
            }
        }
        {
            let mut stmt = conn
                .prepare(
                    "SELECT origin, db_name, store_name, record_key, value \
                     FROM indexed_db_records ORDER BY origin, db_name, store_name, record_key",
                )
                .map_err(sqlite_io_error)?;
            let rows = stmt
                .query_map([], |row| {
                    let origin: String = row.get(0)?;
                    let db_name: String = row.get(1)?;
                    let store_name: String = row.get(2)?;
                    let record_key: String = row.get(3)?;
                    let value: String = row.get(4)?;
                    Ok((
                        origin,
                        format!("{IDB_RECORD_PREFIX}{db_name}\0{store_name}\0{record_key}"),
                        value,
                    ))
                })
                .map_err(sqlite_io_error)?;
            for row in rows {
                out.push(row.map_err(sqlite_io_error)?);
            }
        }
        {
            let mut stmt = conn
                .prepare("SELECT origin, key, value FROM indexed_db_entries ORDER BY origin, key")
                .map_err(sqlite_io_error)?;
            let rows = stmt
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
                .map_err(sqlite_io_error)?;
            for row in rows {
                out.push(row.map_err(sqlite_io_error)?);
            }
        }
        Ok(out)
    }

    pub(super) fn put_indexed_db(&self, origin: &str, key: &str, value: &str) -> io::Result<()> {
        let conn = self.lock();
        put_idb_row(&conn, origin, key, value).map_err(sqlite_io_error)
    }

    pub(super) fn remove_indexed_db(&self, origin: &str, key: &str) -> io::Result<()> {
        let conn = self.lock();
        match parse_idb_key(key) {
            IndexedDbKey::Database { db_name } => {
                conn.execute(
                    "DELETE FROM indexed_db_databases WHERE origin = ?1 AND db_name = ?2",
                    params![origin, db_name],
                )
                .map_err(sqlite_io_error)?;
            }
            IndexedDbKey::Record {
                db_name,
                store_name,
                record_key,
            } => {
                conn.execute(
                    "DELETE FROM indexed_db_records \
                     WHERE origin = ?1 AND db_name = ?2 AND store_name = ?3 AND record_key = ?4",
                    params![origin, db_name, store_name, record_key],
                )
                .map_err(sqlite_io_error)?;
            }
            IndexedDbKey::Raw(raw) => {
                conn.execute(
                    "DELETE FROM indexed_db_entries WHERE origin = ?1 AND key = ?2",
                    params![origin, raw],
                )
                .map_err(sqlite_io_error)?;
            }
        }
        Ok(())
    }

    pub(super) fn clear_indexed_db_origin(&self, origin: &str) -> io::Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(sqlite_io_error)?;
        tx.execute(
            "DELETE FROM indexed_db_databases WHERE origin = ?1",
            params![origin],
        )
        .map_err(sqlite_io_error)?;
        tx.execute(
            "DELETE FROM indexed_db_records WHERE origin = ?1",
            params![origin],
        )
        .map_err(sqlite_io_error)?;
        tx.execute(
            "DELETE FROM indexed_db_entries WHERE origin = ?1",
            params![origin],
        )
        .map_err(sqlite_io_error)?;
        tx.commit().map_err(sqlite_io_error)
    }

    pub(super) fn clear_indexed_db_all(&self) -> io::Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(sqlite_io_error)?;
        tx.execute("DELETE FROM indexed_db_databases", [])
            .map_err(sqlite_io_error)?;
        tx.execute("DELETE FROM indexed_db_records", [])
            .map_err(sqlite_io_error)?;
        tx.execute("DELETE FROM indexed_db_entries", [])
            .map_err(sqlite_io_error)?;
        tx.commit().map_err(sqlite_io_error)
    }

    pub(super) fn replace_indexed_db(&self, rows: &[(String, String, String)]) -> io::Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(sqlite_io_error)?;
        tx.execute("DELETE FROM indexed_db_databases", [])
            .map_err(sqlite_io_error)?;
        tx.execute("DELETE FROM indexed_db_records", [])
            .map_err(sqlite_io_error)?;
        tx.execute("DELETE FROM indexed_db_entries", [])
            .map_err(sqlite_io_error)?;
        for (origin, key, value) in rows {
            put_idb_row(&tx, origin, key, value).map_err(sqlite_io_error)?;
        }
        tx.commit().map_err(sqlite_io_error)
    }

    pub(super) fn load_extension_storage(&self) -> io::Result<Option<String>> {
        let conn = self.lock();
        conn.query_row(
            "SELECT payload FROM extension_storage WHERE id = 1",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(sqlite_io_error)
    }

    pub(super) fn save_extension_storage(&self, payload: &str) -> io::Result<()> {
        let conn = self.lock();
        conn.execute(
            "INSERT OR REPLACE INTO extension_storage (id, payload) VALUES (1, ?1)",
            params![payload],
        )
        .map_err(sqlite_io_error)?;
        Ok(())
    }

    pub(super) fn load_extension_prefs(&self) -> io::Result<Option<String>> {
        let conn = self.lock();
        conn.query_row(
            "SELECT payload FROM extension_prefs WHERE id = 1",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(sqlite_io_error)
    }

    pub(super) fn save_extension_prefs(&self, payload: &str) -> io::Result<()> {
        let conn = self.lock();
        conn.execute(
            "INSERT OR REPLACE INTO extension_prefs (id, payload) VALUES (1, ?1)",
            params![payload],
        )
        .map_err(sqlite_io_error)?;
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn query_count(&self, table: &str) -> i64 {
        let conn = self.lock();
        conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .expect("count query")
    }
}

fn put_idb_row(conn: &Connection, origin: &str, key: &str, value: &str) -> rusqlite::Result<()> {
    match parse_idb_key(key) {
        IndexedDbKey::Database { db_name } => {
            conn.execute(
                "INSERT OR REPLACE INTO indexed_db_databases (origin, db_name, meta) \
                 VALUES (?1, ?2, ?3)",
                params![origin, db_name, value],
            )?;
        }
        IndexedDbKey::Record {
            db_name,
            store_name,
            record_key,
        } => {
            conn.execute(
                "INSERT OR REPLACE INTO indexed_db_records \
                 (origin, db_name, store_name, record_key, value) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![origin, db_name, store_name, record_key, value],
            )?;
        }
        IndexedDbKey::Raw(raw) => {
            conn.execute(
                "INSERT OR REPLACE INTO indexed_db_entries (origin, key, value) \
                 VALUES (?1, ?2, ?3)",
                params![origin, raw, value],
            )?;
        }
    }
    Ok(())
}

fn open_and_init(path: &Path) -> rusqlite::Result<Connection> {
    if !path.exists() {
        let _ = private_fs::file_options().create(true).open(path);
    }
    let conn = Connection::open(path)?;
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = ON;
         PRAGMA busy_timeout = 5000;",
    )?;
    conn.execute_batch(SCHEMA_SQL)?;
    Ok(conn)
}

fn is_corrupt(error: &rusqlite::Error) -> bool {
    matches!(
        error.sqlite_error_code(),
        Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt)
    )
}

fn quarantine_corrupt(path: &Path) -> io::Result<()> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    if path.exists() {
        fs::rename(
            path,
            path.with_file_name(format!("profile.sqlite.corrupt.{stamp}")),
        )?;
    }
    for suffix in ["-wal", "-shm"] {
        let mut sidecar = path.as_os_str().to_owned();
        sidecar.push(suffix);
        let _ = fs::remove_file(PathBuf::from(sidecar));
    }
    Ok(())
}

fn sqlite_io_error(error: rusqlite::Error) -> io::Error {
    io::Error::other(error)
}

fn unix_millis(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(duration) => i64::try_from(duration.as_millis()).unwrap_or(i64::MAX),
        Err(error) => -i64::try_from(error.duration().as_millis()).unwrap_or(i64::MAX),
    }
}

fn millis_to_time(millis: i64) -> SystemTime {
    let duration = Duration::from_millis(millis.unsigned_abs());
    if millis >= 0 {
        UNIX_EPOCH + duration
    } else {
        UNIX_EPOCH.checked_sub(duration).unwrap_or(UNIX_EPOCH)
    }
}

fn same_site_token(value: SameSite) -> &'static str {
    match value {
        SameSite::Strict => "Strict",
        SameSite::Lax => "Lax",
        SameSite::None => "None",
        SameSite::Default => "Default",
    }
}

fn parse_same_site(raw: &str) -> io::Result<SameSite> {
    match raw {
        "Strict" => Ok(SameSite::Strict),
        "Lax" => Ok(SameSite::Lax),
        "None" => Ok(SameSite::None),
        "Default" => Ok(SameSite::Default),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "cookie same-site",
        )),
    }
}
