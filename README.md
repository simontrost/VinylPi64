# VinylPi64

<p align="center">
  <img src="https://img.shields.io/badge/platform-Raspberry%20Pi%20Zero%202%20W-red" alt="Platform: Raspberry Pi Zero 2 W">
  <img src="https://img.shields.io/badge/backend-Rust-orange" alt="Rust">
  <img src="https://img.shields.io/badge/license-CC--BY--NC%204.0-blue" alt="License: CC BY-NC 4.0">
  <a href="https://github.com/simontrost/VinylPi64/stargazers"><img src="https://img.shields.io/github/stars/simontrost/VinylPi64?style=flat&logo=github&label=stars" alt="GitHub stars"></a>
</p>

VinylPi64 identifies music from a USB turntable using a native Rust fingerprinting client or from **Spotify**, builds a custom **64×64 pixel frame**, and displays it on a **Divoom Pixoo-64**. A local web app provides controls, settings, lyrics, device management, and listening statistics.

<p align="left">
  <img src="assets/readme/Logo.png" width="400" alt="VinylPi64 logo">
</p>

## Features

- Vinyl recognition from USB audio using native Rust audio fingerprinting and Spotify playback recognition
- Album artwork, artist, title, album, genre, and track metadata
- Low-power audio standby with configurable wake-on-audio
- Pickup usage tracking based on configurable input-level thresholds
- Custom Pixoo renderer with:
  - dynamic or manual background and text colors
  - configurable cover size, typography, spacing, and marquee text
  - fallback images
- Local web app with:
  - discogs integration and digital record shelf, randomizer
  - live dashboard updates and Vinyl / Spotify / Off modes
  - synchronized lyrics and track information
  - Pixoo brightness, channels, discovery, reboot, and community GIFs
  - statistics for listening time, pickup usage, songs, artists, albums, genres, and more
- SQLite storage for songs, statistics, caches, and runtime state
- optional living/animated covers
- optional Home Assistant color-sync integration

## Hardware

This project was built and tested with:

- Raspberry Pi Zero 2 W
- Audio-Technica AT-LP120XUSB
- Divoom Pixoo-64

Other hardware can work as well, but may require adjustments. A turntable without USB output needs a compatible USB audio interface, and another display type requires a different display integration.

## Screenshots

### Pixoo display examples

These 64 × 64 previews are enlarged 4×. [Living Covers](#living-covers-optional) animate the artwork, and long track titles scroll to fit the display. Textual information covers song, artist, album (all optional).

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

## Installation and deployment

VinylPi64 is developed in Rust using the Axum framework, with an HTML/CSS/JavaScript frontend.

The prebuilt binaries currently target **64-bit Raspberry Pi OS (`aarch64`)**. They are published as versioned releases. Validate USB audio, Pixoo connectivity and your configuration before enabling automatic startup.

> [!IMPORTANT]
> These instructions are for a fresh installation. Preserve any existing `data/global` directory and local environment file. Do not run two instances controlling the same hardware.

### 1. Install system packages

On 64-bit Raspberry Pi OS:

```bash
sudo apt update
sudo apt install -y git curl alsa-utils tar coreutils
```

### 2. Clone and install

```bash
git clone --branch master https://github.com/simontrost/VinylPi64.git ~/VinylPi64
cd ~/VinylPi64
mkdir -p data/global
bash scripts/update.sh
```

The updater downloads the tested ARM64 binary from GitHub Releases. No local Rust compiler, Docker installation or GitHub token is required.

### 3. Validate the installation

Check the configuration and database before starting the server:

```bash
./target/release/vinylpi64 --root . --data-dir data/global check
```

Check whether your USB audio device is available:

```bash
arecord -l
```

### 4. Start the web app

```bash
./target/release/vinylpi64 --root . --data-dir data/global --bind 0.0.0.0 --port 8080
```

Open:

```text
http://<device-ip>:8080/
```

On many local networks, this may also work:

```text
http://vinylpi.local:8080/
```

### 5. Enable automatic startup (optional)

Once you have verified the hardware and web interface, stop the manually started instance with Ctrl+C. Make sure any other instance controlling the same hardware is stopped before installing the service.

```bash
bash scripts/install-service.sh
```

The installer creates and enables `vinylpi64.service`, using port 8080 and `data/global` for persistent runtime data. It refuses to overwrite an existing service with the same name.

Useful commands:

```bash
sudo systemctl start vinylpi64.service
sudo systemctl stop vinylpi64.service
sudo systemctl restart vinylpi64.service
sudo systemctl status vinylpi64.service
journalctl -u vinylpi64.service -f
```

## Updating VinylPi64

On the Raspberry Pi, from a clean `master` checkout:

```bash
cd ~/VinylPi64
bash scripts/update.sh
```

Each push to `master` triggers automated tests, static analysis and a native ARM64 build through GitHub Actions. Tested binaries are published to the versioned release matching `Cargo.toml`, using the full commit hash in the archive filename. If the newest commit has no published build yet, the updater stops without replacing the installed executable. Check [GitHub Actions](https://github.com/simontrost/VinylPi64/actions) before updating.

The updater automatically:

- Fetches the latest `master` commit.
- Downloads the corresponding ARM64 binary.
- Verifies the commit identity and SHA-256 checksum.
- Updates the source checkout using a fast-forward.
- Stops the running systemd service, if installed and active.
- Retains the existing executable temporarily for rollback.
- Installs the new executable.
- Restarts the previously running service and performs an HTTP health check.

Stop any manually started instance with Ctrl+C before updating. If the service was not running, the updater does not start it automatically. For a custom service data directory or port, set `VINYLPI_UPDATE_DATA_DIR` or `VINYLPI_UPDATE_PORT` to match the service configuration.

If the health check fails, the updater attempts to restore the previous executable and source checkout.

> [!IMPORTANT]
> Database schema changes are not automatically rolled back. Keep an independent backup of `data/global` before updating.

### Browser updates (optional)

For the standard systemd installation, run `bash scripts/install-web-updater.sh` once as the VinylPi64 service user. The About page can then request a versioned update using the private update token. The separate systemd worker restarts the application and reports progress. Do not expose the dashboard publicly.

## Persistent data

Existing installations using `data/global` can update in place. The updater does not replace configuration, statistics, caches, or credentials. Stop the service before copying its SQLite database, or use a consistent SQLite backup.

If your only copy of the data predates the current `data/global` layout, use the earlier release to complete its one-time import before updating. The current application does not import historical installations automatically. It refuses to initialize an empty default data directory when older data is detected.

## Building from source

### Requirements

- Rust stable (1.89+)
- `pkg-config`
- `libasound2-dev`
- Optional: `alsa-utils` for `arecord -l`

On Linux:

```bash
sudo apt update
sudo apt install -y pkg-config libasound2-dev alsa-utils
cargo test --locked --workspace
cargo build --release --locked
```

Compiling directly on a Raspberry Pi Zero 2 W may exceed its available memory and disk capacity. Using the prebuilt ARM64 binary from GitHub Releases or building on a stronger ARM64 Linux host is recommended. The repository does not currently provide a local cross-compilation script.

### Optional: measure pickup SQLite latency on a Raspberry Pi

Diagnostics are disabled at the normal log level. To measure without changing
the audio or database processing, temporarily add (or extend an existing
`RUST_LOG` setting with the diagnostics target) in `vinylpi.env`:

```dotenv
RUST_LOG=vinylpi64=info,tower_http=warn,vinylpi64::audio::diagnostics=debug
```

If the systemd service already sets `RUST_LOG` in its environment, adjust that
setting instead. Restart the service after enabling or disabling diagnostics.
With the updated binary running and pickup usage enabled, play a record and
collect two comparable 10-minute windows without changing audio settings or
calibrating. First measure with no active statistics polling:

```bash
start="$(date '+%F %T')"
sleep 600
end="$(date '+%F %T')"
sudo journalctl -u vinylpi64.service --since "$start" --until "$end" -o cat \
  | bash scripts/pickup-diagnostics.sh
```

Then repeat with regular read-only requests to the statistics endpoint
(adjust service name or port for custom installations):

```bash
start="$(date '+%F %T')"
stop=$((SECONDS + 600))
requests=0
errors=0
while (( SECONDS < stop )); do
  requests=$((requests + 1))
  curl -fsS --max-time 10 -o /dev/null \
    'http://127.0.0.1:8080/api/stats?scope=combined&year=all' \
    || errors=$((errors + 1))
  sleep 1
done
end="$(date '+%F %T')"
printf 'Statistics requests: %s (%s failed)\n' "$requests" "$errors"
sudo journalctl -u vinylpi64.service --since "$start" --until "$end" -o cat \
  | bash scripts/pickup-diagnostics.sh
```

Compare the number of measured non-empty pickup flushes, their p95/max
wall-clock duration (including mutex wait and transaction work), failures,
capture queue drops, ALSA recoveries and unexpected stream stops. A queue
drop is one lost PCM frame (normally half a second); an ALSA recovery is a
discontinuity marker, not a measured amount of lost audio. Neither metric
alone proves that SQLite caused the problem. Zero flushes means no latency
sample was collected, not zero latency. These diagnostics do not count
intentional frame discards during configuration changes or all possible
downstream recognition interruptions.

If latency or audio gaps increase noticeably under statistics load,
investigate the pickup write path before changing its scheduling. Restore the
previous `RUST_LOG` value (or remove the temporary setting), then restart the
service. No database schema changes or extra application dependencies are
needed.

## Configuration

Most options can be changed from the **Settings** page. This includes:

- audio device, sample rate, channels, and recording duration
- adaptive recording durations after failed recognitions
- wake-on-audio, pickup thresholds, and Vinyl/Spotify standby behavior
- Spotify polling interval
- Pixoo layout, colors, text, cover size, and scrolling
- fallback images and Pixoo discovery
- Home Assistant integration and debug settings

The configuration is stored in:

```text
data/global/config.json
```

Runtime data is stored in:

```text
data/global/vinylpi.db
```

This database contains song history, play counts, listening statistics, caches, and the current dashboard state.

## Living covers (optional)

Add `OPENAI_API_KEY=your_project_key` to the private `vinylpi.env` and restart the service. Leave it unset to hide Living covers and disable playback and generation. Your OpenAI project needs billing and GIF preview access for the selected model to generate animations. Only enable this on a trusted LAN. Anyone with dashboard access can initiate paid requests. Use a dedicated API project and monitor its usage.

1. Open a synced Discogs record in Record Shelf and select the sparkle button.
2. Choose **Generate** or **Upload GIF**. For a saved album select **Replace** first. Confirm replacement only if you want to update all editions sharing the cover.
   - **Generate** sends a 512 × 512 copy of the selected artwork and your optional motion direction to OpenAI after charge confirmation. Choose GPT-Image-2.6 Flare or Sunburst and low, medium or high quality. Closing the dialog does not cancel a running job.
   - **Upload GIF** processes the file locally and uses no API quota. Preview the actual Pixoo conversion before saving. One pending upload is kept for five minutes. Limits are 8 MiB, 160 frames, 2048 pixels per side and 64 Mi pixels across all frames. Frames are center-cropped, sampled down to at most 16 and displayed at 150 ms each.
3. Choose **Settings → Display → Album covers → Live** and save. Static is the default. Playback only reads local files. Albums without a saved animation use normal artwork.

The data directory contains `living_covers/<album hash>/original.gif` and `pixoo.gif`. Album artist and normalized title identify a shared animation across compatible editions. Back up this directory with your database. The Pixoo master has up to 16 frames. Scrolling text can require multiple loops in one device upload.

To move artwork between separate branch and production data directories, download the 64 × 64 GIF from the test instance and upload it for the same album in production.

One generation job can run at a time. **Settings → OpenAI** shows whether the key is configured locally. Opening settings makes no API request. Under **Daily generation limit**, choose 0–100 attempts per rolling 24 hours per database (default 10). Set 0 to pause generation while keeping local playback. Changes apply on save and preserve previous attempts. Allow at least 60 seconds between attempts. The reservation is stored before sending, including failed or timed-out calls. No automatic retries. These are request limits, not a monetary cap. Different test deployments with separate data directories have separate limits.

## Optional: API token

Home Assistant control endpoints (`/api/ha/*`) require an API token:

```bash
VINYLPI_API_TOKEN=replace_with_a_long_random_value
```

Store it in `vinylpi.env` and keep that file private. **The other dashboard and device-control endpoints are not authenticated by this token.** Run the server only on trusted networks; do not expose the web server (port 8080 by default) directly to the public internet. Host and cross-origin checks are not a substitute for authentication.

## Optional: Home Assistant

VinylPi64 can send the dominant album-cover color to a Home Assistant webhook whenever a new song is recognized.

Enable the integration in the Settings page and provide:

- Home Assistant base URL
- webhook ID

Example Home Assistant automation:

```yaml
alias: VinylPi Color Sync
triggers:
  - trigger: webhook
    webhook_id: vinylpi_cover_color
    allowed_methods:
      - POST
      - PUT
    local_only: true
conditions:
  - condition: state
    entity_id: input_boolean.vinylpi_color_sync
    state: "on"
actions:
  - action: light.turn_on
    target:
      entity_id:
        - light.lamp1
        - light.lamp2
    data:
      rgb_color:
        - "{{ trigger.json.r | int }}"
        - "{{ trigger.json.g | int }}"
        - "{{ trigger.json.b | int }}"
mode: restart
```

Additional local API endpoints can be used for Pixoo power, music mode, and remote GIF playback.

## Troubleshooting

### Audio device not found

```bash
arecord -l
```

Verify that the configured device-name filter matches the listed USB device.

### Web app starts, but recognition does not

Check the service logs or run the recognizer manually:

```bash
./target/release/vinylpi64 --help
```

### Pixoo does not respond

- confirm that the Pixoo and VinylPi are on the same network
- use device discovery in the Pixoo page
- verify the saved IP address
- reboot the Pixoo from the web app

### Service fails after an update

Check the service status and logs:

```bash
sudo systemctl status vinylpi64.service --no-pager
sudo journalctl -u vinylpi64.service -n 100 --no-pager
```

After resolving the issue, run the updater again:

```bash
cd ~/VinylPi64
bash scripts/update.sh
```

The updater keeps a temporary copy of the previous executable during installation. It attempts to restore that executable and the source checkout if the health check fails. Database restoration is a separate operation; stop the service before restoring an independently created backup.

## License

VinylPi64 is licensed under the Creative Commons Attribution–NonCommercial 4.0 International license.

See [LICENSE](LICENSE) for the full license text.
