use anyhow::{Context, Result, ensure};
use chrono::{Datelike, Local};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

const LATEST: u32 = 4;

pub(super) fn initialize_schema(connection: &mut Connection) -> Result<()> {
    migrate(connection, Local::now().year())
}

fn migrate(connection: &mut Connection, year: i32) -> Result<()> {
    let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let version = if tx.table_exists(None, "meta")? {
        tx.query_row(
            "SELECT value FROM meta WHERE key='rust_schema_version'",
            [],
            |row| row.get::<_, String>(0),
        )
        .optional()?
        .map(|s| s.parse::<u32>())
        .transpose()
        .context("Invalid rust_schema_version")?
        .unwrap_or(0)
    } else {
        0
    };
    ensure!(
        version <= LATEST,
        "Unsupported database version {version} (maximum {LATEST})"
    );
    let legacy = version == 1 || (version == 0 && tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%')",
        [], |row| row.get::<_,bool>(0),
    )?);
    for step in (version + 1)..=LATEST {
        match step {
            1 => tx.execute_batch(include_str!("../../migrations/001_compatible.sql"))?,
            2 => {
                // Older builds always wrote version 1, even after Spotify migration.
                // Reconcile legacy columns once and respect the existing import guards.
                if version == 1 {
                    tx.execute_batch(include_str!("../../migrations/001_compatible.sql"))?;
                }
                if legacy {
                    reconcile_legacy_columns(&tx)?;
                }
                tx.execute_batch(include_str!("../../migrations/002_spotify_accounts.sql"))?;
                seed_totals(&tx, year)?;
            }
            3 => tx.execute_batch(include_str!("../../migrations/003_runtime.sql"))?,
            4 => tx.execute_batch(include_str!("../../migrations/004_collection.sql"))?,
            _ => anyhow::bail!("Missing migration {step}"),
        }
        tx.execute(
            "INSERT OR REPLACE INTO meta(key,value) VALUES('rust_schema_version',?)",
            [step.to_string()],
        )?;
    }
    tx.commit()?;
    Ok(())
}

fn reconcile_legacy_columns(tx: &Transaction<'_>) -> Result<()> {
    // Add columns introduced after earlier schema versions. The reference
    // database is built from the same bundled schema as a fresh installation.
    let reference = Connection::open_in_memory()?;
    reference.execute_batch(include_str!("../../migrations/001_compatible.sql"))?;
    let mut tables = reference.prepare(
        "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'",
    )?;
    let mut columns =
        reference.prepare("SELECT name,type,pk,dflt_value FROM pragma_table_info(?1)")?;
    for table in tables.query_map([], |row| row.get::<_, String>(0))? {
        let name = table?;
        let mut expected = columns.query([&name])?;
        while let Some(column) = expected.next()? {
            let key: String = column.get(0)?;
            if tx.column_exists(None, name.as_str(), key.as_str())? {
                continue;
            }
            let ty: String = column.get(1)?;
            let pk: i64 = column.get(2)?;
            ensure!(pk == 0, "Cannot migrate missing key {name}.{key}");
            tx.execute_batch(&format!("ALTER TABLE {name} ADD COLUMN {key} {ty}"))?;
            // SQLite cannot ADD a column with a non-constant default.
            // Populate old rows after the column has been added.
            if let Some(default) = column.get::<_, Option<String>>(3)? {
                tx.execute_batch(&format!(
                    "UPDATE {name} SET {key}={default} WHERE {key} IS NULL"
                ))?;
            }
        }
    }

    Ok(())
}

fn seed_totals(tx: &Transaction<'_>, year: i32) -> Result<()> {
    // Historical aggregates have no event timestamps. Seed the annual
    // snapshot exactly once rather than fabricating individual play events.
    for (source, table, key, albums, count, usage) in [
        (
            "vinyl",
            "songs",
            "song_key",
            "album_sessions",
            "session_count",
            "listening_totals",
        ),
        (
            "spotify",
            "spotify_songs",
            "track_id",
            "spotify_album_totals",
            "play_count",
            "spotify_listening_totals",
        ),
    ] {
        let marker = format!("annual_seed_{source}_v1");
        let seeded = tx
            .query_row("SELECT 1 FROM meta WHERE key=?", [&marker], |row| {
                row.get::<_, i64>(0)
            })
            .optional()?
            .is_some();
        if seeded {
            continue;
        }
        tx.execute(
            &format!("INSERT INTO yearly_plays(source,year,song_key,artist,title,album,count) SELECT ?,?,{key},artist,title,album,play_count FROM {table} WHERE play_count>0 ON CONFLICT DO NOTHING"),
            params![source, year],
        )?;
        tx.execute(
            &format!("INSERT INTO yearly_albums(source,year,album,count) SELECT ?,?,album,{count} FROM {albums} WHERE {count}>0 ON CONFLICT DO NOTHING"),
            params![source, year],
        )?;
        tx.execute(
            &format!("INSERT INTO yearly_usage(source,year,kind,seconds) SELECT ?,?,'listening',total_seconds FROM {usage} WHERE id=1 AND total_seconds>0 ON CONFLICT DO NOTHING"),
            params![source, year],
        )?;
        if source == "vinyl" {
            tx.execute("INSERT INTO yearly_usage(source,year,kind,seconds) SELECT 'vinyl',?,'pickup',total_seconds FROM pickup_usage_totals WHERE id=1 AND total_seconds>0 ON CONFLICT DO NOTHING", [year])?;
        }
        tx.execute(
            "INSERT INTO meta(key,value) VALUES(?,?)",
            params![marker, year.to_string()],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(c: &Connection) -> String {
        c.query_row(
            "SELECT value FROM meta WHERE key='rust_schema_version'",
            [],
            |r| r.get(0),
        )
        .unwrap()
    }

    #[test]
    fn legacy_upgrade_uses_import_year_once_across_new_year() -> Result<()> {
        let mut c = Connection::open_in_memory()?;
        c.execute_batch(include_str!("../../migrations/001_compatible.sql"))?;
        c.execute_batch("INSERT INTO meta VALUES('rust_schema_version','1');
            INSERT INTO songs(song_key,artist,title,play_count) VALUES('a','artist','song',8);
            INSERT INTO album_sessions(album,session_count) VALUES('album',3);
            UPDATE pickup_usage_totals SET total_seconds=42 WHERE id=1;
            INSERT INTO spotify_songs(track_id,artist,title,play_count) VALUES('b','artist','other',4);")?;
        migrate(&mut c, 2031)?;
        assert_eq!(version(&c), LATEST.to_string());
        migrate(&mut c, 2032)?;
        for (table, field, total) in [
            ("yearly_plays", "count", 12),
            ("yearly_albums", "count", 3),
            ("yearly_usage", "seconds", 42),
        ] {
            let result: (i32, i32, i64) = c.query_row(
                &format!("SELECT MIN(year), MAX(year), CAST(SUM({field}) AS INTEGER) FROM {table}"),
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            assert_eq!(result, (2031, 2031, total));
        }
        Ok(())
    }

    #[test]
    fn existing_seed_and_cache_survive_v1_upgrade() -> Result<()> {
        let mut c = Connection::open_in_memory()?;
        migrate(&mut c, 2024)?;
        c.execute_batch(
            "UPDATE meta SET value='1' WHERE key='rust_schema_version';
            INSERT INTO songs(song_key,artist,title,play_count) VALUES('a','artist','song',8);
            INSERT INTO rust_cache(key,payload,expires) VALUES('rec','{}',123);
            INSERT INTO yearly_usage VALUES('vinyl',2024,'pickup',12);",
        )?;
        migrate(&mut c, 2030)?;
        assert_eq!(
            c.query_row(
                "SELECT value FROM meta WHERE key='annual_seed_vinyl_v1'",
                [],
                |r| r.get::<_, String>(0)
            )?,
            "2024"
        );
        assert_eq!(
            c.query_row("SELECT COUNT(*) FROM yearly_plays", [], |r| r
                .get::<_, i64>(0))?,
            0
        );
        assert_eq!(
            c.query_row("SELECT expires FROM rust_cache", [], |r| r.get::<_, i64>(0))?,
            123
        );
        assert_eq!(
            c.query_row("SELECT year FROM yearly_usage", [], |r| r.get::<_, i32>(0))?,
            2024
        );
        Ok(())
    }

    #[test]
    fn unversioned_database_gets_missing_columns_without_losing_rows() -> Result<()> {
        let mut c = Connection::open_in_memory()?;
        c.execute_batch(
            "CREATE TABLE songs(song_key TEXT PRIMARY KEY,artist TEXT,title TEXT);
            INSERT INTO songs VALUES('a','artist','song');",
        )?;
        migrate(&mut c, 2030)?;
        assert_eq!(
            c.query_row("SELECT play_count FROM songs WHERE title='song'", [], |r| r
                .get::<_, i64>(0))?,
            0
        );
        assert!(c.column_exists(None, "songs", "duration_ms")?);
        Ok(())
    }

    #[test]
    fn failed_upgrade_rolls_back_schema_and_version() -> Result<()> {
        let mut c = Connection::open_in_memory()?;
        c.execute_batch(
            "CREATE TABLE meta(key TEXT PRIMARY KEY,value TEXT);
          INSERT INTO meta VALUES('rust_schema_version','1');
          CREATE TABLE spotify_accounts(broken INTEGER);",
        )?;
        assert!(migrate(&mut c, 2030).is_err());
        assert_eq!(version(&c), "1");
        assert!(!c.table_exists(None, "songs")?);
        Ok(())
    }

    #[test]
    fn refuse_newer_or_invalid_version() -> Result<()> {
        let mut c = Connection::open_in_memory()?;
        c.execute_batch("CREATE TABLE meta(key TEXT PRIMARY KEY,value TEXT);")?;
        for unsupported in ["999", "broken", "-1"] {
            c.execute(
                "INSERT OR REPLACE INTO meta VALUES('rust_schema_version',?)",
                [unsupported],
            )?;
            assert!(migrate(&mut c, 2030).is_err());
            assert_eq!(version(&c), unsupported);
            assert!(!c.table_exists(None, "songs")?);
        }
        Ok(())
    }
}
