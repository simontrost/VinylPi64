//! Local, token-protected bridge to the independent systemd update worker.
use crate::{api::App, net};
use anyhow::{Context, Result, ensure};
use axum::http::HeaderMap;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{io::Write, path::Path, time::Duration};
use subtle::ConstantTimeEq;

const GITHUB: &str = "https://api.github.com/repos/simontrost/VinylPi64";
const DIR: &str = ".web-update";
const PATH_UNIT: &str = "vinylpi64-update.path";

fn hex(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn read_optional(path: &Path) -> Result<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

pub(crate) fn authorized(data: &Path, headers: &HeaderMap) -> bool {
    let Some(token) = headers
        .get("x-vinylpi-update-token")
        .and_then(|v| v.to_str().ok())
    else {
        return false;
    };
    let Ok(Some(expected)) = read_optional(&data.join(DIR).join("token")) else {
        return false;
    };
    let expected = expected.trim();
    if !hex(token, 64) || !hex(expected, 64) {
        return false;
    }
    let actual_digest = Sha256::digest(token.as_bytes());
    let expected_digest = Sha256::digest(expected.as_bytes());
    bool::from(actual_digest[..].ct_eq(&expected_digest[..]))
}

fn request_identity(raw: &str) -> Option<(&str, &str)> {
    let mut lines = raw.lines();
    let id = lines.next()?;
    let commit = lines.next()?;
    (hex(id, 32) && hex(commit, 40) && lines.next().is_none()).then_some((id, commit))
}

pub(crate) fn progress(data: &Path) -> Result<Value> {
    let dir = data.join(DIR);
    // Read the request first: the worker keeps it until systemd's ExecStopPost.
    let request = read_optional(&dir.join("request"))?;
    let mut state: Value = match read_optional(&dir.join("state.json"))? {
        Some(raw) => serde_json::from_str(&raw).context("Invalid update status file")?,
        None => json!({"state":"idle"}),
    };
    if let Some(raw) = request {
        let (id, commit) = request_identity(&raw).context("Invalid update request file")?;
        if state["id"] != id || state["commit"] != commit {
            state = json!({"state":"queued","id":id,"commit":commit});
        }
        state["busy"] = json!(true);
    } else {
        if matches!(state["state"].as_str(), Some("queued" | "running")) {
            state["state"] = json!("failed");
            state["message"] = json!("Update worker was interrupted. Check the service journal.");
        }
        state["busy"] = json!(false);
    }
    state["ok"] = json!(true);
    Ok(state)
}

async fn command_output(root: &Path, program: &str, args: &[&str]) -> Result<std::process::Output> {
    let mut cmd = tokio::process::Command::new(program);
    cmd.args(args).current_dir(root).kill_on_drop(true);
    Ok(tokio::time::timeout(Duration::from_secs(4), cmd.output()).await??)
}

async fn installed_commit(root: &Path) -> Result<String> {
    // Release binaries carry their own commit identity, even after a manual git pull.
    if let Some(commit) = option_env!("VINYLPI_BUILD_COMMIT").filter(|v| hex(v, 40)) {
        return Ok(commit.to_owned());
    }
    // Local development builds do not have a CI identity.
    let output = command_output(root, "git", &["rev-parse", "HEAD"]).await?;
    let commit = String::from_utf8(output.stdout)?.trim().to_owned();
    ensure!(
        output.status.success() && hex(&commit, 40),
        "Cannot determine installed commit"
    );
    Ok(commit)
}

async fn web_enabled(app: &App) -> bool {
    if !cfg!(all(target_os = "linux", target_arch = "aarch64"))
        || !app.data.join(DIR).join("token").is_file()
    {
        return false;
    }
    command_output(&app.root, "systemctl", &["is-active", "--quiet", PATH_UNIT])
        .await
        .is_ok_and(|output| output.status.success())
}

fn release_version(release: &Value, commit: &str) -> Option<String> {
    let tag = release["tag_name"].as_str()?;
    let version = tag.strip_prefix('v')?;
    let parts: Vec<_> = version.split('.').collect();
    if parts.len() != 3
        || parts
            .iter()
            .any(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let archive = format!("vinylpi64-aarch64-{commit}.tar.gz");
    let ready = release["draft"] == false
        && release["prerelease"] == false
        && release["assets"]
            .as_array()?
            .iter()
            .any(|asset| asset["name"] == archive && asset["state"] == "uploaded");
    ready.then(|| version.to_owned())
}

pub(crate) async fn installed_notes(app: &App) -> Result<Value> {
    let version = env!("CARGO_PKG_VERSION");
    let tag = format!("v{version}");
    let release = net::json(
        app.metadata
            .client
            .get(format!("{GITHUB}/releases/tags/{tag}"))
            .timeout(Duration::from_secs(8)),
    )
    .await?;
    ensure!(release["tag_name"] == tag, "Unexpected release tag");
    Ok(json!({"ok":true,"version":version,"release_notes":release["body"]}))
}

pub(crate) async fn status(app: &App) -> Result<Value> {
    let job = progress(&app.data)?;
    let installed = installed_commit(&app.root).await?;
    let mut result = json!({
        "ok":true, "state":"checking", "installed_version":env!("CARGO_PKG_VERSION"),
        "installed_commit":installed, "web_enabled":web_enabled(app).await, "job":job
    });
    if result["job"]["busy"] == true {
        result["state"] = json!("busy");
        return Ok(result);
    }
    let client = &app.metadata.client;
    let head = net::json(
        client
            .get(format!("{GITHUB}/git/ref/heads/master"))
            .timeout(Duration::from_secs(8)),
    )
    .await?;
    let commit = head["object"]["sha"]
        .as_str()
        .filter(|v| hex(v, 40))
        .context("Invalid GitHub commit identity")?;
    result["target_commit"] = json!(commit);
    if commit == installed {
        result["state"] = json!("up_to_date");
        return Ok(result);
    }
    let response = client
        .get(format!("{GITHUB}/releases/latest"))
        .timeout(Duration::from_secs(8))
        .send()
        .await?;
    let version = if response.status() == reqwest::StatusCode::NOT_FOUND {
        None
    } else {
        let mut release: Value =
            serde_json::from_slice(&net::bytes(response, 2 * 1024 * 1024).await?)?;
        let version = release_version(&release, commit);
        if version.is_some() && release["body"].is_string() {
            result["release_notes"] = release["body"].take();
        }
        version
    };
    if let Some(version) = version {
        result["state"] = json!("available");
        result["target_version"] = json!(version);
    } else {
        result["state"] = json!("build_pending");
    }
    Ok(result)
}

fn enqueue(data: &Path, commit: &str) -> Result<Value> {
    ensure!(hex(commit, 40), "Invalid target commit");
    let id = uuid::Uuid::new_v4().simple().to_string();
    let dir = data.join(DIR);
    // Publish a complete request atomically and never replace an active request.
    let mut file = tempfile::NamedTempFile::new_in(&dir)?;
    writeln!(file, "{id}\n{commit}")?;
    file.persist_noclobber(dir.join("request"))
        .context("An update is already queued or running")?;
    Ok(json!({"ok":true,"state":"queued","id":id,"commit":commit,"busy":true}))
}

pub(crate) async fn install(app: &App, commit: &str) -> Result<Value> {
    ensure!(hex(commit, 40), "Invalid target commit");
    ensure!(
        web_enabled(app).await,
        "Web updater is not enabled. Run scripts/install-web-updater.sh on the Pi."
    );
    let current = status(app).await?;
    ensure!(
        current["state"] == "available" && current["target_commit"] == commit,
        "Update is no longer available. Check again."
    );
    enqueue(&app.data, commit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_must_have_exact_uploaded_commit() {
        let commit = "a".repeat(40);
        let mut release = json!({"tag_name":"v0.2.1","draft":false,"prerelease":false,"assets":[{"name":format!("vinylpi64-aarch64-{commit}.tar.gz"),"state":"uploaded"}]});
        assert_eq!(release_version(&release, &commit).as_deref(), Some("0.2.1"));
        assert_eq!(release_version(&release, &"b".repeat(40)), None);
        release["assets"][0]["state"] = json!("new");
        assert_eq!(release_version(&release, &commit), None);
    }

    #[test]
    fn token_and_atomic_request_lifecycle() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join(DIR);
        std::fs::create_dir(&dir).unwrap();
        let token = "a".repeat(64);
        std::fs::write(dir.join("token"), &token).unwrap();
        let mut headers = HeaderMap::new();
        assert!(!authorized(tmp.path(), &headers));
        headers.insert("x-vinylpi-update-token", "wrong".parse().unwrap());
        assert!(!authorized(tmp.path(), &headers));
        headers.insert("x-vinylpi-update-token", token.parse().unwrap());
        assert!(authorized(tmp.path(), &headers));
        let commit = "b".repeat(40);
        let job = enqueue(tmp.path(), &commit).unwrap();
        assert!(enqueue(tmp.path(), &commit).is_err());
        assert_eq!(progress(tmp.path()).unwrap()["state"], "queued");
        let state = json!({"state":"running","id":job["id"],"commit":commit});
        std::fs::write(dir.join("state.json"), state.to_string()).unwrap();
        assert_eq!(progress(tmp.path()).unwrap()["state"], "running");
        std::fs::remove_file(dir.join("request")).unwrap();
        assert_eq!(progress(tmp.path()).unwrap()["state"], "failed");
        assert_eq!(progress(tmp.path()).unwrap()["busy"], false);
    }
}
