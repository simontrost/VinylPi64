use super::render::{Composition, rgb_animation_payload, rgb_animation_plan};
use crate::{
    config::{ConfigStore, local_ip},
    net,
};
use anyhow::{Context, Result, ensure};
use base64::Engine;
use image::RgbImage;
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::Mutex;

pub struct Pixoo {
    pub(super) client: reqwest::Client,
    pub cfg: Arc<ConfigStore>,
    gate: Mutex<()>,
    last_scan: Mutex<Option<Instant>>,
}
impl Pixoo {
    pub fn new(client: reqwest::Client, cfg: Arc<ConfigStore>) -> Self {
        Self {
            client,
            cfg,
            gate: Mutex::new(()),
            last_scan: Mutex::new(None),
        }
    }
    async fn post_at(&self, ip: &str, cmd: &Value, seconds: f64) -> Result<Value> {
        local_ip(ip)?;
        let v = net::json(
            self.client
                .post(format!("http://{ip}/post"))
                .timeout(Duration::from_secs_f64(seconds))
                .json(cmd),
        )
        .await?;
        ensure!(
            v["error_code"].as_i64().unwrap_or(0) == 0,
            "Pixoo rejected command"
        );
        Ok(v)
    }
    pub async fn scan(&self, prefix: &str) -> Result<Vec<Value>> {
        use futures_util::{StreamExt, stream};
        local_ip(&format!("{prefix}1"))?;
        let c = self.cfg.get();
        let start = c.divoom.discovery.ip_range_start as u32;
        let end = c.divoom.discovery.ip_range_end as u32;
        let results=stream::iter(start..=end).map(|n|async move{let ip=format!("{prefix}{n}");let v=self.post_at(&ip,&json!({"Command":"Channel/GetAllConf"}),0.4).await.ok()?;if v.get("Brightness").is_none() && v.get("SelectIndex").is_none(){return None};Some(json!({"ip":ip,"name":v["DeviceName"].as_str().unwrap_or("Pixoo 64"),"device_name":v["DeviceName"]}))}).buffer_unordered(8).filter_map(|v|async{v}).collect().await;
        Ok(results)
    }
    async fn post(&self, cmd: &Value) -> Result<Value> {
        let c = self.cfg.get();
        if !c.divoom.ip.is_empty() {
            match self.post_at(&c.divoom.ip, cmd, c.divoom.timeout).await {
                Ok(v) => return Ok(v),
                Err(e) if !c.divoom.discovery.enabled => return Err(e),
                Err(_) => {}
            }
        }
        ensure!(c.divoom.discovery.enabled, "Pixoo address not configured");
        let mut last = self.last_scan.lock().await;
        ensure!(
            last.is_none_or(|t| t.elapsed() > Duration::from_secs(60)),
            "Pixoo unavailable; discovery cooldown active"
        );
        *last = Some(Instant::now());
        let devices = self.scan(&c.divoom.discovery.subnet_prefix).await?;
        let found = devices
            .iter()
            .find(|d| d["name"] == c.divoom.device_name)
            .or_else(|| {
                if devices.len() == 1 {
                    devices.first()
                } else {
                    None
                }
            })
            .context("No unique Pixoo found; select a device in Settings")?;
        let ip = found["ip"].as_str().context("Pixoo IP")?;
        self.cfg.update(json!({"divoom":{"ip":ip}}), false)?;
        self.post_at(ip, cmd, c.divoom.timeout).await
    }
    pub async fn command(&self, cmd: Value) -> Result<Value> {
        let _guard = self.gate.lock().await;
        self.post(&cmd).await
    }
    /// A new display revision can arrive while a GIF command is waiting for
    /// the device lock. Never send that obsolete animation afterward.
    pub(super) async fn command_if_current(
        &self,
        cmd: Value,
        revision: u64,
        current: &AtomicU64,
    ) -> Result<()> {
        let _guard = self.gate.lock().await;
        if current.load(Ordering::SeqCst) != revision {
            return Ok(());
        }
        self.post(&cmd).await?;
        Ok(())
    }
    pub(super) async fn frame(
        &self,
        frame: &RgbImage,
        revision: u64,
        current: &AtomicU64,
    ) -> Result<()> {
        let _guard = self.gate.lock().await;
        if current.load(Ordering::SeqCst) != revision {
            return Ok(());
        };
        let data = base64::engine::general_purpose::STANDARD.encode(frame.as_raw());
        if self.cfg.get().divoom.auto_reset_gif_id {
            self.post(&json!({"Command":"Draw/ResetHttpGifId"})).await?;
        }
        let id = self.post(&json!({"Command":"Draw/GetHttpGifId"})).await?;
        let id = id["PicId"].as_i64().or(id["PicID"].as_i64()).unwrap_or(1);
        self.post(&json!({"Command":"Draw/SendHttpGif","PicNum":1,"PicWidth":64,"PicOffset":0,"PicID":id,"PicSpeed":100,"PicSpped":100,"PicData":data})).await?;
        Ok(())
    }
    /// Upload an entire RGB sequence under one device lock. Unlike live frames,
    /// all offsets share the same PicID and the Pixoo plays them autonomously.
    /// Each new sequence starts with a reset, including a one-frame still.
    pub(super) async fn rgb_animation(
        &self,
        composition: Option<&Composition>,
        still: Option<&RgbImage>,
        marquee_speed: f64,
        revision: u64,
        current: &AtomicU64,
    ) -> Result<()> {
        let (offsets, delay_ms) = rgb_animation_plan(composition, marquee_speed);
        ensure!(composition.is_some() || still.is_some(), "No RGB frame");
        let _guard = self.gate.lock().await;
        if current.load(Ordering::SeqCst) != revision {
            return Ok(());
        }
        // Reset once per sequence, independent of the live-frame reset setting.
        // This resets the HTTP frame buffer; it is not a documented URL-GIF stop.
        self.post(&json!({"Command":"Draw/ResetHttpGifId"})).await?;
        let cfg = self.cfg.get();
        for (index, offset) in offsets.iter().copied().enumerate() {
            if current.load(Ordering::SeqCst) != revision {
                return Ok(());
            }
            let rendered;
            let frame = if let Some(c) = composition {
                rendered = c.frame_at(offset, index);
                &rendered
            } else {
                still.context("No RGB frame")?
            };
            let payload = rgb_animation_payload(frame, offsets.len(), index, delay_ms);
            // Keep the sequence on the same device; a failed frame requires a
            // fresh reset and complete retry, not a discovery halfway through.
            self.post_at(&cfg.divoom.ip, &payload, cfg.divoom.timeout)
                .await
                .with_context(|| format!("RGB animation frame {}/{}", index + 1, offsets.len()))?;
        }
        Ok(())
    }
    pub async fn cloud(&self, path: &str, payload: Option<Value>) -> Result<Value> {
        let u = format!("https://app.divoom-gz.com{path}");
        let req = if let Some(v) = payload {
            self.client.post(u).json(&v)
        } else {
            self.client.get(u)
        };
        let v = net::json(req).await?;
        ensure!(
            v["ReturnCode"].as_i64().unwrap_or(0) == 0,
            "Divoom cloud returned an error"
        );
        Ok(v)
    }
}
