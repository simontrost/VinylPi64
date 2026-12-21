SELECT artist,album,SUM(plays) plays,MAX(last_played) last_played,SUM(recent) recent
FROM (
    SELECT artist,album,SUM(count) plays,NULL last_played,0 recent
    FROM yearly_plays WHERE source='vinyl' GROUP BY artist,album
    UNION ALL
    SELECT artist,album,0,MAX(occurred_at),SUM(occurred_at>=unixepoch()-2592000)
    FROM playback_events WHERE source='vinyl' AND event_type='play' GROUP BY artist,album
)
GROUP BY artist,album
