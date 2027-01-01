use crate::{
    config::Alexa as AlexaConfig,
    model::Track,
};
use anyhow::{Context, Result, ensure};
use reqwest::Client;
use serde_json::{Value, json};
use std::time::Duration;

pub struct Alexa {
    client: Client,
}

impl Alexa {
    pub fn new(client: Client) -> Self {
        Self { client }
    }

    pub async fn current(&self, cfg: &AlexaConfig) -> Result<Option<Track>> {
        if !cfg.enabled {
            return Ok(None);
        }

        let token = std::env::var("VINYLPI_HA_TOKEN")
            .context("VINYLPI_HA_TOKEN is not configured")?;

        ensure!(!token.trim().is_empty(), "Home Assistant token is empty");

        for entity in &cfg.entities {
            let url = format!(
                "{}/api/states/{}",
                cfg.base_url.trim_end_matches('/'),
                entity
            );

            let response = self.client
                .get(&url)
                .bearer_auth(&token)
                .timeout(Duration::from_secs(5))
                .send()
                .await?
                .error_for_status()?;

            let state: Value = response.json().await?;

            if let Some(track) = parse_track(&state, entity) {
                return Ok(Some(track));
            }
        }

        Ok(None)
    }
}


fn parse_track(state: &Value, entity: &str) -> Option<Track> {
    if state["state"] != "playing" {
        return None;
    }

    let a = &state["attributes"];

    let artist = a["media_artist"].as_str()?.trim();
    let title = a["media_title"].as_str()?.trim();

    if artist.is_empty() || title.is_empty() {
        return None;
    }

    Some(Track {
        artist: artist.to_owned(),
        title: title.to_owned(),
        album: a["media_album_name"].as_str().map(str::to_owned),
        cover_url: a["entity_picture"].as_str().map(str::to_owned),
        duration_ms: a["media_duration"]
            .as_f64()
            .map(|s| (s * 1000.0) as i64),
        progress_ms: a["media_position"]
            .as_f64()
            .map(|s| (s * 1000.0) as i64),
        extra: serde_json::Map::from_iter([
            ("is_playing".to_owned(), json!(true)),
            ("alexa_entity".to_owned(), json!(entity)),
        ]),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {


    use super::parse_track;
    use serde_json::json;

    #[test]
    fn paused_track_is_ignored() {
        let state = json!({
            "state": "paused",
            "attributes": {
                "media_artist": "Iron Maiden",
                "media_title": "The Clansman"
            }
        });
        assert!(parse_track(&state, "media_player.study").is_none());
    }


    #[test]
    fn missing_metadata_is_ignored() {
        let state = json!({
            "state": "playing",
            "attributes": {
                "media_artist": "Iron Maiden"
            }
        });
        assert!(parse_track(&state, "media_player.study").is_none());
    }


    #[test]
    fn playing_track_with_artwork() {
        let state = json!({
            "state": "playing",
            "attributes": {
                "media_artist": "Iron Maiden",
                "media_title": "The Clansman",
                "media_album_name": "Rock in Rio",
                "entity_picture": "https://example.com/cover.jpg",
                "media_duration": 559,
                "media_position": 3
            }
        });

        let track = parse_track(&state, "media_player.study").unwrap();

        assert_eq!(track.artist, "Iron Maiden");
        assert_eq!(track.title, "The Clansman");
        assert_eq!(track.album.as_deref(), Some("Rock in Rio"));
        assert_eq!(track.cover_url.as_deref(), Some("https://example.com/cover.jpg"));
        assert_eq!(track.duration_ms, Some(559000));
        assert_eq!(track.progress_ms, Some(3000));
    }


    #[test]
    fn missing_artwork_is_allowed() {
        let state = json!({
            "state": "playing",
            "attributes": {
                "media_artist": "Iron Maiden",
                "media_title": "The Clansman"
            }
        });

        let track = parse_track(&state, "media_player.study").unwrap();

        assert_eq!(track.artist, "Iron Maiden");
        assert_eq!(track.title, "The Clansman");
        assert!(track.cover_url.is_none());
    }

    #[test]
    fn alexa_configuration_defaults() {
        let cfg = crate::config::Config::default();

        assert!(!cfg.alexa.enabled);
        assert_eq!(cfg.alexa.poll_seconds, 5.0);
        assert!(cfg.alexa.entities.contains(&"media_player.study".to_owned()));
    }
}
