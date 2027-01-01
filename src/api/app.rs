use crate::{
    config::ConfigStore,
    db::Db,
    discogs::Discogs,
    display::{Display, Pixoo},
    engine::{Engine, Services},
    metadata::Metadata,
    model::Mode,
    net,
    spotify::Spotify,
    integrations::alexa::Alexa,
};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

pub struct App {
    pub(super) live_jobs: super::live::Jobs,
    pub root: PathBuf,
    pub data: PathBuf,
    pub config: Arc<ConfigStore>,
    pub db: Db,
    pub engine: Arc<Engine>,
    pub display: Arc<Display>,
    pub spotify: Arc<Spotify>,
    pub alexa: Arc<Alexa>,
    pub discogs: Arc<Discogs>,
    pub metadata: Arc<Metadata>,
    pub cancel: CancellationToken,
    pub tasks: TaskTracker,
    pub(super) templates: minijinja::Environment<'static>,
}
impl App {
    pub fn new(root: PathBuf, data: PathBuf, port: u16) -> Result<Arc<Self>> {
        let client = net::client()?;
        let config = Arc::new(ConfigStore::open(data.join("config.json"))?);
        let db = Db::open(&data.join("vinylpi.db"))?;
        let spotify = Arc::new(Spotify::new(client.clone(), db.clone()));
        let alexa = Arc::new(Alexa::new(client.clone()));
        let discogs = Arc::new(Discogs::new(client.clone(), db.clone()));
        let metadata = Arc::new(Metadata::new(client.clone(), db.clone()));
        let pixoo = Arc::new(Pixoo::new(client.clone(), config.clone()));
        let (display, display_rx) = Display::new(pixoo);
        let display = Arc::new(display);
        let (engine, engine_rx) = Engine::new();
        let tasks = TaskTracker::new();
        let cancel = CancellationToken::new();
        let mut templates = minijinja::Environment::new();
        templates.add_global("live_covers", crate::display::live::enabled());
        templates.set_loader(minijinja::path_loader(root.join("web/templates")));
        templates.add_function(
            "url_for",
            |endpoint: String,
             kwargs: minijinja::value::Kwargs|
             -> std::result::Result<String, minijinja::Error> {
                if endpoint == "static" {
                    return Ok(format!("/static/{}", kwargs.get::<String>("filename")?));
                };
                Ok(match endpoint.as_str() {
                    "pages.index" => "/".to_owned(),
                    s if s.starts_with("pages.") => format!(
                        "/{}.html",
                        s.trim_start_matches("pages.").trim_end_matches("_page")
                    ),
                    _ => String::new(),
                })
            },
        );
        // Settings HTML and its scripts must use the same schema. Derive the
        // cache key from the actual asset bytes, including local source updates.
        let static_root = root.join("web/static");
        templates.add_function(
            "settings_asset",
            move |filename: String| -> std::result::Result<String, minijinja::Error> {
                settings_asset_url(&static_root, &filename)
            },
        );
        let app = Arc::new(Self {
            live_jobs: Default::default(),
            root,
            data,
            config,
            db,
            engine,
            display,
            spotify,
            alexa,
            discogs,
            metadata,
            cancel,
            tasks,
            templates,
        });
        app.tasks.spawn(app.engine.clone().run(
            engine_rx,
            Services {
                config: app.config.clone(),
                db: app.db.clone(),
                display: app.display.clone(),
                spotify: app.spotify.clone(),
                alexa: app.alexa.clone(),
                discogs: app.discogs.clone(),
                metadata: app.metadata.clone(),
                client,
            },
            app.cancel.clone(),
        ));
        app.tasks.spawn(app.display.clone().run(
            display_rx,
            crate::display::DisplayRuntime {
                root: app.root.clone(),
                data: app.data.clone(),
                port,
                db: app.db.clone(),
                status: app.engine.status.clone(),
                cancel: app.cancel.clone(),
            },
        ));
        app.db.log("INFO", "VinylPi64 started");
        Ok(app)
    }
    pub async fn shutdown(&self) -> Result<()> {
        self.cancel.cancel();
        self.tasks.close();
        tokio::time::timeout(Duration::from_secs(30), self.tasks.wait())
            .await
            .context("Background tasks did not stop within 30 seconds")?;
        let db = self.db.clone();
        tokio::task::spawn_blocking(move || {
            db.with(|c| {
                c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
                Ok(())
            })
        })
        .await?
    }
    pub fn source(&self) -> Result<Value> {
        let mode = self.engine.get_mode();
        let spotify = self.spotify.status().unwrap_or_else(|error| {
            tracing::warn!(%error, "Unable to read Spotify connection status");
            json!({"ok":false,"configured":false,"connected":false})
        });
        Ok(
            json!({"ok":true,"mode":mode,"vinyl_running":mode==Mode::Vinyl,"spotify_running":mode==Mode::Spotify,"alexa_running":mode==Mode::Alexa,"spotify":spotify}),
        )
    }
}

fn settings_asset_url(
    static_root: &std::path::Path,
    filename: &str,
) -> std::result::Result<String, minijinja::Error> {
    if !crate::config::safe_relative(filename) {
        return Err(minijinja::Error::new(
            minijinja::ErrorKind::InvalidOperation,
            "Invalid settings asset path",
        ));
    }
    let content = std::fs::read(static_root.join(filename)).map_err(|error| {
        minijinja::Error::new(minijinja::ErrorKind::InvalidOperation, error.to_string())
    })?;
    let digest = format!("{:x}", Sha256::digest(content));
    Ok(format!("/static/{filename}?v={digest}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_asset_version_changes_with_content() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.js");
        std::fs::write(&path, "old schema").unwrap();
        let old = settings_asset_url(dir.path(), "config.js").unwrap();
        assert_eq!(old, settings_asset_url(dir.path(), "config.js").unwrap());
        std::fs::write(&path, "new schema").unwrap();
        let new = settings_asset_url(dir.path(), "config.js").unwrap();
        assert_ne!(old, new);
        assert!(new.starts_with("/static/config.js?v="));
        assert!(settings_asset_url(dir.path(), "../config.js").is_err());
    }
}
