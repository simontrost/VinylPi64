# VinylPi64

<p align="center">
  <a href="https://github.com/simontrost/VinylPi64/actions/workflows/tests.yml">
    <img src="https://img.shields.io/github/actions/workflow/status/simontrost/VinylPi64/tests.yml?branch=master&logo=githubactions&logoColor=white&label=CI" alt="CI Status">
  </a>
  <a href="https://github.com/simontrost/VinylPi64/releases/latest">
    <img src="https://img.shields.io/github/v/release/simontrost/VinylPi64?logo=github&label=release" alt="Latest Release">
  </a>
  <img src="https://img.shields.io/badge/platform-Raspberry%20Pi%20Zero%202%20W-red?logo=raspberrypi" alt="Platform: Raspberry Pi Zero 2 W">
  <img src="https://img.shields.io/badge/backend-Rust-orange?logo=rust" alt="Rust">
  <a href="LICENSE">
    <img src="https://img.shields.io/badge/license-CC--BY--NC%204.0-blue" alt="License: CC BY-NC 4.0">
  </a>
  <a href="https://github.com/simontrost/VinylPi64/stargazers">
    <img src="https://img.shields.io/github/stars/simontrost/VinylPi64?style=flat&logo=github&label=stars" alt="GitHub Stars">
  </a>
</p>
VinylPi64 turns a **Divoom Pixoo-64** into a now-playing display for your turntable. A Raspberry Pi captures USB audio, computes a fingerprint locally and asks Shazam to identify the track. The 64 × 64 display shows the artwork and scrolling text. Open the dashboard on your phone to follow lyrics, browse your records or check your listening history.

You can also switch to **Spotify** to display the active account's current playback.

<p align="left">
  <img src="assets/readme/Logo.png" width="400" alt="VinylPi64 logo">
</p>

[Quick start](#quick-start) · [Screenshots](#preview) · [Discogs](#discogs-and-record-shelf) · [Spotify](#spotify) · [Living Covers](#living-covers) · [Updates](#updates) · [Troubleshooting](#troubleshooting)

## Features

- **Music Recognition**: Identify tracks from USB audio, wake on sound and track pickup usage based on audio levels. With a matching Discogs release, VinylPi64 can follow the track order, estimate the next track during recognition gaps and prompt you to flip the record. Alternatively, connect your Spotify account to track your current playback.
- **Display**: Pixel art output optimized for the Divoom Pixoo-64. Choose full-screen artwork or combine it with artist, title and album text. Adjust fonts, colors, spacing and scrolling. Set different fallback images for silence and side changes.
- **Record Shelf**: Browse your synced Discogs collection by folder, search for an album, shuffle the covers or pick a random record. Select a pressing to assist recognition.
- **Dashboard**: Switch between Vinyl, Spotify and Off, follow synchronized lyrics when available, view tracklists and manage Pixoo brightness, channels and community GIFs.
- **Statistics**: Explore listening history, time, pickup usage, top tracks, artists, albums and genres. Compare sources and years, view the activity heatmap and export share cards.

## Hardware

Tested with a **Raspberry Pi Zero 2 W** running 64-bit Raspberry Pi OS, an **Audio-Technica AT-LP120XUSB** and a **Divoom Pixoo-64**.

Connect the turntable to the Pi's USB data port with a suitable adapter. A turntable without USB needs a compatible USB audio interface and an appropriate line-level signal. Put the Pixoo and Pi on the same local network. Other displays require a separate integration.

## Quick start

These steps cover a fresh installation. For an existing installation, see [Updates](#updates). Basic vinyl recognition requires internet access to Shazam and works without personal API keys.

> [!IMPORTANT]
> Use a trusted network. The dashboard listens on port 8080 on all IPv4 interfaces by default. Anyone who can reach it can change settings and control devices. Keep it off the public internet.

### 1. Install the ARM64 build

Run `uname -m` on the Pi. The prebuilt binary requires `aarch64`. Run the following as your regular user.

```bash
sudo apt update
sudo apt install -y git curl ca-certificates alsa-utils tar coreutils util-linux procps
git clone --branch master https://github.com/simontrost/VinylPi64.git ~/VinylPi64
cd ~/VinylPi64
mkdir -p data/global
bash scripts/update.sh
```

The updater downloads the tested binary for the exact `master` commit from [GitHub Releases](https://github.com/simontrost/VinylPi64/releases). This installation needs no Rust toolchain, Docker or GitHub token. Keep the checkout in place for the web assets, configuration and future updates.

### 2. Check the Pi and start the dashboard

```bash
cd ~/VinylPi64
arecord -l
./target/release/vinylpi64 --root . --data-dir data/global check
./target/release/vinylpi64 --root . --data-dir data/global --bind 0.0.0.0 --port 8080
```

Look for your USB input in the `arecord` output. The `check` command opens the selected configuration and database and can initialize or migrate them. Stop any instance using that directory before running it.

Open **`http://<pi-ip>:8080/`** in a browser. Use `hostname -I` on the Pi to find its LAN address. If the Pi is named `vinylpi` and your network supports mDNS, try `http://vinylpi.local:8080/`.

### 3. Play your first record

1. Open **Settings → Audio**, select your USB input and save. Use **Start setup wizard** to calibrate the audio thresholds for your turntable.
2. On the **Pixoo** page, select **Find device & save to config** to use Divoom cloud discovery. For a local scan, open **Settings → Pixoo & Network**. Set the subnet prefix and IP range for your LAN, save, scan and select the display.
3. Put on a record and select **Vinyl** on the dashboard. The first match should update the dashboard and Pixoo. A play may take several more samples to appear in Statistics.

The default local scan covers `192.168.2.100` through `192.168.2.199`. For a Pixoo at `192.168.178.42`, use prefix `192.168.178.` and a range that includes `42`.

### 4. Start automatically on boot

Once the manual test works, press **Ctrl+C** in the terminal running VinylPi64. From the project root, run the installer once as the user who will run the service.

```bash
bash scripts/install-service.sh
sudo systemctl status vinylpi64.service --no-pager
```

The installer starts and enables `vinylpi64.service` on port 8080 with `data/global`. It refuses to overwrite an existing unit. Keep the installation path free of spaces.

## Preview

### Pixoo display examples

These 64 × 64 previews are enlarged 4×. [Living Covers](#living-covers) animate the artwork, and long track titles scroll to fit the display. Choose which of the title, artist and album to display.

<table>
  <tr>
    <td><img src="assets/readme/fade_to_black.gif" width="256" alt="Metallica – Ride the Lightning with Fade to Black below the artwork"></td>
    <td><img src="assets/readme/jarofflies.gif" width="256" alt="Alice in Chains – Jar of Flies, full-screen animated cover"></td>
    <td><img src="assets/readme/mice_on_venus.gif" width="256" alt="Minecraft grass block above C418 and Mice on Venus"></td>
  </tr>
  <tr>
    <td><img src="assets/readme/mesmerize.gif" width="256" alt="System of a Down – Mezmerize, full-screen animated cover"></td>
    <td><img src="assets/readme/your_latest_trick.gif" width="256" alt="Dire Straits – Brothers in Arms with the scrolling title Your Latest Trick"></td>
    <td><img src="assets/readme/out_of_the_dark.gif" width="256" alt="Falco and Out of the Dark below the animated cover"></td>
  </tr>
</table>

### Hardware setup

<p align="left">
  <img src="assets/readme/example.jpeg" height="600" alt="VinylPi64 hardware setup">
</p>

### Web app

#### Desktop

| Dashboard | Statistics | Music Library |
|---|---|---|
| <img src="assets/readme/desktop_dashboard.png" width="400" alt="Dashboard page"> | <img src="assets/readme/desktop_statistics.png" width="400" alt="Statistics page"> | <img src="assets/readme/desktop_library.png" width="400" alt="Music Library page"> |

#### Mobile

| Pixoo | Settings | Logs |
|---|---|---|
| <img src="assets/readme/mobile_pixoo.jpg" height="600" alt="Pixoo on mobile"> | <img src="assets/readme/mobile_settings.jpg" height="600" alt="Settings on mobile"> | <img src="assets/readme/mobile_logs.jpg" height="600" alt="Logs on mobile"> |

## How recognition works

**Sampling** starts a fresh recording for each attempt. Adaptive recording can increase the sample duration after missed matches. **Progressive recognition** retries with longer portions of the same recording. Choose a mode under **Settings → Audio**.

**Display and play counts.** VinylPi64 shows a successful match immediately. The default vinyl statistics threshold is three consecutive matches. Change **Statistics confirmations** to adjust it. A brief miss can leave the last Shazam timeline running until fallback. A paused Spotify track does not count as a new play.

**Predictions and side changes.** With Discogs matching enabled, turn on **Settings → Recognition → Predictive recognition** to estimate the next track on the same side. Predictions use the matched pressing, timing and audio evidence. Shazam continues listening and can correct the estimate. Predictions are excluded from play counts by default. Run-out groove detection is optional and uses audio thresholds, missed matches and a known next side.

**Standby and pickup usage.** Wake-on-audio can switch from Off to Vinyl. Off can still use the USB input for wake detection or pickup tracking. Disable both if you need to release the input. Pickup usage estimates stylus time from audio levels, so calibrate it before relying on the totals.

## Configuration

Save changes in **Settings**. The standard installation writes them to `data/global/config.json`. See the [factory defaults](config/default.json) for the available settings.

### Environment variables

Create `vinylpi.env` in the project root only if you need an integration or override. Add one `NAME=value` per line. Leave unused credentials out.

```bash
cd ~/VinylPi64
touch vinylpi.env
chmod 600 vinylpi.env
nano vinylpi.env
```

After editing, run `sudo systemctl restart vinylpi64.service` or restart the manually launched process from the project root.

| Variable | Purpose |
| --- | --- |
| `DISCOGS_API_TOKEN` | Personal Discogs token for collection sync |
| `SPOTIFY_CLIENT_ID`, `SPOTIFY_CLIENT_SECRET` | Spotify application credentials |
| `SPOTIFY_REDIRECT_URI` | Registered Spotify callback URL |
| `OPENAI_API_KEY` | Enables Living Covers controls, upload, playback and generation |
| `VINYLPI_API_TOKEN` | Protects the four Home Assistant control routes |
| `VINYLPI_ALLOWED_HOSTS` | Comma-separated additional Host headers, including the port when sent |
| `VINYLPI_BIND`, `VINYLPI_PORT`, `VINYLPI_DATA_DIR` | Bind address, port and data directory when the corresponding CLI options are omitted |
| `RUST_LOG` | Rust logging filter for troubleshooting |

The standard systemd unit passes explicit `--bind`, `--port` and `--data-dir` arguments. Those arguments take precedence over the corresponding environment values.

## Integrations

### Discogs and Record Shelf

This application uses Discogs’ API but is not affiliated with, sponsored or endorsed by Discogs. ‘Discogs’ is a trademark of Zink Media, LLC.

1. Generate a personal access token in [Discogs developer settings](https://www.discogs.com/settings/developers). Set `DISCOGS_API_TOKEN` in [vinylpi.env](#environment-variables) and restart.
2. Open **Settings → Discogs Collection**, select **Check connection**, then **Sync collection**. Allow time for the first sync. Check that **Use Discogs matching** is enabled.
3. Choose your preferred cover source and save. Open **Record Shelf** to browse the local collection. Sync again after changing your Discogs collection.

**Play record** gives the recognizer a hint about the pressing you have put on the turntable. You still start playback on the turntable. This is especially useful when the same song appears on several releases.

### Spotify

1. Create an app in the [Spotify Developer Dashboard](https://developer.spotify.com/dashboard). Register a redirect URI that ends in `/api/spotify/callback`.
2. Set `SPOTIFY_CLIENT_ID`, `SPOTIFY_CLIENT_SECRET` and `SPOTIFY_REDIRECT_URI` in `vinylpi.env`. The URI must match the registered value exactly. Restart VinylPi64.
3. Open **Settings → Spotify → Connect Spotify** and authorize the account. Start playback in Spotify and select **Spotify** on the VinylPi64 dashboard.
4. To add an account, connect again with another Spotify login. Select the account to follow in Settings. Disconnecting retains listening statistics.

For a Pi without a desktop, a local SSH tunnel lets the browser on your computer receive the callback. Register `http://127.0.0.1:8888/api/spotify/callback`, set the same value in `vinylpi.env` and run the following **on the computer with the browser**, replacing the user and hostname.

```bash
ssh -N -L 127.0.0.1:8888:127.0.0.1:8080 user@vinylpi.local
```

Keep the tunnel open and start the connection from `http://127.0.0.1:8888/settings.html`. For non-loopback redirects use HTTPS. See [Spotify's redirect URI requirements](https://developer.spotify.com/documentation/web-api/concepts/redirect_uri).

### Lyrics and track information

VinylPi64 checks LRCLIB for synchronized or plain lyrics and can fall back to Genius. Line highlighting needs both timed lyrics and a playback position. For vinyl, timing comes from Shazam when available. MusicBrainz can fill in missing durations and genres.

### Living Covers

Animate a synced Discogs album with a custom GIF or generate a loop from its artwork. Set `OPENAI_API_KEY` and restart to reveal the controls. The current build requires a configured key even for local uploads and playback. Uploading and playing a saved GIF make no OpenAI requests.

1. Open a record in **Record Shelf** and select the sparkle button. For an existing animation, select **Replace**. Compatible editions share the same animation by album artist and normalized title.
2. Choose **Upload GIF** to preview a local file, or **Generate** to choose artwork, a model, quality and optional motion instructions. Save the preview you want to keep.
3. In **Settings → Display / Image → Album covers**, select **Live** and save. Static is the default. Records without an animation keep their standard artwork.

**GIF uploads** accept up to 8 MiB, 160 frames, 2048 pixels per side and 64 Mi pixels across all frames. VinylPi64 center-crops and samples the animation to at most 16 frames at 150 ms each. A pending upload expires after five minutes. Scrolling text can require multiple loops in one Pixoo upload.

**Generation** sends a 512 × 512 copy of the selected artwork and your instructions to OpenAI after confirmation. The app offers GPT-Image-2.6 Flare and Sunburst at low, medium or high quality. Your API project needs billing and access to GIF previews for the selected model. Closing the dialog leaves the running job active.

> [!WARNING]
> Anyone with dashboard access can initiate paid requests. **Settings → OpenAI** limits attempts per database over a rolling 24-hour window. The default is 10, adjustable from 0 to 100. Set 0 to pause generation while keeping local playback. The limit counts failed requests and timeouts and does not cap spending. Monitor usage on your API account.

Only one generation runs at a time. Allow 60 seconds between attempts. Changing the limit preserves previous attempts. Separate test databases maintain their own counters. To transfer an animation between installations, download the 64 × 64 GIF and upload it for the same album.

### Home Assistant

**Color sync** sends the display background color as RGB values to a webhook. With a dynamic background, the color comes from the artwork. A manual background uses the configured color.

In **Settings → Home Assistant**, enable color sync and enter your Home Assistant base URL and a private webhook ID. Use the same ID in this automation and replace `light.living_room` with your light. To keep the example simple, it runs whenever the webhook fires.

```yaml
alias: VinylPi Color Sync
triggers:
  - trigger: webhook
    webhook_id: "replace_with_your_private_webhook_id"
    allowed_methods:
      - POST
    local_only: true
actions:
  - action: light.turn_on
    target:
      entity_id: light.living_room
    data:
      rgb_color:
        - "{{ trigger.json.r | int }}"
        - "{{ trigger.json.g | int }}"
        - "{{ trigger.json.b | int }}"
mode: restart
```

**Control from Home Assistant** works independently of the color webhook. Set `VINYLPI_API_TOKEN` to a long random value in `vinylpi.env`, restart and supply it in the `X-Api-Token` header of each POST request.

| Endpoint | Action |
| --- | --- |
| `/api/ha/music_mode/on` | Select Vinyl |
| `/api/ha/music_mode/off` | Select Off |
| `/api/ha/on` | Set Pixoo brightness to 100 |
| `/api/ha/off` | Set Pixoo brightness to 0 |

## Updates

Back up the [persistent data](#data-and-backups) first. Stop manually launched instances and leave a running systemd service under the updater's control. Use a clean `master` checkout with `origin` pointing to this repository.

```bash
cd ~/VinylPi64
bash scripts/update.sh --status
bash scripts/update.sh
```

Each push to `master` triggers [GitHub Actions](https://github.com/simontrost/VinylPi64/actions). The updater fetches the latest commit, downloads its ARM64 release archive and checks the commit ID and SHA-256 checksum. If the matching build is unavailable, the installed binary stays in place.

The updater stops an active service, fast-forwards the checkout, replaces the binary and restarts the service for an HTTP health check. An inactive service stays inactive. For custom installations, match `VINYLPI_UPDATE_DATA_DIR` and `VINYLPI_UPDATE_PORT` to the service.

> [!IMPORTANT]
> If the health check fails, the updater attempts to restore the previous executable and checkout. It cannot reverse database migrations. Keep a separate backup from before the update.

### Browser updates

For a standard systemd installation, run `bash scripts/install-web-updater.sh` once as the service user. The installer prints how to retrieve the private update token. Enter it on the **About** page when installing an update. A separate systemd worker restarts VinylPi64 and reports progress.

### Testing a development branch

Use a running standard service and an authenticated GitHub CLI (`gh auth login`). From your installed `master` checkout, replace `feature/example` with an existing trusted `feature/`, `fix/` or `refactor/` branch that has a successful build.

```bash
bash scripts/update.sh --branch feature/example
bash scripts/update.sh --status
```

The first run copies production data into `data/testing/<branch-hash>/` while the service is stopped. Later runs reuse that branch's copy. The test process can still access credentials and control the same hardware. Test changes stay in the test directory.

Run `bash scripts/update.sh --rollback` to return to the installed master build. Rebooting also clears the temporary systemd override. This option exits branch testing and does not select an arbitrary earlier release.

## Data and backups

| Path | Contents |
| --- | --- |
| `data/global/config.json` | Saved settings |
| `data/global/vinylpi.db` | Listening history, statistics, collection data, account tokens, caches and runtime state |
| `data/global/living_covers/` | Original GIF and Pixoo conversion for each saved album |
| `data/global/animations/` | Local animations |
| `vinylpi.env` | Private credentials and overrides |
| `data/testing/` | Separate development data, which may contain copies of credentials |

For a complete backup of a standard installation, stop `vinylpi64.service`, copy the entire `data/global/` directory and `vinylpi.env` if present to protected storage, then restart the service. Include any custom assets stored elsewhere. Keep a copy off the Pi.

For an online database snapshot, install the `sqlite3` command, then run the following from the project root. This example creates a **database-only** backup in your home directory.

```bash
(
  set -eu
  umask 077
  test -s data/global/vinylpi.db
  snapshot=$(mktemp "$HOME/vinylpi64-XXXXXXXX.db")
  sqlite3 -readonly data/global/vinylpi.db ".backup '$snapshot'"
  test "$(sqlite3 -readonly "$snapshot" 'PRAGMA integrity_check;')" = ok
  printf 'Verified SQLite snapshot: %s\n' "$snapshot"
)
```

To restore, stop VinylPi64 and preserve the current directory separately. Restore the matching files together in a fresh data directory. Keep old SQLite WAL and SHM files away from a restored standalone snapshot. Check ownership and permissions before starting the service.

Older installations with data outside `data/global` may need a one-time import using an earlier release. The current application refuses to initialize an empty default directory when it detects legacy data.

## Privacy and network access

- **Vinyl** sends a locally generated fingerprint and request metadata to an unofficial Shazam endpoint. Raw audio stays on the Pi during recognition. Debug WAV exports can contain recorded audio.
- **Metadata and lyrics** may send track details to MusicBrainz, LRCLIB and Genius. Spotify and Discogs use their respective account APIs when configured.
- **Pixoo** uses local device commands. Cloud discovery and community features contact Divoom. The Home Assistant webhook receives RGB values. [Living Covers](#living-covers) explains what generation sends to OpenAI.
- **Access control** is limited. `VINYLPI_API_TOKEN` protects only the four `/api/ha/` routes. Keep dashboard access on a trusted LAN or private network. Host and origin checks do not authenticate users. When proxying, preserve the expected Host header and add its exact value to `VINYLPI_ALLOWED_HOSTS` if needed.
- **Before sharing code**, exclude `vinylpi.env`, `data/`, debug exports and backup files. A ZIP of the whole project directory can include files ignored by Git.

## Troubleshooting

| Symptom | First check |
| --- | --- |
| No USB input | Run `arecord -l` and refresh the input list under **Settings → Audio**. Check the Pi's USB data port and adapter. |
| Dashboard loads but nothing is recognized | Select Vinyl, verify the input level, check internet access and try the WAV test below. |
| Track appears but the play count stays unchanged | Check **Statistics confirmations**. Short or intermittent matches may never reach the threshold. |
| Pixoo stays blank | Check the selected IP, brightness and LAN scan range. Try cloud discovery or the local scan in **Settings → Pixoo & Network**. |
| No Spotify connection | Check all three credentials, the exact callback URI and whether the browser can reach it. |
| Living Covers is missing | Check `OPENAI_API_KEY` in the project root and restart the process. |
| Another instance is using the data directory | Stop the existing service or manual process before running `check` or starting a second instance. |
| Update fails | Check the build for the current commit, inspect the logs and run `bash scripts/update.sh` again after resolving the error. |

### Service checks

```bash
sudo systemctl status vinylpi64.service --no-pager
sudo journalctl -u vinylpi64.service -n 100 --no-pager
curl -fsS http://127.0.0.1:8080/api/health
```

The health endpoint reports the backend and version. Check the audio input and Pixoo separately. Use `sudo systemctl stop vinylpi64.service` and `sudo systemctl start vinylpi64.service` to stop and start the service.

### Test recognition with a WAV file

Use a 16-bit mono or stereo PCM WAV file up to 32 MiB. The command processes up to the first 30 seconds. Replace `sample.wav` with your own recording.

```bash
cd ~/VinylPi64
# Generate the fingerprint locally.
./target/release/vinylpi64 recognize-file sample.wav --fingerprint-only

# Send the fingerprint to Shazam and print the recognition result.
./target/release/vinylpi64 recognize-file sample.wav
```

## Development

The backend uses Rust and Axum. The frontend uses HTML, CSS and JavaScript. For a Linux build, install stable Rust 1.89 or newer and run these commands from the repository root.

```bash
sudo apt update
sudo apt install -y build-essential pkg-config libasound2-dev alsa-utils
cargo test --locked --workspace
cargo build --release --locked
```

With rustfmt, Clippy and Node.js 22 installed, run the additional checks below.

```bash
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
node --test tests/*.test.js
```

Compiling on a Pi Zero 2 W can exhaust its memory or storage. Use the prebuilt release or build on a larger ARM64 host.

## License and credits

VinylPi64's original code and documentation are licensed under [Creative Commons Attribution–NonCommercial 4.0 International](LICENSE). Third-party components retain their own license terms.

The [vendored fingerprinting module](vendor/shazam-fingerprint/README.md) contains a PCM-only subset of [shazamio-core](https://github.com/shazamio/shazamio-core/tree/3184590a91097f3b4fb62a2cdd247a932de154b5). The upstream snapshot includes the [MIT license and copyright notice](vendor/shazam-fingerprint/LICENSE). Its [signature serializer](vendor/shazam-fingerprint/src/signature_format.rs) credits [SongRec](https://github.com/marin-m/SongRec) as the port's source.
