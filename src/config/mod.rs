mod types;
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
};
use tokio::sync::watch;
pub use types::*;

impl Default for Config {
    fn default() -> Self {
        serde_json::from_str(include_str!("../../config/default.json"))
            .expect("bundled configuration")
    }
}

pub fn merge(base: &mut Value, update: Value) {
    match (base, update) {
        (Value::Object(a), Value::Object(b)) => {
            for (k, v) in b {
                merge(a.entry(k).or_insert(Value::Null), v);
            }
        }
        (a, b) => *a = b,
    }
}
impl Config {
    pub fn from_value(mut value: Value) -> Result<Self> {
        ensure!(value.is_object(), "Configuration must be an object");
        if let Some(d) = value.get_mut("discogs").and_then(Value::as_object_mut) {
            d.remove("token");
            d.remove("token_configured");
            d.remove("prefer_collection");
            d.remove("infer_unrecognized_next");
        }
        // Legacy failure counts have no mode-independent time conversion.
        if let Some(fallback) = value.get_mut("fallback").and_then(Value::as_object_mut) {
            fallback.remove("allowed_failures");
        }
        let mut defaults = serde_json::to_value(Self::default())?;
        merge(&mut defaults, value);
        let mut cfg: Self =
            serde_json::from_value(defaults).context("Invalid configuration field type")?;
        // Diagnostic logging is always enabled, including for older saved configs.
        cfg.debug.logs = true;
        cfg.validate()?;
        Ok(cfg)
    }
    pub fn validate(&self) -> Result<()> {
        fn range(name: &str, v: f64, min: f64, max: f64) -> Result<()> {
            ensure!(
                v.is_finite() && v >= min && v <= max,
                "{name} must be between {min} and {max}"
            );
            Ok(())
        }
        ensure!(
            self.image.live_cover_daily_limit <= 100,
            "Living cover daily limit must be between 0 and 100"
        );
        range("audio.sample_seconds", self.audio.sample_seconds, 1., 30.)?;
        let progressive = &self.audio.progressive;
        range(
            "progressive minimum duration",
            progressive.min_seconds,
            2.,
            12.,
        )?;
        range(
            "progressive maximum duration",
            progressive.max_seconds,
            2.,
            12.,
        )?;
        range(
            "progressive retry interval",
            progressive.retry_interval_seconds,
            1.,
            6.,
        )?;
        ensure!(
            progressive.min_seconds <= progressive.max_seconds,
            "Progressive minimum duration must not exceed maximum duration"
        );
        ensure!(
            self.audio.pickup_usage.start_threshold_dbfs
                > self.audio.pickup_usage.stop_threshold_dbfs,
            "Pickup start threshold must exceed stop threshold"
        );
        ensure!(
            [8000., 16000., 22050., 32000., 44100., 48000., 96000.]
                .contains(&self.audio.sample_rate),
            "Unsupported sample rate"
        );
        ensure!(
            [1., 2.].contains(&self.audio.channels),
            "audio.channels must be 1 or 2"
        );
        for n in &self.audio.adaptive_sample.failure_durations_seconds {
            range("adaptive sample", *n, 1., 30.)?;
        }
        range("shazam timeout", self.shazam.timeout_seconds, 1., 60.)?;
        range("Spotify polling", self.spotify.poll_seconds, 1., 60.)?;
        range("Pixoo timeout", self.divoom.timeout, 0.1, 10.)?;
        ensure!(
            self.image.canvas_size == 64.,
            "Pixoo 64 requires a 64x64 canvas"
        );
        for (name, n, min, max) in [
            ("cover_size", self.image.cover_size, 0., 64.),
            ("font_size", self.image.font_size, 1., 32.),
            ("top_margin", self.image.top_margin, 0., 63.),
            (
                "line_spacing_margin",
                self.image.line_spacing_margin,
                0.,
                32.,
            ),
            ("margin_image_text", self.image.margin_image_text, 0., 64.),
            ("marquee_speed", self.image.marquee_speed, 1., 200.),
            ("sleep_seconds", self.image.sleep_seconds, 0.001, 5.),
            ("preview_scale", self.image.preview_scale, 1., 32.),
            ("loop delay", self.behavior.loop_delay_seconds, 0.1, 60.),
            ("min confidence", self.discogs.min_match_confidence, 0., 1.),
        ] {
            range(name, n, min, max)?;
        }
        for color in [&self.image.manual_bg_color, &self.image.text_color] {
            ensure!(color.len() == 3, "Colors require three RGB bytes");
        }
        for path in [
            &self.image.font_path,
            &self.fallback.image_path,
            &self.fallback.side_flip_image_path,
        ] {
            ensure!(
                path.is_empty() || safe_relative(path),
                "Asset path must be relative and inside assets"
            );
            ensure!(
                path.is_empty() || path.replace('\\', "/").starts_with("assets/"),
                "Asset must be inside assets/"
            );
        }
        for (name, n) in [
            ("run-out lower", self.behavior.runout_min_dbfs),
            ("run-out upper / music", self.behavior.runout_max_dbfs),
            ("wake", self.behavior.vinyl_auto_wake_threshold_dbfs),
            ("sleep", self.behavior.vinyl_audio_sleep_threshold_dbfs),
            ("pickup start", self.audio.pickup_usage.start_threshold_dbfs),
            ("pickup stop", self.audio.pickup_usage.stop_threshold_dbfs),
        ] {
            range(name, n, -120., 0.)?;
        }
        ensure!(
            self.behavior.runout_min_dbfs < self.behavior.runout_max_dbfs,
            "Run-out lower threshold must be below upper threshold"
        );
        range(
            "run-out confirmation",
            self.behavior.runout_confirm_seconds,
            5.,
            120.,
        )?;
        range(
            "prediction failures",
            self.behavior.prediction_min_failures,
            1.,
            30.,
        )?;
        range(
            "unknown prediction duration limit",
            self.behavior.prediction_unknown_max_seconds,
            30.,
            1800.,
        )?;
        ensure!(
            self.behavior.prediction_min_failures.fract() == 0.,
            "Prediction failures must be an integer"
        );
        for n in [
            self.behavior.vinyl_auto_wake_confirm_seconds,
            self.behavior.vinyl_audio_sleep_confirm_seconds,
            self.audio.pickup_usage.start_confirm_seconds,
            self.audio.pickup_usage.stop_confirm_seconds,
        ] {
            range("confirmation duration", n, 0.1, 600.)?;
        }
        for n in [
            self.behavior.stats_min_consecutive,
            self.behavior.vinyl_auto_sleep_iterations,
            self.spotify.auto_sleep_iterations,
        ] {
            range("iteration count", n, 1., 1000.)?;
            ensure!(n.fract() == 0., "Iteration count must be integral");
        }
        range("fallback delay", self.fallback.after_seconds, 1., 600.)?;
        ensure!(
            ["none", "community_gif", "brightness_off"]
                .contains(&self.pixoo_automations.off_action.as_str()),
            "Invalid off_action"
        );
        ensure!(
            ["stream", "gif_url", "rgb_animation"].contains(&self.divoom.animation_mode.as_str()),
            "Invalid animation mode"
        );
        ensure!(
            ["shazam", "discogs"].contains(&self.discogs.cover_source.as_str()),
            "Invalid cover source"
        );
        if !self.divoom.ip.is_empty() {
            local_ip(&self.divoom.ip)?;
        }
        let discovery = &self.divoom.discovery;
        local_ip(&format!("{}1", discovery.subnet_prefix))?;
        range("IP start", discovery.ip_range_start, 1., 254.)?;
        ensure!(
            discovery.ip_range_start.fract() == 0. && discovery.ip_range_end.fract() == 0.,
            "IP range must be integral"
        );
        range(
            "IP end",
            discovery.ip_range_end,
            discovery.ip_range_start,
            254.,
        )?;
        if !self.homeassistant.base_url.is_empty() {
            let u = url::Url::parse(&self.homeassistant.base_url)?;
            ensure!(
                ["http", "https"].contains(&u.scheme())
                    && u.host_str().is_some()
                    && u.username().is_empty(),
                "Invalid Home Assistant URL"
            );
        }
        range("Alexa polling", self.alexa.poll_seconds, 2., 60.)?;

        if self.alexa.enabled {
            let u = url::Url::parse(&self.alexa.base_url)?;
            ensure!(
                ["http", "https"].contains(&u.scheme())
                    && u.host_str().is_some()
                    && u.username().is_empty()
                    && u.password().is_none(),
                "Invalid Alexa Home Assistant URL"
            );
            ensure!(
                !self.alexa.entities.is_empty()
                    && self.alexa.entities.iter().all(|e| e.starts_with("media_player.")),
                "Alexa requires at least one valid media_player entity"
            );
        }

        Ok(())
    }
    pub fn public(&self) -> Value {
        let mut v = serde_json::to_value(self).expect("serializable config");
        v["discogs"]["token_configured"] = json!(
            !std::env::var("DISCOGS_API_TOKEN")
                .unwrap_or_default()
                .trim()
                .is_empty()
        );
        v
    }
}
pub fn local_ip(s: &str) -> Result<std::net::Ipv4Addr> {
    let ip = s.parse::<std::net::Ipv4Addr>()?;
    ensure!(
        ip.is_private() || ip.is_link_local(),
        "Expected private LAN IPv4 address"
    );
    Ok(ip)
}
pub fn safe_relative(s: &str) -> bool {
    !s.is_empty()
        && !s.contains(['\\', ':', '\0'])
        && Path::new(s)
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
}
pub fn atomic_write(path: &Path, data: &[u8]) -> Result<()> {
    use std::io::Write;
    let parent = path.parent().context("Missing parent directory")?;
    fs::create_dir_all(parent)?;
    let mut f = tempfile::NamedTempFile::new_in(parent)?;
    f.write_all(data)?;
    f.as_file().sync_all()?;
    f.persist(path).map_err(|e| e.error)?;
    #[cfg(unix)]
    fs::File::open(parent)?.sync_all()?;
    Ok(())
}
pub struct ConfigStore {
    path: PathBuf,
    lock: Mutex<()>,
    pub tx: watch::Sender<Config>,
}
impl ConfigStore {
    pub fn open(path: PathBuf) -> Result<Self> {
        let cfg = if path.exists() {
            Config::from_value(serde_json::from_slice(&fs::read(&path)?)?)?
        } else {
            Config::default()
        };
        let (tx, _) = watch::channel(cfg);
        Ok(Self {
            path,
            lock: Mutex::new(()),
            tx,
        })
    }
    pub fn get(&self) -> Config {
        self.tx.borrow().clone()
    }
    pub fn update(&self, v: Value, reset: bool) -> Result<Config> {
        let _guard = self
            .lock
            .lock()
            .map_err(|_| anyhow::anyhow!("Configuration lock poisoned"))?;
        let mut old = serde_json::to_value(if reset { Config::default() } else { self.get() })?;
        if !v.is_object() {
            bail!("Configuration update must be an object")
        };
        merge(&mut old, v);
        let cfg = Config::from_value(old)?;
        let serialized = serde_json::to_vec_pretty(&cfg)?;
        // Keep the previous on-disk configuration, including legacy fields,
        // before any successful change (also an explicit reset). Opening or
        // validating a configuration never writes to the original file.
        if self.path.exists() {
            let previous = fs::read(&self.path)?;
            if previous != serialized {
                atomic_write(&self.path.with_extension("json.bak"), &previous)?;
                atomic_write(&self.path, &serialized)?;
            }
        } else {
            atomic_write(&self.path, &serialized)?;
        }
        self.tx.send_replace(cfg.clone());
        Ok(cfg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn logging_enabled() {
        for enabled in [false, true] {
            let cfg = Config::from_value(json!({"debug":{"logs":enabled}})).unwrap();
            assert!(cfg.debug.logs);
        }
    }
    #[test]
    fn fallback_seconds_migrates_legacy_counts() {
        let legacy = Config::from_value(json!({"fallback":{"allowed_failures":3}})).unwrap();
        assert_eq!(legacy.fallback.after_seconds, 15.);
        assert!(
            legacy.public()["fallback"]
                .get("allowed_failures")
                .is_none()
        );
        let cfg = Config::from_value(json!({"fallback":{"allowed_failures":3,"after_seconds":22}}))
            .unwrap();
        assert_eq!(cfg.fallback.after_seconds, 22.);
        assert!(Config::from_value(json!({"fallback":{"after_seconds":0}})).is_err());
        assert!(Config::from_value(json!({"fallback":{"after_seconds":601}})).is_err());
    }

    #[test]
    fn opening_legacy_config_preserves_existing_settings_and_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let mut legacy = serde_json::to_value(Config::default()).unwrap();
        legacy["fallback"]
            .as_object_mut()
            .unwrap()
            .remove("after_seconds");
        merge(
            &mut legacy,
            json!({
                "fallback": {"allowed_failures": 5, "enabled": false, "side_flip_enabled": true},
                "audio": {"sample_seconds": 7, "recognition_mode": "progressive"},
                "behavior": {"runout_enabled": true, "runout_min_dbfs": -65,
                    "runout_max_dbfs": -42, "runout_confirm_seconds": 23,
                    "stats_min_consecutive": 4},
                "image": {"uppercase": false},
                "discogs": {"enabled": true}
            }),
        );
        let bytes = serde_json::to_vec_pretty(&legacy).unwrap();
        fs::write(&path, &bytes).unwrap();
        let store = ConfigStore::open(path.clone()).unwrap();
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert!(!path.with_extension("json.bak").exists());
        let mut expected = Config::from_value(legacy.clone()).unwrap();
        assert_eq!(expected.behavior.runout_min_dbfs, -65.);
        assert_eq!(expected.behavior.runout_confirm_seconds, 23.);
        assert_eq!(expected.behavior.stats_min_consecutive, 4.);
        assert!(!expected.fallback.enabled);
        assert_eq!(expected.fallback.after_seconds, 15.);
        assert_eq!(
            serde_json::to_value(store.get()).unwrap(),
            serde_json::to_value(&expected).unwrap()
        );
        expected.fallback.after_seconds = 22.;
        store
            .update(json!({"fallback":{"after_seconds":22}}), false)
            .unwrap();
        assert_eq!(fs::read(path.with_extension("json.bak")).unwrap(), bytes);
        assert_eq!(
            serde_json::from_slice::<Value>(&fs::read(&path).unwrap()).unwrap(),
            serde_json::to_value(&expected).unwrap()
        );
        let saved = fs::read(&path).unwrap();
        assert!(
            store
                .update(json!({"fallback":{"after_seconds":0}}), false)
                .is_err()
        );
        assert_eq!(fs::read(&path).unwrap(), saved);
        assert_eq!(fs::read(path.with_extension("json.bak")).unwrap(), bytes);
        store.update(json!({}), true).unwrap();
        assert_eq!(fs::read(path.with_extension("json.bak")).unwrap(), saved);
    }

    #[test]
    fn animation_modes() {
        for mode in ["stream", "gif_url", "rgb_animation"] {
            let cfg = Config::from_value(json!({"divoom":{"animation_mode":mode}})).unwrap();
            assert_eq!(cfg.divoom.animation_mode, mode);
        }
        assert!(Config::from_value(json!({"divoom":{"animation_mode":"unknown"}})).is_err());
    }
    #[test]
    fn recognition_modes() {
        let cfg = Config::from_value(json!({"audio":{"sample_seconds":5}})).unwrap();
        assert_eq!(cfg.audio.recognition_mode, RecognitionMode::Sampling);
        assert_eq!(cfg.audio.sample_seconds, 5.);
        assert_eq!(cfg.audio.progressive.min_seconds, 3.);
        let cfg = Config::from_value(json!({"audio":{
            "recognition_mode":"progressive", "sample_seconds":5,
            "progressive":{"min_seconds":4,"max_seconds":10,"retry_interval_seconds":2}
        }}))
        .unwrap();
        assert_eq!(cfg.audio.recognition_mode, RecognitionMode::Progressive);
        assert_eq!(cfg.audio.progressive.max_seconds, 10.);
        assert_eq!(cfg.audio.sample_seconds, 5.);
    }

    #[test]
    fn recognition_mode_persistence() {
        let dir = tempfile::tempdir().unwrap();
        let store = ConfigStore::open(dir.path().join("config.json")).unwrap();
        store
            .update(
                json!({"audio":{
                    "recognition_mode":"sampling", "sample_seconds":5,
                    "adaptive_sample":{"enabled":true,"failure_durations_seconds":[6,8]}
                }}),
                false,
            )
            .unwrap();
        store
            .update(
                json!({"audio":{
                    "recognition_mode":"progressive",
                    "progressive":{"min_seconds":4,"max_seconds":10,"retry_interval_seconds":2}
                }}),
                false,
            )
            .unwrap();
        store
            .update(json!({"audio":{"recognition_mode":"sampling"}}), false)
            .unwrap();
        let cfg = store.get();
        assert_eq!(cfg.audio.recognition_mode, RecognitionMode::Sampling);
        assert_eq!(cfg.audio.sample_seconds, 5.);
        assert!(cfg.audio.adaptive_sample.enabled);
        assert_eq!(
            cfg.audio.adaptive_sample.failure_durations_seconds,
            vec![6., 8.]
        );
        assert_eq!(cfg.audio.progressive.min_seconds, 4.);
        assert_eq!(cfg.audio.progressive.max_seconds, 10.);
    }

    #[test]
    fn rejects_invalid_config() {
        for v in [
            json!({"audio":{"channels":0}}),
            json!({"audio":{"sample_rate":123}}),
            json!({"audio":{"recognition_mode":"unknown"}}),
            json!({"audio":{"progressive":{"min_seconds":8,"max_seconds":6}}}),
            json!({"audio":{"progressive":{"max_seconds":15}}}),
            json!({"audio":{"progressive":{"retry_interval_seconds":0}}}),
            json!({"image":{"text_color":[1,2]}}),
            json!({"image":{"font_path":"../x"}}),
            json!({"divoom":{"ip":"8.8.8.8"}}),
            json!({"spotify":{"poll_seconds":0}}),
        ] {
            assert!(Config::from_value(v).is_err());
        }
    }
    #[test]
    fn concurrent_updates() {
        let d = tempfile::tempdir().unwrap();
        let c = std::sync::Arc::new(ConfigStore::open(d.path().join("config.json")).unwrap());
        std::thread::scope(|s| {
            for (k, v) in [("show_artist", false), ("show_title", false)] {
                let c = c.clone();
                s.spawn(move || {
                    c.update(json!({"image":{k:v}}), false).unwrap();
                });
            }
        });
        assert!(!c.get().image.show_artist && !c.get().image.show_title);
    }
}
