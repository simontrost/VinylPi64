WITH lengths AS (
    SELECT release_id, group_concat(title, char(10)) track_titles,
           CASE WHEN COUNT(*)=COUNT(NULLIF(duration_seconds,0))
                THEN SUM(duration_seconds) END runtime
    FROM discogs_tracks GROUP BY release_id
)
SELECT r.release_id,r.title,r.artist,COALESCE(r.folder_id,0) folder_id,
       r.year,r.country,r.label,r.catalog_number,r.format_text,r.date_added,r.thumb_url,
       p.color vinyl_color,COALESCE(p.rating,0) rating,l.runtime,l.track_titles,
       COALESCE(NULLIF(r.cover_url,''),r.thumb_url) cover_url,
       (SELECT group_concat(json_extract(b.value,'$.value'),'|')
          FROM json_each(c.payload,'$.identifiers') b
         WHERE json_extract(b.value,'$.type')='Barcode') barcodes,
       (SELECT json_extract(f.value,'$.text') FROM json_each(c.payload,'$.formats') f
         WHERE json_extract(f.value,'$.name')='Vinyl' LIMIT 1) variant,
       json_extract(c.payload,'$.master_id') master_id
FROM discogs_releases r
LEFT JOIN record_preferences p USING(release_id)
LEFT JOIN lengths l USING(release_id)
LEFT JOIN rust_cache c ON c.key='discogs-release:' || r.release_id AND json_valid(c.payload)
ORDER BY r.artist COLLATE NOCASE,r.title COLLATE NOCASE,r.release_id
