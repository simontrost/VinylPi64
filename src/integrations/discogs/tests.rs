use super::*;

#[cfg(test)]
mod side_flip_tests {
    use super::*;

    fn matched(from: &str, to: &str) -> Track {
        let mut track = Track::default();
        track.extra.insert("discogs_release_id".into(), json!(10));
        track.extra.insert("discogs_side".into(), json!(from));
        track
            .extra
            .insert("discogs_expected_next_side".into(), json!(to));
        track
    }

    #[test]
    fn consecutive_side_transitions() {
        for (from, to) in [("a", "B"), ("B", "c"), ("C", "D"), ("D", "E"), ("E", "F")] {
            assert_eq!(
                side_flip_target(&matched(from, to)),
                Some(to.to_ascii_uppercase())
            );
        }
        for (from, to) in [
            ("A", "C"),
            ("B", "D"),
            ("D", "A"),
            ("A", "A"),
            ("A1", "B"),
            ("B", "A"),
        ] {
            assert!(
                side_flip_target(&matched(from, to)).is_none(),
                "{from} -> {to}"
            );
        }
        let mut no_release = matched("A", "B");
        no_release.extra.remove("discogs_release_id");
        assert!(side_flip_target(&no_release).is_none());
    }
}

#[cfg(test)]
mod index_track_position_tests {
    use super::*;

    fn wish_you_were_here_release() -> Value {
        json!({"tracklist":[
            {"type_":"index", "title":"Shine On You Crazy Diamond (1 - 5)","position":"", "sub_tracks":[
                {"position":"A1.1","title":"Part 1"},{"position":"A1.2","title":"Part 2"},
                {"position":"A1.3","title":"Part 3"},{"position":"A1.4","title":"Part 4"},
                {"position":"A1.5","title":"Part 5"}]},
            {"type_":"track","position":"A2","title":"Welcome To The Machine"},
            {"type_":"track","position":"B1","title":"Have A Cigar"},
            {"type_":"track","position":"B2","title":"Wish You Were Here"},
            {"type_":"index","position":"","title":"Shine On You Crazy Diamond (6 - 9)","sub_tracks":[
                {"position":"B3.1","title":"Part 6"},{"position":"B3.2","title":"Part 7"},
                {"position":"B3.3","title":"Part 8"},{"position":"B3.4","title":"Part 9"}]}
        ]})
    }

    #[test]
    fn nested_track_positions() {
        let release = wish_you_were_here_release();
        let entries = release_track_entries(&release);
        let positions = entries
            .iter()
            .map(|entry| effective_track_position(entry).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(positions, ["A1", "A2", "B1", "B2", "B3"]);
        let sides = positions
            .iter()
            .map(|p| side_for_position(p))
            .collect::<Vec<_>>();
        assert_eq!(sides, ["A", "A", "B", "B", "B"]);
        assert_eq!(
            effective_track_position(&json!({"position":"","type_":"index"})),
            None
        );
        assert_eq!(
            effective_track_position(
                &json!({"position":"","sub_tracks":[{"position":"A1.1"},{"position":"B2.1"}]})
            ),
            None
        );
    }

    #[test]
    fn repairs_cached_positions() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Db::open(&tmp.path().join("discogs.db")).unwrap();
        let release = wish_you_were_here_release();
        db.put_cache("discogs-release:9180570", &release, 86400)
            .unwrap();
        db.with(|conn| {
            conn.execute("INSERT INTO discogs_releases(release_id,title,artist) VALUES(9180570,'Wish You Were Here','Pink Floyd')", [])?;
            for (index, entry) in release_track_entries(&release).iter().enumerate() {
                let position = text(entry, "position");
                conn.execute("INSERT INTO discogs_tracks(release_id,track_index,position,side,title,artist,normalized_title,normalized_artist) VALUES(?,?,?,?,?,?,?,?)",
                    params![9180570, index as i64+1, position, side_for_position(&position), text(entry,"title"), "Pink Floyd", normalized(&text(entry,"title")), "pink floyd"])?;
            }
            Ok(())
        }).unwrap();
        let discogs = Discogs::new(reqwest::Client::new(), db);
        let data = discogs.tracklist(9180570).unwrap();
        assert_eq!(data["track_count"], 5);
        let tracks = data["tracks"].as_array().unwrap();
        assert_eq!(
            tracks
                .iter()
                .map(|t| t["position"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["A1", "A2", "B1", "B2", "B3"]
        );
        // Repair is idempotent, and matching sees the fixed physical side too.
        assert_eq!(
            discogs.tracklist(9180570).unwrap()["tracks"],
            data["tracks"]
        );
        let mut cfg = Config::default();
        cfg.discogs.enabled = true;
        let mut track = Track {
            artist: "Pink Floyd".into(),
            title: "Shine On You Crazy Diamond (1 - 5)".into(),
            album: Some("Wish You Were Here".into()),
            ..Default::default()
        };
        discogs.enrich(&mut track, &cfg, None).unwrap();
        assert_eq!(track.extra["discogs_position"], "A1");
        assert_eq!(track.extra["discogs_side"], "A");
        assert_eq!(track.extra["discogs_side_track_number"], 1);
        assert_eq!(track.extra["discogs_side_track_count"], 2);
    }
}

#[cfg(test)]
mod vinyl_matching_tests {
    use super::*;
    #[test]
    fn matches_title_variants() {
        assert_eq!(
            album_match_key("Wish You Were Here 50"),
            album_match_key("Wish You Were Here")
        );
        assert_eq!(
            album_match_key("Wish You Were Here 50th Anniversary"),
            "wish you were here"
        );
        assert_eq!(
            track_match_key("Shine On You Crazy Diamond (Pts. 1-5)"),
            track_match_key("Shine On You Crazy Diamond (Parts I-V)")
        );
        assert_ne!(
            track_match_key("Shine On You Crazy Diamond (Pts. 1-5)"),
            track_match_key("Shine On You Crazy Diamond (Parts VI-IX)")
        );
    }
    #[test]
    fn collection_aliases() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("discogs.db")).unwrap();
        let name = "Shine On You Crazy Diamond (Parts I-V)";
        db.with(|c| {
            c.execute("INSERT INTO discogs_releases(release_id,title,artist,cover_url) VALUES(123,'Wish You Were Here','Pink Floyd','https://example.com/original.jpg')", [])?;
            c.execute("INSERT INTO discogs_tracks(release_id,track_index,position,side,title,artist,normalized_title,normalized_artist) VALUES(123,1,'A1','A',?,'Pink Floyd',?,'pink floyd')",params![name,normalized(name)])?;
            Ok(())
        }).unwrap();
        let discogs = Discogs::new(reqwest::Client::new(), db);
        let mut cfg = Config::default();
        cfg.discogs.enabled = true;
        let mut track = Track {
            artist: "Pink Floyd".to_owned(),
            title: "Shine On You Crazy Diamond (Pts. 1-5)".to_owned(),
            album: Some("Wish You Were Here 50".to_owned()),
            ..Default::default()
        };
        discogs.enrich(&mut track, &cfg, None).unwrap();
        assert_eq!(track.extra["discogs_release_id"].as_i64(), Some(123));
        assert!((track.extra["discogs_confidence"].as_f64().unwrap() - 0.96).abs() < 1e-9);
        assert_eq!(track.album.as_deref(), Some("Wish You Were Here"));
    }
}

#[cfg(test)]
mod track_duration_tests {
    use super::*;

    #[test]
    fn parse_durations() {
        assert_eq!(duration_seconds("5:36"), Some(336));
        assert_eq!(duration_seconds("1:02:03"), Some(3723));
        assert_eq!(duration_seconds("5.36"), Some(336));
        for bad in [
            "",
            "0:00",
            "5",
            "5:60",
            "?:??",
            "5:xx",
            "5:03 extra",
            "999999999:00",
        ] {
            assert_eq!(duration_seconds(bad), None, "{bad}");
        }
        let index = json!({"title":"Suite","duration":"","sub_tracks":[
            {"title":"Part I","duration":"2:15"},
            {"title":"Part II","duration":"3:20"}
        ]});
        assert_eq!(entry_duration_seconds(&index), Some(335));
        assert_eq!(
            entry_duration_seconds(&json!({"sub_tracks":[
                {"duration":"2:15"},{"duration":""}
            ]})),
            None
        );
        assert_eq!(
            entry_duration_seconds(&json!({"duration":"8:00","sub_tracks":[
                {"duration":"2:15"},{"duration":"3:20"}
            ]})),
            Some(480)
        );
    }

    #[test]
    fn master_duration_alignment() {
        let local = vec![
            json!({"track_index":1,"title":"One of These Days","duration_seconds":null}),
            json!({"track_index":2,"title":"A Pillow Of Winds","duration_seconds":null}),
            json!({"track_index":3,"title":"Echoes","duration_seconds":1380}),
        ];
        let master = json!({"tracklist":[
            {"type_":"track","position":"1","title":"One Of These Days","duration":"5:56"},
            {"type_":"track","position":"2","title":"A Pillow of Winds","duration":"5:13"},
            {"type_":"track","position":"3","title":"Echoes","duration":"23:35"}
        ]});
        let mut tracks = local.clone();
        assert_eq!(supplement_track_durations(&mut tracks, &master, true), 2);
        assert_eq!(tracks[0]["duration_seconds"], 356);
        assert_eq!(tracks[0]["duration_approximate"], true);
        assert_eq!(tracks[1]["duration_seconds"], 313);
        assert_eq!(tracks[2]["duration_seconds"], 1380); // Exact value takes priority.
        assert!(tracks[2]["duration_approximate"].is_null());

        let wrong_order = json!({"tracklist":[
            {"title":"Echoes","duration":"23:35"},
            {"title":"A Pillow of Winds","duration":"5:13"},
            {"title":"One Of These Days","duration":"5:56"}
        ]});
        let mut unchanged = local.clone();
        assert_eq!(
            supplement_track_durations(&mut unchanged, &wrong_order, true),
            0
        );
        assert_eq!(unchanged, local);
        let missing_track = json!({"tracklist":[{"title":"One Of These Days","duration":"5:56"}]});
        assert_eq!(
            supplement_track_durations(&mut unchanged, &missing_track, true),
            0
        );
        assert_eq!(unchanged, local);
    }

    #[test]
    fn musicbrainz_duration_alignment() {
        let mut local = vec![
            json!({"title":"Don't Let Me Go", "duration_seconds":null}),
            json!({"title":"Kiss It Off Me", "duration_seconds":200}),
            json!({"title":"Heavenly", "duration_seconds":null}),
        ];
        let mb = json!({"media":[{"tracks":[
            {"title":"Don't Let Me Go", "length":264_200},
            {"recording":{"title":"Kiss It Off Me", "length":254_500}},
            {"title":"Heavenly", "length":null}
        ]}]});
        let durations = aligned_musicbrainz_durations(&local, &mb).unwrap();
        assert_eq!(durations, vec![Some(264), Some(255), None]);
        assert_eq!(supplement_musicbrainz_durations(&mut local, &durations), 1);
        assert_eq!(local[0]["duration_seconds"], 264);
        assert_eq!(local[0]["duration_approximate"], true);
        assert_eq!(local[0]["duration_source"], "musicbrainz");
        assert_eq!(local[1]["duration_seconds"], 200);
        assert!(local[1]["duration_approximate"].is_null());
        assert!(local[2]["duration_seconds"].is_null());

        let wrong = json!({"media":[{"tracks":[
            {"title":"Heavenly", "length":250_000},
            {"title":"Kiss It Off Me", "length":200_000},
            {"title":"Don't Let Me Go", "length":260_000}
        ]}]});
        assert!(aligned_musicbrainz_durations(&local, &wrong).is_none());
        let bonus = json!({"media":[{"tracks":[
            {"title":"Don't Let Me Go", "length":250_000},
            {"title":"Kiss It Off Me", "length":200_000},
            {"title":"Heavenly", "length":260_000},
            {"title":"Bonus", "length":100_000}
        ]}]});
        assert!(aligned_musicbrainz_durations(&local, &bonus).is_none());
    }

    #[test]
    fn repairs_cached_durations() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Db::open(&tmp.path().join("discogs.db")).unwrap();
        db.with(|conn| {
            conn.execute("INSERT INTO discogs_releases(release_id,title,artist) VALUES(555,'Meddle','Pink Floyd')", [])?;
            for (index, title, duration) in [
                (1, "One of These Days", None),
                (2, "A Pillow of Winds", Some(300)),
            ] {
                conn.execute(
                    "INSERT INTO discogs_tracks(release_id,track_index,title,artist,duration_seconds,normalized_title,normalized_artist) VALUES(555,?,?,?,?,?,?)",
                    params![index, title, "Pink Floyd", duration, normalized(title), "pink floyd"],
                )?;
            }
            Ok(())
        }).unwrap();
        db.put_cache(
            "discogs-release:555",
            &json!({"tracklist":[
                {"type_":"track","position":"A1","title":"One Of These Days","duration":"5:56"},
                {"type_":"track","position":"A2","title":"A Pillow of Winds","duration":"5:13"}
            ]}),
            86400,
        )
        .unwrap();
        let discogs = Discogs::new(reqwest::Client::new(), db);
        let first = discogs.tracklist(555).unwrap();
        assert_eq!(first["tracks"][0]["duration_seconds"], 356);
        assert_eq!(first["tracks"][1]["duration_seconds"], 300); // Preserve original pressing data.
        assert_eq!(first, discogs.tracklist(555).unwrap());
    }
}

#[cfg(test)]
mod shazam_typo_tests {
    use super::*;

    fn collection() -> (tempfile::TempDir, Discogs, Config, Track) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("vinyl.db")).unwrap();
        db.with(|c| {
            c.execute("INSERT INTO discogs_releases(release_id,title,artist) VALUES(42,'Brothers In Arms','Dire Straits')", [])?;
            for (index, title) in [(1, "Money for Nothing"), (2, "The Man's Too Strong"), (3, "Why Worry")] {
                c.execute("INSERT INTO discogs_tracks(release_id,track_index,title,artist,normalized_title,normalized_artist) VALUES(42,?,?,? ,?,?)",
                    params![index, title, "Dire Straits", normalized(title), normalized("Dire Straits")])?;
            }
            Ok(())
        }).unwrap();
        let mut cfg = Config::default();
        cfg.discogs.enabled = true;
        let matched = Track {
            artist: "Dire Straits".into(),
            title: "The Man's Too Strong".into(),
            album: Some("Brothers In Arms".into()),
            ..Default::default()
        };
        let discogs = Discogs::new(reqwest::Client::new(), db);
        (dir, discogs, cfg, matched)
    }

    #[test]
    fn matches_title_typo() {
        let (_dir, d, cfg, mut previous) = collection();
        d.enrich(&mut previous, &cfg, None).unwrap();
        assert_eq!(previous.extra["discogs_release_id"], 42);
        let mut typo = Track {
            artist: "Dire Straits".into(),
            title: "The Man's Too Stong".into(),
            ..Default::default()
        };
        d.enrich(&mut typo, &cfg, Some(&previous)).unwrap();
        assert_eq!(typo.title, "The Man's Too Strong");
        assert_eq!(typo.album.as_deref(), Some("Brothers In Arms"));
        assert_eq!(typo.identity(), previous.identity());
        assert_eq!(typo.extra["discogs_release_id"], 42);
        assert_eq!(typo.extra["shazam_original_title"], "The Man's Too Stong");
    }

    #[test]
    fn matches_album_context() {
        let (_dir, d, cfg, _previous) = collection();
        let mut typo = Track {
            artist: "Dire Straits".into(),
            title: "The Man's Too Stong".into(),
            album: Some("Brothers In Arms".into()),
            ..Default::default()
        };
        d.enrich(&mut typo, &cfg, None).unwrap();
        assert_eq!(typo.title, "The Man's Too Strong");
        assert_eq!(typo.extra["discogs_match_source"], "collection");
    }

    #[test]
    fn ambiguous_spelling_is_not_guessed() {
        let (_dir, d, cfg, mut previous) = collection();
        d.db.with(|c| {
            c.execute("UPDATE discogs_tracks SET title='The Man''s Too Stang',normalized_title='the man s too stang' WHERE release_id=42 AND track_index=3", [])?;
            Ok(())
        }).unwrap();
        d.enrich(&mut previous, &cfg, None).unwrap();
        let mut typo = Track {
            artist: "Dire Straits".into(),
            title: "The Man's Too Stong".into(),
            ..Default::default()
        };
        d.enrich(&mut typo, &cfg, Some(&previous)).unwrap();
        assert_eq!(typo.title, "The Man's Too Stong");
        assert!(!typo.extra.contains_key("discogs_release_id"));
    }

    #[test]
    fn rejects_unknown_tracks() {
        let (_dir, d, cfg, mut previous) = collection();
        d.enrich(&mut previous, &cfg, None).unwrap();
        let mut unrelated = Track {
            artist: "Dire Straits".into(),
            title: "New Unknown Song".into(),
            ..Default::default()
        };
        d.enrich(&mut unrelated, &cfg, Some(&previous)).unwrap();
        assert_eq!(unrelated.title, "New Unknown Song");
        assert!(!unrelated.extra.contains_key("discogs_release_id"));
        let mut another_artist = Track {
            artist: "Different Artist".into(),
            title: "The Man's Too Stong".into(),
            ..Default::default()
        };
        d.enrich(&mut another_artist, &cfg, Some(&previous))
            .unwrap();
        assert_eq!(another_artist.title, "The Man's Too Stong");
        let mut conflicting_album = Track {
            artist: "Dire Straits".into(),
            title: "The Man's Too Stong".into(),
            album: Some("Unrelated Record".into()),
            ..Default::default()
        };
        d.enrich(&mut conflicting_album, &cfg, Some(&previous))
            .unwrap();
        assert_eq!(conflicting_album.title, "The Man's Too Stong");
    }

    #[test]
    fn protects_short_titles() {
        let sim =
            |a: &str, b: &str| title_similarity(&track_match_key(a), &track_match_key(b), 0.88);
        assert_eq!(sim("One", "On"), 0.);
        assert_eq!(sim("Part 1", "Part 2"), 0.);
        assert!(sim("The Man's Too Stong", "The Man's Too Strong") > 0.9);
        assert_eq!(sim("Why Worry", "Why Hurry"), 0.);
    }
}

#[cfg(test)]
mod contextual_matching_tests {
    use super::*;

    fn fixture() -> (tempfile::TempDir, Discogs, Config) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("context.db")).unwrap();
        let mut cfg = Config::default();
        cfg.discogs.enabled = true;
        (dir, Discogs::new(reqwest::Client::new(), db), cfg)
    }

    fn release(d: &Discogs, id: i64, album: &str, artist: &str, tracks: &[(&str, &str, i64)]) {
        d.db.with(|c| {
            c.execute("INSERT INTO discogs_releases(release_id,title,artist) VALUES(?,?,?)", params![id,album,artist])?;
            for (index, (title, artist, duration)) in tracks.iter().enumerate() {
                let index = index as i64 + 1;
                c.execute("INSERT INTO discogs_tracks(release_id,track_index,position,side,title,artist,duration_seconds,normalized_title,normalized_artist) VALUES(?,?,?,'A',?,?,?,?,?)", params![id,index,format!("A{index}"),title,artist,duration,normalized(title),normalized(artist)])?;
            }
            Ok(())
        }).unwrap();
    }

    fn track(title: &str, artist: &str, album: Option<&str>) -> Track {
        Track {
            title: title.into(),
            artist: artist.into(),
            album: album.map(str::to_owned),
            ..Default::default()
        }
    }

    #[test]
    fn selected_pressing_resolves_equal_matches_but_requires_matching_audio_metadata() {
        let (_dir, d, cfg) = fixture();
        let artist = "Alice in Chains";
        release(&d, 1, "Jar of Flies", artist, &[("Nutshell", artist, 259)]);
        release(&d, 2, "Jar of Flies", artist, &[("Nutshell", artist, 259)]);
        release(&d, 3, "MTV Unplugged", artist, &[("Nutshell", artist, 298)]);
        release(&d, 4, "Dirt", artist, &[("Rooster", artist, 375)]);

        let studio = track("Nutshell", artist, Some("Jar of Flies"));
        let mut automatic = studio.clone();
        d.enrich(&mut automatic, &cfg, None).unwrap();
        assert!(!automatic.extra.contains_key("discogs_release_id"));

        let mut selected = studio.clone();
        d.enrich_with_selection(&mut selected, &cfg, None, Some(2))
            .unwrap();
        assert_eq!(selected.extra["discogs_release_id"], 2);
        assert_eq!(selected.extra["discogs_match_source"], "selected_release");

        let mut wrong_version = studio;
        d.enrich_with_selection(&mut wrong_version, &cfg, None, Some(3))
            .unwrap();
        assert!(!wrong_version.extra.contains_key("discogs_release_id"));

        let mut other_record = track("Rooster", artist, Some("Dirt"));
        d.enrich_with_selection(&mut other_record, &cfg, None, Some(2))
            .unwrap();
        assert_eq!(other_record.extra["discogs_release_id"], 4);
        assert_eq!(other_record.extra["discogs_match_source"], "collection");

        let mut unplugged = track("Nutshell (Live)", artist, Some("MTV Unplugged"));
        d.enrich_with_selection(&mut unplugged, &cfg, None, Some(2))
            .unwrap();
        assert_eq!(unplugged.extra["discogs_release_id"], 3);
    }

    #[test]
    fn matches_collaboration() {
        let aliases = [
            "North Star & Silver Lake",
            "North Star and Silver Lake",
            "North Star x Silver Lake",
            "North Star × Silver Lake",
            "North Star, Silver Lake",
            "Silver Lake with North Star",
            "North Star feat. Silver Lake",
            "North Star (Featuring Silver Lake)",
            "North Star / Silver Lake",
            "North Star + Silver Lake",
            "North Star ft. Silver Lake",
            "North Star; Silver Lake",
        ];
        for left in aliases {
            for right in aliases {
                assert!(artist_similarity(left, right) >= 0.98, "{left} / {right}");
            }
        }
        assert_eq!(
            artist_similarity("North Star & Silver Lake", "North Star & Silver Lakes"),
            0.
        );
        assert_eq!(
            artist_similarity("North Star & Silver Lake", "North Star"),
            0.
        );
        assert_eq!(
            artist_similarity("North Star, Silver Lake", "North Star, Silver Lake, Guest"),
            0.
        );
        assert_eq!(
            artist_similarity(
                "North Star feat. Silver Lake",
                "North Star feat. Other Guest"
            ),
            0.
        );
        assert_eq!(
            artist_similarity("North Star feat. Silver Lake", "North Star"),
            0.98
        );
        assert_eq!(
            artist_similarity("Earth, Wind & Fire", "Earth, Wind & Fire"),
            1.
        );
        assert_eq!(artist_similarity("Artist X", "Artist X"), 1.);
        assert_eq!(
            artist_similarity(
                "North Star, Silver Lake, and Guest",
                "Guest × Silver Lake × North Star"
            ),
            0.99
        );
        assert_eq!(
            artist_similarity(
                "North Star, Silver Lake, & Guest",
                "Guest, North Star, Silver Lake"
            ),
            0.99
        );
        assert_eq!(artist_similarity("Group 1 & Guest", "Group 2 & Guest"), 0.);
    }

    #[test]
    fn matches_compilation() {
        let (_dir, d, cfg) = fixture();
        release(
            &d,
            70,
            "Collected EPs",
            "North Star, Silver Lake",
            &[
                ("Night Train", "North Star, Silver Lake", 170),
                ("Other Song", "North Star, Silver Lake", 190),
            ],
        );
        release(
            &d,
            71,
            "Other Record",
            "North Star, Silver Lakes",
            &[("Night Train", "North Star, Silver Lakes", 170)],
        );
        for credit in ["North Star & Silver Lake", "Silver Lake x North Star"] {
            let mut recognized = track("night train", credit, Some("Night Train - Single"));
            d.enrich(&mut recognized, &cfg, None).unwrap();
            assert_eq!(recognized.extra["discogs_release_id"], 70);
            assert_eq!(recognized.extra["discogs_track_index"], 1);
            assert!(recognized.extra["discogs_confidence"].as_f64().unwrap() >= 0.72);
        }
    }

    #[test]
    fn matches_track_artist() {
        let (_dir, d, cfg) = fixture();
        release(
            &d,
            72,
            "Collected Works",
            "Various",
            &[("Rock & Roll", "North Star, Silver Lake", 180)],
        );
        // Neither the album nor the legacy normalized title/artist SQL keys
        // match. The distinct track-artist path must retrieve this candidate.
        let mut recognized = track(
            "Rock and Roll",
            "Silver Lake x North Star",
            Some("Original Single"),
        );
        d.enrich(&mut recognized, &cfg, None).unwrap();
        assert_eq!(recognized.extra["discogs_release_id"], 72);
    }

    #[test]
    fn rejects_ambiguous_pressings() {
        let (_dir, d, cfg) = fixture();
        for id in [73, 74] {
            release(
                &d,
                id,
                "Collected EPs",
                "North Star, Silver Lake",
                &[("Night Train", "North Star, Silver Lake", 180)],
            );
        }
        let mut recognized = track(
            "Night Train",
            "North Star & Silver Lake",
            Some("Original Single"),
        );
        d.enrich(&mut recognized, &cfg, None).unwrap();
        assert!(!recognized.extra.contains_key("discogs_release_id"));
    }

    #[test]
    fn matches_edit_variant() {
        let (_dir, d, cfg) = fixture();
        release(
            &d,
            1,
            "A Fictional Record",
            "Example Artist",
            &[("Neverevercominghome", "Example Artist", 190)],
        );
        let mut recognized = track(
            "Neverevacominghome",
            "Example Artist",
            Some("A Fictional Record"),
        );
        d.enrich(&mut recognized, &cfg, None).unwrap();
        assert_eq!(recognized.extra["discogs_release_id"], 1);
        assert_eq!(recognized.title, "Neverevercominghome");
        assert_eq!(
            recognized.extra["shazam_original_title"],
            "Neverevacominghome"
        );
        assert_eq!(recognized.duration_ms, Some(190_000));
        // Missing or conflicting album context must not permit the same fuzzy match.
        for album in [None, Some("An Unrelated Album")] {
            let mut recognized = track("Neverevacominghome", "Example Artist", album);
            d.enrich(&mut recognized, &cfg, None).unwrap();
            assert!(!recognized.extra.contains_key("discogs_release_id"));
        }
    }

    #[test]
    fn matches_alias_keys() {
        let (_dir, d, cfg) = fixture();
        release(
            &d,
            2,
            "Échos & Rêves",
            "Élan Ensemble",
            &[("Don't Stop – 2011 Remaster", "Élan Ensemble", 200)],
        );
        let mut recognized = track(
            "Dont Stop",
            "Elan Ensemble",
            Some("Echos and Reves (Deluxe Edition)"),
        );
        d.enrich(&mut recognized, &cfg, None).unwrap();
        assert_eq!(recognized.extra["discogs_release_id"], 2);
        assert_eq!(recognized.title, "Don't Stop – 2011 Remaster");
        let sim =
            |a: &str, b: &str| title_similarity(&track_match_key(a), &track_match_key(b), 0.88);
        assert_eq!(sim("Rock & Roll", "Rock and Roll"), 1.);
        assert_eq!(sim("Check-In / Check-Out", "Check In Check Out"), 1.);
        assert_eq!(sim("A Song feat. Guest", "A Song (Featuring Guest)"), 1.);
        assert_eq!(sim("A Song feat. Guest", "A Song (Featuring Other)"), 0.);
        assert_eq!(sim("Some Song - Live", "Some Song"), 0.);
        assert_eq!(
            sim("Some Song (First Remix)", "Some Song (Other Remix)"),
            0.
        );
        assert_eq!(sim("Some Song (Part II)", "Some Song (Part III)"), 0.);
        assert_eq!(sim("Some Song (2024)", "Some Song (2025)"), 0.);
    }

    #[test]
    fn matches_title_only() {
        let (_dir, d, cfg) = fixture();
        release(
            &d,
            3,
            "Collected Works",
            "Various",
            &[("A Particular Song", "Example Artist", 180)],
        );
        let mut recognized = track(
            "A Particular Song",
            "Example Artist",
            Some("Original Single"),
        );
        d.enrich(&mut recognized, &cfg, None).unwrap();
        assert_eq!(recognized.extra["discogs_release_id"], 3);
    }

    #[test]
    fn matches_performance_titles_omitted_from_tracklist() {
        let (_dir, d, cfg) = fixture();
        let artist = "Alice In Chains";
        release(
            &d,
            80,
            "MTV Unplugged",
            artist,
            &[("Nutshell", artist, 0), ("Brother", artist, 0)],
        );
        release(&d, 81, "Jar of Flies", artist, &[("Nutshell", artist, 259)]);
        release(&d, 82, "Sap", artist, &[("Brother", artist, 267)]);

        for (title, album, expected_title, index) in [
            ("Brother (Live)", "MTV Unplugged (Live)", "Brother", 2),
            (
                "Nutshell (Unplugged)",
                "The Essential Alice In Chains",
                "Nutshell",
                1,
            ),
        ] {
            let mut recognized = track(title, artist, Some(album));
            d.enrich(&mut recognized, &cfg, None).unwrap();
            assert_eq!(recognized.extra["discogs_release_id"], 80, "{title}");
            assert_eq!(recognized.extra["discogs_track_index"], index);
            assert_eq!(recognized.title, expected_title);
            assert_eq!(recognized.album.as_deref(), Some("MTV Unplugged"));
        }
    }

    #[test]
    fn performance_alias_requires_compatible_recording_context() {
        let (_dir, d, cfg) = fixture();
        let artist = "Example Artist";
        release(
            &d,
            84,
            "Studio Album",
            artist,
            &[("Second Song", artist, 190), ("Studio Song", artist, 200)],
        );
        release(
            &d,
            85,
            "Live at the Theatre",
            artist,
            &[("First Song", artist, 180), ("Second Song", artist, 190)],
        );
        for (title, album, duration_ms) in [
            ("Studio Song (Live)", "Studio Album (Live)", None),
            ("Second Song (Live)", "Selected Works", None),
            ("Second Song (Live)", "Live in the Park", None),
            ("Second Song (Unplugged)", "Live at the Theatre", None),
            ("Second Song (Remix)", "Live at the Theatre", None),
            (
                "Second Song [In Concert]",
                "Live at the Theatre",
                Some(80_000),
            ),
        ] {
            let mut recognized = track(title, artist, Some(album));
            recognized.duration_ms = duration_ms;
            d.enrich(&mut recognized, &cfg, None).unwrap();
            assert!(
                !recognized.extra.contains_key("discogs_release_id"),
                "{title} / {album}"
            );
        }

        let mut previous = track("First Song", artist, Some("Live at the Theatre"));
        d.enrich(&mut previous, &cfg, None).unwrap();
        assert_eq!(previous.extra["discogs_release_id"], 85);
        let mut next = track("Second Song – Live", artist, Some("Selected Works"));
        d.enrich(&mut next, &cfg, Some(&previous)).unwrap();
        assert_eq!(next.extra["discogs_release_id"], 85);
        assert_eq!(next.extra["discogs_track_index"], 2);
    }

    #[test]
    fn performance_alias_preserves_pressing_ambiguity() {
        let (_dir, d, cfg) = fixture();
        let artist = "Example Artist";
        for id in [86, 87] {
            release(
                &d,
                id,
                "Unplugged at the Theatre",
                artist,
                &[("Second Song", artist, 190)],
            );
        }
        let mut recognized = track("Second Song [Unplugged]", artist, Some("Selected Works"));
        d.enrich(&mut recognized, &cfg, None).unwrap();
        assert!(!recognized.extra.contains_key("discogs_release_id"));
    }

    #[test]
    fn requires_pressing_context() {
        let (_dir, d, mut cfg) = fixture();
        for id in [4, 5] {
            release(
                &d,
                id,
                "Shared Album",
                "Example Artist",
                &[
                    ("First Song", "Example Artist", 180),
                    ("Second Song", "Example Artist", 190),
                ],
            );
        }
        let mut recognized = track("Second Song", "Example Artist", Some("Shared Album"));
        d.enrich(&mut recognized, &cfg, None).unwrap();
        assert!(!recognized.extra.contains_key("discogs_release_id"));
        let mut previous = track("First Song", "Example Artist", Some("Shared Album"));
        previous.extra.insert("discogs_release_id".into(), json!(5));
        previous
            .extra
            .insert("discogs_track_index".into(), json!(1));
        d.enrich(&mut recognized, &cfg, Some(&previous)).unwrap();
        assert_eq!(recognized.extra["discogs_release_id"], 5);
        cfg.discogs.sequence_matching = false;
        let mut unanchored = track("Second Song", "Example Artist", Some("Shared Album"));
        d.enrich(&mut unanchored, &cfg, Some(&previous)).unwrap();
        assert!(!unanchored.extra.contains_key("discogs_release_id"));
    }

    #[test]
    fn rejects_weak_match() {
        let (_dir, d, mut cfg) = fixture();
        release(
            &d,
            6,
            "A Fictional Record",
            "Example Artist",
            &[("Neverevercominghome", "Example Artist", 190)],
        );
        let mut recognized = track(
            "Neverevacominghome",
            "Example Artist",
            Some("A Fictional Record"),
        );
        recognized.duration_ms = Some(60_000);
        d.enrich(&mut recognized, &cfg, None).unwrap();
        assert!(!recognized.extra.contains_key("discogs_release_id"));
        recognized.duration_ms = None;
        cfg.discogs.min_match_confidence = 0.99;
        d.enrich(&mut recognized, &cfg, None).unwrap();
        assert!(!recognized.extra.contains_key("discogs_release_id"));
    }
}
