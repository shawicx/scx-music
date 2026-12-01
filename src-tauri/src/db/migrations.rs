const INIT_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS songs (
    id           TEXT PRIMARY KEY,
    title        TEXT NOT NULL,
    artist       TEXT NOT NULL DEFAULT '',
    album        TEXT NOT NULL DEFAULT '',
    duration     TEXT NOT NULL,
    duration_secs REAL NOT NULL,
    quality      TEXT NOT NULL DEFAULT '',
    file_path    TEXT NOT NULL UNIQUE,
    art_gradient TEXT NOT NULL DEFAULT '',
    genre        TEXT NOT NULL DEFAULT '',
    file_size    INTEGER NOT NULL DEFAULT 0,
    created_at   TEXT DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS playlists (
    id         TEXT PRIMARY KEY,
    name       TEXT NOT NULL,
    sort_order INTEGER NOT NULL DEFAULT 0,
    created_at TEXT DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS playlist_songs (
    playlist_id TEXT NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
    song_id     TEXT NOT NULL REFERENCES songs(id) ON DELETE CASCADE,
    sort_order  INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (playlist_id, song_id)
);

CREATE TABLE IF NOT EXISTS settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS lyrics (
    song_id     TEXT PRIMARY KEY,
    raw_lrc     TEXT,
    source      TEXT NOT NULL,
    offset_secs REAL NOT NULL DEFAULT 0.0
);

CREATE INDEX IF NOT EXISTS idx_songs_artist ON songs(artist);
CREATE INDEX IF NOT EXISTS idx_songs_album ON songs(album);
CREATE INDEX IF NOT EXISTS idx_songs_title ON songs(title);
CREATE INDEX IF NOT EXISTS idx_songs_created_at ON songs(created_at);
CREATE INDEX IF NOT EXISTS idx_songs_genre ON songs(genre);
CREATE INDEX IF NOT EXISTS idx_playlist_songs_playlist ON playlist_songs(playlist_id);
CREATE INDEX IF NOT EXISTS idx_playlist_songs_playlist_position ON playlist_songs(playlist_id, sort_order);

INSERT OR IGNORE INTO playlists (id, name, sort_order) VALUES ('fav', '我喜欢的', 0);
";

const V6_PLAY_HISTORY: &str = "
CREATE TABLE IF NOT EXISTS play_history (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    song_id       TEXT NOT NULL REFERENCES songs(id) ON DELETE CASCADE,
    played_at     TEXT NOT NULL DEFAULT (datetime('now')),
    duration_secs REAL NOT NULL DEFAULT 0.0
);

CREATE INDEX IF NOT EXISTS idx_play_history_song ON play_history(song_id);
CREATE INDEX IF NOT EXISTS idx_play_history_played_at ON play_history(played_at);
";

/// V7：lyrics.fetched_at（Unix 秒），记录缓存写入时间，用于 `source='none'` 负缓存过期判断。
/// 存量行为 NULL，视为已过期，下次播放重新查询。
const V7_LYRICS_FETCHED_AT: &str = "
ALTER TABLE lyrics ADD COLUMN fetched_at INTEGER;
";

/// 表中是否已有某列（`ALTER TABLE ADD COLUMN` 不支持 IF NOT EXISTS，用于迁移幂等）。
fn column_exists(
    conn: &rusqlite::Connection,
    table: &str,
    column: &str,
) -> Result<bool, Box<dyn std::error::Error>> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let name: String = row.get(1)?;
        if name == column {
            return Ok(true);
        }
    }
    Ok(false)
}

pub fn run_migrations(conn: &rusqlite::Connection) -> Result<(), Box<dyn std::error::Error>> {
    conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;")?;
    conn.execute_batch(INIT_SCHEMA)?;

    // V6: play_history table + songs cache fields
    let play_history_exists: bool = conn
        .query_row(
            "SELECT COUNT(*) > 0 FROM sqlite_master WHERE type='table' AND name='play_history'",
            [],
            |row| row.get(0),
        )
        .unwrap_or(false);

    if !play_history_exists {
        conn.execute_batch(V6_PLAY_HISTORY)?;

        // Add cache columns to songs table (idempotent via try-catch style)
        let _ = conn.execute_batch(
            "ALTER TABLE songs ADD COLUMN play_count INTEGER NOT NULL DEFAULT 0;",
        );
        let _ = conn.execute_batch(
            "ALTER TABLE songs ADD COLUMN total_play_duration REAL NOT NULL DEFAULT 0.0;",
        );
    }

    // V7: lyrics.fetched_at（负缓存过期时间戳；存量行保持 NULL = 已过期）
    if !column_exists(conn, "lyrics", "fetched_at")? {
        conn.execute_batch(V7_LYRICS_FETCHED_AT)?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrations_are_idempotent_and_add_lyrics_fetched_at() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        run_migrations(&conn).unwrap();
        run_migrations(&conn).unwrap();

        assert!(column_exists(&conn, "lyrics", "fetched_at").unwrap());
        assert!(column_exists(&conn, "lyrics", "song_id").unwrap());
        assert!(!column_exists(&conn, "lyrics", "nope").unwrap());
        // 新列为可空，旧行插入语句（不含该列）仍然合法
        conn.execute(
            "INSERT INTO lyrics (song_id, raw_lrc, source, offset_secs) VALUES ('s1', NULL, 'none', 0.0)",
            [],
        )
        .unwrap();
        let fetched_at: Option<i64> = conn
            .query_row("SELECT fetched_at FROM lyrics WHERE song_id = 's1'", [], |row| row.get(0))
            .unwrap();
        assert_eq!(fetched_at, None);
    }
}
