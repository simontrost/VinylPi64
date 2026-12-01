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
};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

pub struct App {
    pub root: PathBuf,
    pub data: PathBuf,
    pub config: Arc<ConfigStore>,
    pub db: Db,
    pub engine: Arc<Engine>,
    pub display: Arc<Display>,
    pub spotify: Arc<Spotify>,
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
        let discogs = Arc::new(Discogs::new(client.clone(), db.clone()));
        let metadata = Arc::new(Metadata::new(client.clone(), db.clone()));
        let pixoo = Arc::new(Pixoo::new(client.clone(), config.clone()));
        let (display, display_rx) = Display::new(pixoo);
        let display = Arc::new(display);
        let (engine, engine_rx) = Engine::new();
        let tasks = TaskTracker::new();
        let cancel = CancellationToken::new();
        let mut templates = minijinja::Environment::new();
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
        let app = Arc::new(Self {
            root,
            data,
            config,
            db,
            engine,
            display,
            spotify,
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
            json!({"ok":true,"mode":mode,"vinyl_running":mode==Mode::Vinyl,"spotify_running":mode==Mode::Spotify,"spotify":spotify}),
        )
    }
}
