-- Pressing-specific subset, never added on top of the album aggregates.
SELECT COUNT(*) FILTER (WHERE e.event_type='album_session') sessions,
       COUNT(*) FILTER (WHERE e.event_type='play') tracks,
       MAX(e.occurred_at) FILTER (WHERE e.event_type='play') last_played
FROM vinyl_event_releases v JOIN playback_events e ON e.id=v.event_id
WHERE v.release_id=?1 AND e.source='vinyl' AND e.event_type IN ('play','album_session')
