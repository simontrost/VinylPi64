use super::App;
use super::error::ApiResult;
use super::error::binary;
use super::error::ensure_api;
use super::error::gateway;
use super::error::ok;
use super::request::parse_body;
use crate::display::Content;
use crate::net;
use crate::uploads;
use anyhow::Context;
use axum::extract::Path;
use axum::extract::Query;
use axum::extract::Request;
use axum::extract::State;
use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

#[derive(serde::Deserialize)]
struct BrightnessInput {
    brightness: i64,
}

#[derive(serde::Deserialize)]
struct ChannelInput {
    channel: i64,
}

#[derive(serde::Deserialize)]
struct GifInput {
    file_id: String,
}

#[derive(serde::Deserialize)]
struct ScanInput {
    subnet_prefix: Option<String>,
}

#[derive(serde::Deserialize)]
struct IpInput {
    ip: String,
}

pub(super) async fn pixoo_status(State(app): State<Arc<App>>) -> ApiResult {
    let v = app
        .display
        .pixoo
        .command(json!({"Command":"Channel/GetAllConf"}))
        .await
        .map_err(gateway)?;
    ok(
        json!({"ok":true,"online":true,"brightness":v["Brightness"],"channel":v["SelectIndex"],"device_name":v["DeviceName"].as_str().unwrap_or("Pixoo"),"raw":v}),
    )
}

pub(super) async fn pixoo_brightness(State(app): State<Arc<App>>, request: Request) -> ApiResult {
    let body: BrightnessInput = parse_body(request).await?;
    let n = body.brightness;
    ensure_api((0..=100).contains(&n), "brightness outside permitted range")?;
    app.display
        .pixoo
        .command(json!({"Command":"Channel/SetBrightness","Brightness":n}))
        .await
        .map_err(gateway)?;
    ok(json!({"ok":true}))
}

pub(super) async fn pixoo_channel(State(app): State<Arc<App>>, request: Request) -> ApiResult {
    let body: ChannelInput = parse_body(request).await?;
    let n = body.channel;
    ensure_api((0..=4).contains(&n), "channel outside permitted range")?;
    app.display.show(Content::Hold);
    app.display
        .pixoo
        .command(json!({"Command":"Channel/SetIndex","SelectIndex":n}))
        .await
        .map_err(gateway)?;
    ok(json!({"ok":true}))
}

pub(super) async fn pixoo_reboot(State(app): State<Arc<App>>) -> ApiResult {
    app.display.show(Content::Hold);
    app.display
        .pixoo
        .command(json!({"Command":"Device/SysReboot"}))
        .await
        .map_err(gateway)?;
    ok(json!({"ok":true}))
}

pub(super) async fn pixoo_play_remote(State(app): State<Arc<App>>, request: Request) -> ApiResult {
    let body: GifInput = parse_body(request).await?;
    let id = body.file_id.as_str();
    ensure_api(!id.is_empty() && id.len() <= 255, "Invalid GIF ID")?;
    app.display.show(Content::Hold);
    app.display
        .pixoo
        .command(json!({"Command":"Draw/SendRemote","FileId":id}))
        .await
        .map_err(gateway)?;
    ok(json!({"ok":true}))
}

pub(super) async fn pixoo_selected_gif(State(app): State<Arc<App>>, request: Request) -> ApiResult {
    let body: GifInput = parse_body(request).await?;
    let id = body.file_id.trim();
    ensure_api(id.len() <= 255, "GIF ID too long")?;
    app.config
        .update(json!({"pixoo_automations":{"stop_gif_file_id":id}}), false)?;
    ok(json!({"ok":true,"selected_file_id":id}))
}

pub(super) async fn pixoo_liked_gifs(
    State(app): State<Arc<App>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let c = app.config.get();
    let d = &c.divoom;
    let selected = &c.pixoo_automations.stop_gif_file_id;
    let setup = d.device_id == 0. || d.device_mac.is_empty();
    if setup {
        return ok(
            json!({"ok":true,"gifs":[],"cached":false,"needs_setup":true,"selected_file_id":selected}),
        );
    };
    let key = format!("pixoo-likes:{}:{}", d.device_id, d.device_mac);
    if q.get("refresh").is_none_or(|v| v != "1" && v != "true")
        && let Some(v) = app.db.cache(&key)?
    {
        return ok(
            json!({"ok":true,"gifs":v,"cached":true,"needs_setup":false,"selected_file_id":selected}),
        );
    };
    let v = app
        .display
        .pixoo
        .cloud(
            "/Device/GetImgLikeList",
            Some(json!({"DeviceId":d.device_id as i64,"DeviceMac":d.device_mac,"Page":1})),
        )
        .await
        .map_err(gateway)?;
    let gifs = v["ImgList"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|v| json!({"file_id":v["FileId"],"file_name":v["FileName"]}))
        .collect::<Vec<_>>();
    app.db.put_cache(&key, &json!(gifs), 30 * 86400)?;
    ok(
        json!({"ok":true,"gifs":gifs,"cached":false,"needs_setup":false,"selected_file_id":selected}),
    )
}

pub(super) async fn pixoo_discover_and_save(State(app): State<Arc<App>>) -> ApiResult {
    let v = app
        .display
        .pixoo
        .cloud("/Device/ReturnSameLANDevice", None)
        .await
        .map_err(gateway)?;
    let devices = v["DeviceList"]
        .as_array()
        .context("No Divoom devices found")?;
    ensure_api(
        devices.len() == 1,
        "Multiple or no devices found; select an IP using LAN scan",
    )?;
    let d = &devices[0];
    let ip = d["DevicePrivateIP"]
        .as_str()
        .context("Device has no private IP")?;
    let cfg=app.config.update(json!({"divoom":{"ip":ip,"device_id":d["DeviceId"].as_i64().or(d["DeviceID"].as_i64()).unwrap_or(0),"device_mac":d["DeviceMac"].as_str().or(d["MacAddress"].as_str()).unwrap_or("")}}),false)?;
    ok(
        json!({"ok":true,"device":{"device_private_ip":ip,"device_name":d["DeviceName"],"device_id":cfg.divoom.device_id,"device_mac":cfg.divoom.device_mac},"divoom":cfg.divoom}),
    )
}

pub(super) async fn pixoo_scan(State(app): State<Arc<App>>, request: Request) -> ApiResult {
    let body: ScanInput = parse_body(request).await?;
    let c = app.config.get();
    let p = body
        .subnet_prefix
        .as_deref()
        .unwrap_or(&c.divoom.discovery.subnet_prefix);
    ok(json!({"ok":true,"devices":app.display.pixoo.scan(p).await?}))
}

pub(super) async fn pixoo_select(State(app): State<Arc<App>>, request: Request) -> ApiResult {
    let body: IpInput = parse_body(request).await?;
    let ip = body.ip.trim();
    if !ip.is_empty() {
        crate::config::local_ip(ip)?;
        let v = net::json(
            app.metadata
                .client
                .post(format!("http://{ip}/post"))
                .timeout(Duration::from_secs(3))
                .json(&json!({"Command":"Channel/GetAllConf"})),
        )
        .await
        .map_err(gateway)?;
        ensure_api(
            v.get("Brightness").is_some() && v["error_code"].as_i64().unwrap_or(0) == 0,
            "Selected IP did not respond as a Pixoo",
        )?;
    }
    app.config.update(json!({"divoom":{"ip":ip}}), false)?;
    app.display.refresh();
    ok(json!({"ok":true,"ip":ip}))
}

pub(super) async fn animation(State(app): State<Arc<App>>, Path(name): Path<String>) -> ApiResult {
    ensure_api(name.ends_with(".gif"), "Expected GIF animation")?;
    binary(
        uploads::read(&app.data.join("animations"), &name)?,
        "image/gif",
    )
}
