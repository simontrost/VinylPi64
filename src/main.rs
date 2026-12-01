use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use std::path::PathBuf;
use vinylpi64::{
    api::{App, router},
    model::Mode,
};
#[derive(Parser)]
#[command(version, about = "VinylPi64 server")]
struct Args {
    #[arg(long, default_value = ".", global = true)]
    root: PathBuf,
    #[arg(long, env = "VINYLPI_DATA_DIR", global = true)]
    data_dir: Option<PathBuf>,
    #[arg(long, env = "VINYLPI_BIND", default_value = "0.0.0.0")]
    bind: std::net::IpAddr,
    #[arg(long, env = "VINYLPI_PORT", default_value_t = 8080)]
    port: u16,
    #[command(subcommand)]
    command: Option<Command>,
}
#[derive(Subcommand)]
enum Command {
    /// Validate the selected global config and compatible database.
    Check,
    /// Recognize a PCM WAV file through the native fingerprinting pipeline.
    RecognizeFile {
        path: PathBuf,
        #[arg(long)]
        fingerprint_only: bool,
    },
}
fn main() -> Result<()> {
    dotenvy::from_filename("vinylpi.env").ok();
    dotenvy::dotenv().ok();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "vinylpi64=info,tower_http=warn".into()),
        )
        .init();
    let args = Args::parse();
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .max_blocking_threads(4)
        .enable_all()
        .build()?
        .block_on(run(args))
}
async fn run(args: Args) -> Result<()> {
    let root = args
        .root
        .canonicalize()
        .context("Project root does not exist")?;
    let data = match args.data_dir {
        Some(path) => std::path::absolute(path)?,
        None => root.join("data/global"),
    };
    if let Some(Command::RecognizeFile {
        path,
        fingerprint_only,
    }) = args.command
    {
        ensure!(
            path.metadata()?.len() <= 32 * 1024 * 1024,
            "WAV exceeds 32 MiB"
        );
        let mut reader = hound::WavReader::open(path)?;
        let spec = reader.spec();
        ensure!(
            spec.bits_per_sample == 16
                && spec.sample_format == hound::SampleFormat::Int
                && (1..=2).contains(&spec.channels),
            "Expected 16-bit mono/stereo PCM WAV"
        );
        let pcm = reader
            .samples::<i16>()
            .take(spec.sample_rate as usize * spec.channels as usize * 30)
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let pcm = vinylpi64::audio::mono_16k(&pcm, spec.sample_rate, spec.channels as usize);
        if fingerprint_only {
            let sig =
                shazam_fingerprint::algorithm::SignatureGenerator::make_signature_from_buffer(pcm);
            println!(
                "{}",
                sig.encode_to_uri().map_err(|e| anyhow::anyhow!("{e}"))?
            );
        } else {
            println!(
                "{}",
                serde_json::to_string_pretty(
                    &vinylpi64::net::recognize(&vinylpi64::net::client()?, pcm, 30.).await?
                )?
            );
        }
        return Ok(());
    }
    prepare_data_dir(&root, &data)?;
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(data.join(".instance.lock"))?;
    fs2::FileExt::try_lock_exclusive(&lock)
        .context("Another VinylPi64 instance is using this data directory")?;
    let app = App::new(root, data, args.port)?;
    if matches!(args.command, Some(Command::Check)) {
        app.config.get().validate()?;
        println!(
            "Configuration and SQLite schema valid; hardware and external accounts require live testing."
        );
        app.shutdown().await?;
        return Ok(());
    }
    let listener = tokio::net::TcpListener::bind((args.bind, args.port)).await?;
    tracing::info!(address=%listener.local_addr()?,"Dashboard listening");
    let cancel = app.cancel.clone();
    let signal = async move {
        #[cfg(unix)]
        {
            let mut term =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                    .expect("SIGTERM handler");
            tokio::select! {_ = tokio::signal::ctrl_c()=>{},_ = term.recv()=>{},_ = cancel.cancelled()=>{}}
        }
        #[cfg(not(unix))]
        tokio::select! {_ = tokio::signal::ctrl_c()=>{},_ = cancel.cancelled()=>{}}
        cancel.cancel();
    };
    let result = axum::serve(listener, router(app.clone()))
        .with_graceful_shutdown(signal)
        .await;
    app.engine.mode.send_replace(Mode::Off);
    app.shutdown().await?;
    result?;
    Ok(())
}

/// Never silently start an empty default database when older data is present.
fn prepare_data_dir(root: &std::path::Path, data: &std::path::Path) -> Result<()> {
    let default = root.join("data/global");
    let is_default = data == default
        || data
            .canonicalize()
            .ok()
            .zip(default.canonicalize().ok())
            .is_some_and(|(a, b)| a == b);
    let has_current = data.join("vinylpi.db").is_file() && data.join("config.json").is_file();
    if is_default && !has_current {
        let parent = root.join("data");
        ensure!(
            !["config.json", "vinylpi.db", "stats.json", "profiles"]
                .iter()
                .any(|name| parent.join(name).exists()),
            "Existing data detected outside data/global. Import it using the previous release before starting VinylPi64; no files have been changed."
        );
    }
    std::fs::create_dir_all(data)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protects_existing_data() {
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("data/global");
        std::fs::create_dir_all(root.path().join("data/profiles/default")).unwrap();
        std::fs::create_dir_all(&data).unwrap();
        assert!(prepare_data_dir(root.path(), &data).is_err());
        assert!(!data.join("vinylpi.db").exists());
        std::fs::write(data.join("config.json"), "{}").unwrap();
        assert!(prepare_data_dir(root.path(), &data).is_err());
        std::fs::write(data.join("vinylpi.db"), "existing").unwrap();
        assert!(prepare_data_dir(root.path(), &data).is_ok());
        assert!(root.path().join("data/profiles/default").exists());
    }
}
