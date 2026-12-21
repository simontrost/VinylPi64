-- Keep personal data across full replacements of the Discogs cache.
CREATE TABLE IF NOT EXISTS record_preferences (
    release_id INTEGER PRIMARY KEY,
    rating INTEGER NOT NULL CHECK (rating BETWEEN 0 AND 5),
    notes TEXT NOT NULL,
    color TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS vinyl_event_releases (
    event_id INTEGER PRIMARY KEY REFERENCES playback_events(id) ON DELETE CASCADE,
    release_id INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_vinyl_event_release ON vinyl_event_releases(release_id);
