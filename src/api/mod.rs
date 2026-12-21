mod app;
mod assets;
mod audio;
mod automation;
mod config;
mod discogs;
mod error;
mod live;
mod logs;
mod metadata;
mod pages;
mod pixoo;
mod playback;
mod request;
mod security;
mod spotify;
mod stats;
mod system;
mod update;

pub use app::App;
use axum::{
    Router,
    extract::DefaultBodyLimit,
    middleware,
    routing::{delete, get, post},
};
pub use error::ApiError;
use std::sync::Arc;
use tower_http::services::ServeDir;

pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/", get(pages::page))
        .route("/index.html", get(pages::page))
        .route("/settings.html", get(pages::page))
        .route("/stats.html", get(pages::page))
        .route("/library.html", get(pages::page))
        .route("/collection.html", get(pages::page))
        .route("/recent.html", get(pages::page))
        .route("/pixoo.html", get(pages::page))
        .route("/logs.html", get(pages::page))
        .route("/about.html", get(pages::page))
        .route("/api/events", get(pages::events))
        .route("/api/font", post(assets::upload_font))
        .route("/api/fallback-image", post(assets::upload_image))
        .route("/api/health", get(system::health))
        .route("/api/update/notes", get(update::installed_notes))
        .route("/api/update/status", get(update::update_status))
        .route("/api/update/progress", get(update::update_progress))
        .route("/api/update/install", post(update::update_install))
        .route(
            "/api/config",
            get(config::config_get).post(config::config_update),
        )
        .route("/api/config/reset", post(config::config_reset))
        .route(
            "/api/audio-calibration/start",
            post(audio::audio_calibration_start),
        )
        .route(
            "/api/audio-calibration/measure",
            post(audio::audio_calibration_measure),
        )
        .route(
            "/api/audio-calibration/end",
            post(audio::audio_calibration_end),
        )
        .route("/api/audio-devices", get(audio::audio_devices))
        .route("/api/status", get(playback::status))
        .route(
            "/api/source",
            get(playback::source_get).post(playback::source_update),
        )
        .route("/api/recognizer/status", get(playback::recognizer_status))
        .route("/api/recognizer/start", post(playback::recognizer_start))
        .route("/api/recognizer/stop", post(playback::recognizer_stop))
        .route("/api/spotify/status", get(spotify::spotify_status))
        .route(
            "/api/spotify/albums/{id}/tracks",
            get(spotify::spotify_album_tracks),
        )
        .route("/api/spotify/auth-url", get(spotify::spotify_auth_url))
        .route("/api/spotify/callback", get(spotify::spotify_callback))
        .route("/api/spotify/disconnect", post(spotify::spotify_disconnect))
        .route("/api/spotify/select", post(spotify::spotify_select))
        .route("/api/stats/accounts", get(stats::stats_accounts))
        .route("/api/discogs/status", get(discogs::discogs_status))
        .route("/api/discogs/connect", post(discogs::discogs_connect))
        .route("/api/discogs/sync", post(discogs::discogs_sync))
        .route("/api/discogs/folders", get(discogs::discogs_folders))
        .route("/api/discogs/random", get(discogs::discogs_random))
        .route("/api/discogs/collection", get(discogs::discogs_collection))
        .route("/api/discogs/value", get(discogs::collection_value))
        .route(
            "/api/discogs/add/{id}",
            get(discogs::preview_add).post(discogs::add_release),
        )
        .route("/api/discogs/barcode/{code}", get(discogs::barcode))
        .route(
            "/api/discogs/releases/{id}/value",
            get(discogs::record_value),
        )
        .route(
            "/api/discogs/selection",
            post(discogs::select_record).delete(discogs::clear_record),
        )
        .route(
            "/api/discogs/selection/{selection}/accept",
            post(discogs::accept_record),
        )
        .route(
            "/api/discogs/releases/{id}/pressing",
            get(discogs::shelf_pressing),
        )
        .route(
            "/api/discogs/releases/{id}/personal",
            post(discogs::save_personal),
        )
        .route(
            "/api/discogs/releases/{id}/tracklist",
            get(discogs::release_tracklist),
        )
        .route("/api/pixoo/status", get(pixoo::pixoo_status))
        .route("/api/pixoo/brightness", post(pixoo::pixoo_brightness))
        .route("/api/pixoo/channel", post(pixoo::pixoo_channel))
        .route("/api/pixoo/reboot", post(pixoo::pixoo_reboot))
        .route("/api/pixoo/play-remote", post(pixoo::pixoo_play_remote))
        .route("/api/pixoo/selected-gif", post(pixoo::pixoo_selected_gif))
        .route("/api/pixoo/liked-gifs", get(pixoo::pixoo_liked_gifs))
        .route(
            "/api/pixoo/discover-and-save",
            post(pixoo::pixoo_discover_and_save),
        )
        .route("/api/pixoo/scan", post(pixoo::pixoo_scan))
        .route("/api/pixoo/select", post(pixoo::pixoo_select))
        .route("/api/pixoo/animation/{name}", get(pixoo::animation))
        .route("/api/stats", get(stats::stats))
        .route("/api/stats/search", get(stats::stats_search))
        .route("/api/stats/song/delete", post(stats::stats_song_delete))
        .route("/api/stats/song/edit", post(stats::stats_song_edit))
        .route("/api/stats/recent", get(stats::stats_recent))
        .route("/api/stats/years", get(stats::stats_years))
        .route("/api/stats/events", get(stats::stats_events))
        .route("/api/stats/share-card", get(stats::stats_share_card))
        .route("/api/fallback-images", get(assets::fallback_images))
        .route("/api/fonts", get(assets::fonts))
        .route("/api/font-preview/{*name}", get(assets::font_preview))
        .route("/api/font-file/{*name}", get(assets::font_file))
        .route("/api/font/{*name}", delete(assets::delete_font))
        .route("/api/fallback-image/{*name}", delete(assets::delete_image))
        .route("/api/lyrics", get(metadata::lyrics))
        .route("/api/shazam/info", get(metadata::shazam_info))
        .route("/api/ha/music_mode/on", post(automation::mode_on))
        .route("/api/ha/music_mode/off", post(automation::mode_off))
        .route("/api/ha/on", post(automation::power_on))
        .route("/api/ha/off", post(automation::power_off))
        .route(
            "/api/live-covers/{id}",
            get(live::status).post(live::start).delete(live::delete),
        )
        .route("/api/live-covers/{id}/source/{source}", get(live::source))
        .route("/api/live-covers/{id}/upload", post(live::upload))
        .route("/api/live-covers/{id}/save", post(live::save_upload))
        .route("/api/live-covers/{id}/preview", get(live::preview))
        .route("/api/logs", get(logs::logs))
        .route("/api/logs/summary", get(logs::logs_summary))
        .route("/api/logs/clear", post(logs::logs_clear))
        .route("/uploads/{*path}", get(assets::upload_file))
        .nest_service("/static", ServeDir::new(app.root.join("web/static")))
        .nest_service(
            "/assets/readme",
            ServeDir::new(app.root.join("assets/readme")),
        )
        .layer(DefaultBodyLimit::max(4 * 1024 * 1024 + 64 * 1024))
        .layer(middleware::from_fn(security::security))
        .with_state(app)
}
