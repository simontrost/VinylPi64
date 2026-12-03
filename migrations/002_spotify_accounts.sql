-- Account identity survives disconnect so historical statistics stay readable.
CREATE TABLE IF NOT EXISTS spotify_accounts (
    account_id TEXT PRIMARY KEY NOT NULL,
    refresh_token TEXT,
    spotify_account_key TEXT UNIQUE,
    spotify_user_id TEXT,
    display_name TEXT,
    external_url TEXT,
    connected_at INTEGER NOT NULL DEFAULT (strftime('%s','now'))
);
CREATE TABLE IF NOT EXISTS spotify_account_seconds (
    account_id TEXT NOT NULL,
    year INTEGER NOT NULL,
    song_key TEXT NOT NULL,
    seconds REAL NOT NULL DEFAULT 0,
    PRIMARY KEY(account_id,year,song_key)
);
CREATE INDEX IF NOT EXISTS idx_account_events ON playback_events(spotify_account_id, occurred_at);
-- Existing library edits are global. Their proportional duration reductions
-- apply to the corresponding account duration buckets as well.
CREATE TRIGGER IF NOT EXISTS spotify_account_seconds_reduce
AFTER UPDATE OF seconds ON yearly_song_seconds
WHEN OLD.source='spotify' AND OLD.seconds>0 AND NEW.seconds<OLD.seconds
BEGIN
    UPDATE spotify_account_seconds SET seconds=seconds*MAX(0,NEW.seconds)/OLD.seconds
    WHERE year=OLD.year AND song_key=OLD.song_key;
END;
CREATE TRIGGER IF NOT EXISTS spotify_account_seconds_delete
AFTER DELETE ON yearly_song_seconds WHEN OLD.source='spotify'
BEGIN
    DELETE FROM spotify_account_seconds WHERE year=OLD.year AND song_key=OLD.song_key;
END;
INSERT OR IGNORE INTO spotify_accounts(account_id,refresh_token,spotify_user_id,display_name,external_url,connected_at)
SELECT COALESCE(NULLIF(spotify_user_id,''),NULLIF(account_id,'')),refresh_token,spotify_user_id,display_name,external_url,connected_at
FROM spotify_account WHERE COALESCE(NULLIF(spotify_user_id,''),NULLIF(account_id,'')) IS NOT NULL
AND NOT EXISTS(SELECT 1 FROM meta WHERE key='spotify_accounts_migrated');
INSERT OR IGNORE INTO meta(key,value)
SELECT 'spotify_active_account',account_id FROM spotify_accounts WHERE refresh_token IS NOT NULL
AND NOT EXISTS(SELECT 1 FROM meta WHERE key='spotify_accounts_migrated') ORDER BY connected_at LIMIT 1;
INSERT OR IGNORE INTO meta(key,value) VALUES('spotify_accounts_migrated','1');
-- Legacy credentials must not be left behind after disconnect.
DELETE FROM spotify_account;
