## [0.5.2] - 2026-12-07

### Build & Dependencies

- Update serde_json to 1.0.157

### Continuous Integration

- Javascript tests
- Rust version 1.89.0
## [0.5.1] - 2026-12-03

### Bug Fixes

- UI polish
## [0.5.0] - 2026-12-03

### Features

- Lyrics from LRCLIB
- Synchronized lyrics in spotify mode
- Track length on dashboard
- Multiple spotify accounts, individual statistics
## [0.4.5] - 2026-12-03

### Bug Fixes

- Spin report layout, design
- Reduce card usage in frontend
## [0.4.4] - 2026-12-03

### Bug Fixes

- Restore instant recognition

### Continuous Integration

- Fix formatting, flawed allocation
## [0.4.3] - 2026-12-02

### Bug Fixes

- Config caching
## [0.4.2] - 2026-12-02

### Bug Fixes

- Groove-out logic less aggressive
- Simplify logging
- Fallback logic time based

### Maintenance

- Update gitigore
## [0.4.1] - 2026-12-01

### Features

- New progressive recognition mode
## [0.4.0] - 2026-12-01

### Features

- Tool tips in settings

### Bug Fixes

- Labeling of prediction in history

### Refactoring

- Restructure codebase and strengthen quality checks

### Maintenance

- Update gitignore
## [0.3.5] - 2026-12-01

### Bug Fixes

- Improve shazam-discogs artist matching
## [0.3.4] - 2026-11-30

### Bug Fixes

- Improve prediction, track duration considers sampling duration
## [0.3.3] - 2026-11-30

### Bug Fixes

- Improve shazam-discogs matching stability
## [0.3.2] - 2026-11-30

### Bug Fixes

- Transition channel switch
## [0.3.1] - 2026-11-30

### Bug Fixes

- Configuration auto wake/slepp through wizard
- Transitions
## [0.3.0] - 2026-11-30

### Features

- Smart detection mode
- Setup wizard
- Run-out groove detection
## [0.2.3] - 2026-11-30

### Features

- Update button
## [0.2.2] - 2026-11-30

### Bug Fixes

- Pickup usage time by centralized continous audio service
## [0.2.1] - 2026-11-26

### Bug Fixes

- Version num in cargo.toml

### Documentation

- Add scrolling text gif to readme

### Maintenance

- Update release workflow
## [0.2.0] - 2026-11-26

### Features

- Track length
- Search entries in database
- Music library remove entries
- Listening history
- Edit entries in music lib
- Reimplement track length feature
- New method for scrolling text/gifs

### Bug Fixes

- Correct Discogs connection status
- Restore Rust backend migration features
- Correct slice index type in spin report
- Resolve Clippy warning in audio capture
- Audio migration, source switching and spin report
- Audio selector
- Discogs matching
- Scrolling text flickering and timing
- Discogs tracklist numbering
- Dashboard UI card bg
- Dashboard card flickering
- Stats page show more button
- Musicbrainz repetitive 503 error
- Statistics animation on mouse event
- Album counter
- Font preview
- More debug log
- Turn record fallback on B-C
- Remove whitespace in statistics under more
- Instantly show fallback logo image when recognizer gets started
- Fallback image getting overwritten bei last gif
- Preserve playback counting state across restarts
- Resolve Shazam title variants against Discogs collection
- Restructure search database feature
- (try) to fix ALSA broken pipe error
- Font preview
- Music Library search card
- Dashboard jumps to current track when lyrics open
- Less aggressive logging of ALSA recovery
- Clean up slop UI
- Some more UI cleanup
- Settings cache bug
- About icon and description
- Use color gradient on dashboard
- Music lib search double card
- Version number in cargo.lock

### Performance

- Improve maintainability, perf, etc.

### Documentation

- Update README

### Build & Dependencies

- Use commit-specific ARM64 release archives
- Update install and update scripts

### Testing

- Update testsuite

### Maintenance

- Stop tracking local configuration
- Remove obsolete Python and cross-build files
- Change port
- Finalize rust migration to master
## [rust-dev] - 2026-10-28

### Bug Fixes

- Scroll speed
- Resolve Rust Clippy warnings

### Performance

- Benchmark test

### Refactoring

- Migrate VinylPi64 to Rust

### Continuous Integration

- Automate Rust ARM64 deployment

### Styling

- Fix Rust formatting
## [1.0-python] - 2026-10-26

### Features

- Scroll animation as gif
- Third scrolling option (divoom text)
- Automation turn off -> pixoo off

### Bug Fixes

- Remove malfunctionion scrolling option
- Restructure settings and UI
- UI consistency
- Better exception handling/error logging
- No automatic gif fetch
- Error handling of timeout
- Yet some more error messages, more intuitve logging

### Testing

- Remove obsolete test
## [0.9.2] - 2026-10-26

### Bug Fixes

- Concurrent SQLite log writes
- Use standard logging, no classify bs

### Performance

- Compressed logo
## [0.9.1] - 2026-10-23

### Testing

- Remove ai slop specific tests, test core functionality instead
## [0.9] - 2026-10-23

### Features

- Turn record fallback image
- Font preview
- Profiles
- Autho, profile pic
- Add to discogs button
- Share stats
- Progress bar for generating share img
- Icons for share and download
- Vinyl dashboard button
- Spotify integration
- Multiple spotify accounts, one for each account
- Genre for spotify stats
- Spotify polling mechanism configurable
- Album tracklist in dashboard
- Genius scraper for lyrics format
- More customizable display layouts
- New font styles
- Energy save/automatic turn off for spotify recognition
- Pickup time usage
- Wake on audio
- Auto sleep
- USB Audio automatic detection + dropdown
- Refresh button placement and icon
- Inital random record button
- Random record features supports discogs collection folders as dropdown
- Send HA webhook on shutdown
- UI settings polish
- Cache scraped lyrics
- Share stats for all version
- Yearly data
- Colored share icon
- Vinyl spinning loader
- HA webhook on auto wake
- Initial logs page
- Pixoo discovery in settings
- Version tags in about page

### Bug Fixes

- UI polish
- Mobile UI bottom nav bar and settings
- Mobile settings page
- Remove obsolete paragraph
- Settings button position mobile
- UI profile and login
- Share stats via
- Image composition
- Share stats native dialog
- Image composition
- Delete useless sentences
- Individual last album cover on dashboard for spotify/vinyl
- Remove useless cards in statistics
- Fallback image when playback is off
- Profiles/session no longer global but device specific, binary mutex for recognition system
- SSE context session
- Session flicker, fallback issues
- Multiple statistics entries on single song session
- Discogs matching
- Tracklist dropdown icon
- Lyrics more/less button placement
- Spotify mode display refresh after settings changed
- Save button mobile
- Display layout preview in mobile
- UI polish
- Font preview name mismatch
- Settings dropdown arrows
- Rework old automatic turn off
- Remove useless text on mobile settings page
- Input validation error on pickup usage settings
- Core mechanic of wake up, works now when system is in OFF state
- Settings mess
- Remove hardware specific information in settings
- Remove virtual audio inputs form dropdown
- Settings: audio and display card unfolded after refresh
- Set explicit User-Agent for Discogs cover downloads
- Random button positioning
- Prefer shazam cover over discogs, configurable
- Fallback bug due to case sensitive comparison
- Discogs alphabetic sorting looks stupid in band names
- Rmv case specific entries, use shazam mainly
- Fallback image folder structure
- Fallback image path
- No auto wake on manual start, option to force manual shutdown
- WIP UI updates and synchronisation errors
- Look of gen image
- Rebrand statistics share
- Desktop version also uses spinning vinyl loader now
- HA webhook also on manual start
- Remove slider
- Prune HA detour
- Move pixoo automations to pixoo settings
- Discovery only as fallback
- Config race condition
- Logging refresh and clear
- UI polish

### Performance

- Statistic page, blocking spotify and lastfm api calls
- Pixoo skip identical frames
- Logo compressed
- Remove auto discovery on PixooClient

### Refactoring

- Folder structure web

### Documentation

- Update readme
- Update README

### Build & Dependencies

- Fix CI, profile auto wake

### Testing

- Fix CI tests
- Fix CI

### Fx

- UI polish
## [0.8] - 2026-08-01

### Features

- Inital discogs integration
- Skip record indicatioN
- Spin record feature
- Invert automatic colors option

### Bug Fixes

- Dicogs api token in .env instead of web ui
- Guard watcher, better matching to discogs
- Dicogs spin record
- Display update
- Mobile view color settings
- Remove useless UI cards, more compact design
- UI mobile navigation bar
- Navigation alignment
- Mobile nav bar margins and alignment
- Top card in about

### Documentation

- Update readme

### Buid

- Github CI
## [0.7] - 2026-07-31

### Features

- ´sqllite database instead of json
- Favicon
- Inital UI upgrade
- SSE realtime update
- Adaptive recording

### Bug Fixes

- UI design scroll view
- UI color input
- Statistics mobile view
- Prixoo brightness slider knob
- Fallback image use button
- UI polish
- Useless intro cards
- Frontend update
- Fast pixo refresh
- Adaptiva sampling
- Adaptive sampling UI input field

### Refactoring

- Remove old dependencies and APIs

### Documentation

- Update README

### Build & Dependencies

- Conversion from json to db
## [0.6] - 2026-05-05

### Features

- Logo as fallback

### Bug Fixes

- Language
- More minimalistic
- Fix
- Looks
- Stats card height
- Stats card height fr
- Syntax error
- Height of expanded cards

### Documentation

- Update readme

### Rmv

- Useless cards
## [0.5] - 2026-04-30

### Features

- Home assistant integration in web config editor
- New logo
- Web logo
- New genre and album cover statistic
- Spotify API for more accurate duration stats
- New dasboard song card
- Track and artist info in dashboard
- New logo
- Info stats

### Bug Fixes

- Config
- Typo
- Remove obsolete debug wav paht in audio settings
- Expand genre blacklist
- Track duration more stable for features
- Fetch duration time w/o cache
- Fallback timer for no duration found through APIs
- Typo

### Documentation

- Update readme
- Try to fix logo in readme
- Try to fix logo in readme
- Update readme
- Update readme
## [0.4] - 2026-02-19

### Features

- Home assistant integration
- Send dynamic background rgb to ha
- Control HA integration from config

### Bug Fixes

- Correctly load auto sleep
- Canonical title for title variants
- Canonical logic, score function
- Update after fallback
- Rework score system
- Lock album
- Bug if NONE
- Api token and ip not in code

### Refactoring

- Main.py

### Documentation

- Update readme
## [0.3] - 2025-12-16

### Features

- Inital dashboard feature
- Html and js
- Settings, cleaner look
- Cosmetics
- Upload images
- Fallback image handler
- New fallback folder
- Turn app on/off
- Cleaner look
- Cleaner look
- Stats, about page
- Initalize python project
- Support/social links
- Pixoo settings
- Expandable stat cards
- Share buttons stats
- Auto sleep
- Save amount of minutes listened to music
- Lyrics button
- Genius api via scraping

### Bug Fixes

- Missing import in main
- Forgor main
- Dashboard
- Vinylpi side: udpate cover and album
- Sidebar
- Reload config after updating through web interface
- Config update durin song
- Update fallack image
- Fallback image rotation, folder
- Language de->en
- Small lang err
- Wrong pic ID in HTTP request
- Small language error, default reset value
- Relative links
- Refactor css
- Album counter
- Import
- Duplicate api config post
- Relative imports
- Imports, mobile view
- Typo
- Rmv overkill gunicorn
- Correct call of main due to package
- Statistics style (overflow)
- Relative import for python project
- Robust song statistics, cleanup
- Center text correct with padding
- Center text correct with padding in recognition.py
- Share image stats creation
- Duplicate api stats
- Wrong gitignore entry -> display readme image correctly
- Reboot button
- Pixoo settings page
- Song length algorithm more robust
- Not checking for song length correctly
- Finally remove bug
- I hate python identation
- Correctly load device id and mac
- Lyrics button
- Lyrics button
- Rework scraping
- Try to fix lyrics
- Daboard cosmetics
- Daboard cosmetics 2.0
- Error in js
- Daboard cosmetics 3.0
- Daboard cosmetics 4.0

### Refactoring

- Refactor
- Refactor
- Config loading

### Documentation

- Update README
- Update README
- Update readme

### Build & Dependencies

- Update requirements
- Python version for audiooop-lts
- Update requirements

### Testing

- Boost send gif performance

### Rmv

- Obsolete share button
## [0.2] - 2025-12-05

### Features

- Real life example image for README.md
- Custom font
- Dynmaic text color

### Bug Fixes

- Synchronize text marquee
- Synchronize scroll text
- Bump default failures to 3

### Performance

- Scrolling

### Documentation

- Add badges to README
- Update Licence text in README
- Update Licence text in README
- Add custom pixel font to README
## [0.1] - 2025-12-01

### Features

- Search for device name in pixoo_discovery.py
- Marquee
- Dynamic bg
- Asynchron recognition and gui
- Fallback image
- Fallback tolerance
- Assets folder

### Bug Fixes

- Argument error, module version
- Save found IP adress
- PixooClient' object has no attribute 'auto_reset_gif_id
- Obsolete imports from divoom_api.py
- Text height
- Image layouts
- Except block fonts
- Font calculation
- Parameter mismatch
- No gui thread when song didn't change
- No update after pausing song
- Config cleanup
- Comments
- Config error
- Tuple cast
- Config output -> debug path
- Ip checks, logs
- Error pulling cover
- Missing :
- Obsolete config entry
- Fallback image suffix

### Refactoring

- Refactoring, cleanup

### Documentation

- Update README.md

### Maintenance

- .gitignore

### Reverts

- Revert
