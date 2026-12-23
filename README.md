# Ravenswatch Buddy

An unofficial in-game overlay and desktop run viewer for Ravenswatch. Get suggestions during choices, track damage, and revisit your build at any point in a recorded run.

## Playing and watching

Launch Ravenswatch with the installed SteamOS launch option or the Windows **Ravenswatch with Buddy** shortcut. The Rust Buddy Bridge runs alongside the game, feeds the HUD and archives runs independently of the desktop window. The game still needs the RSMM loader and Buddy collector. The viewer can stay closed, including on Steam Deck.

To follow a Deck run from a Mac, add the Deck as a device in Desktop Buddy using its SSH host name. Keep the Deck reachable with SSH enabled. Select the device and open the newest run. Closing the viewer or losing the connection leaves the recorder running on the Deck.

## Setting up recording

On SteamOS and Windows x64, choose the overlay during installation. Buddy uses your existing RSMM CLI or downloads the [official command-line package](https://github.com/Ravenswatch-Modding/RavenswatchModManager/releases/tag/cli) from GitHub using system curl. No separate manager window is needed. Setup checks the upstream signature and archive hash and keeps the verified package in the Buddy data folder under `rsmm-cli` for offline removal. To refresh it, close setup, remove that folder and run setup again. Viewer-only setup skips this step. The game still uses RSMM and gameplay mods can disable public matchmaking.

## Install on SteamOS

1. In Desktop Mode, extract the Linux x86-64 archive from [Releases](https://github.com/pegasd/mod-ravenswatch-buddy/releases) into its own folder.
2. For the overlay, run Ravenswatch once and close it. Close RSMM if you already use it. Keep the default profile on a new install.
3. Open **Install Ravenswatch Buddy.desktop** or run `sh install.sh` in the extracted folder. Choose the viewer, overlay or both. Leave Steam running to add the viewer to **Library → Non-Steam**.
4. For the overlay, confirm the active RSMM profile and paste the generated command into **Ravenswatch → Properties → Launch Options**. Keep any unrelated options you need. Start the game from Steam.

**Enhanced telemetry is optional.** On restricted loaders it enables randomized talent and chest suggestions. It grants native game access to **every loaded mod**. Use it only if you trust them all. Standard mode supports recording, stats and starting talent suggestions.

Run the new installer again to update. To uninstall, remove Buddy's wrapper and any native access flag you added from Launch Options, then run `~/Applications/ravenswatch-buddy/uninstall.sh`. Remove the shortcut from Steam manually. Recordings, saves and the shared RSMM loader stay in place.

<details>
<summary>Manual overlay installation</summary>

1. Keep the extracted folder. In RSMM, select **Install from ZIP**, choose `RavenswatchOverlay.zip` and enable **Ravenswatch Buddy**.
2. Open **Settings → Diagnostics**, expand **Commands**, select **Apply mods** and confirm. Run **Doctor**. If the loader is missing, run **Doctor + repair** with the game closed.
3. Set Steam launch options to `"/absolute/path/to/launch.sh" %command%` using the actual path. For enhanced telemetry, prepend `RSMM_ALLOW_RAW_NATIVE=1 `.

</details>

The overlay appears above the minimap during gameplay. Buddy reads icons from the installed game. Recommendations are experimental, especially in co-op. The panel shows up to three damage sources during play and all eight on the results screen.

## Install on Windows x64

**Experimental.** Both Windows downloads are unsigned. Live gameplay verification is still in progress. [Releases](https://github.com/pegasd/mod-ravenswatch-buddy/releases) include one `SHA256SUMS` file for all downloads.

### Portable Desktop Buddy

Extract `ravenswatch-buddy-desktop-<version>-windows-x86_64.zip` to a writable folder. Keep `Buddy.portable.txt` beside `ravenswatch-buddy.exe` and open the EXE. No setup, game, Python or RSMM is required.

Copy recordings into `Data\library\recordings` and click **Refresh**, or use **Add server**. Move the entire folder to keep your library, settings and favorites. Keep `Data` private, as it can contain cached saves. SSH credentials stay on the PC. For in-game suggestions and recording, use Setup.

### Windows Setup

**Want to play and record?** Download the Setup EXE and select **Desktop Buddy and in-game overlay**. RSMM’s **Install from ZIP** installs only the collector. The separate **Ravenswatch with Buddy** shortcut starts the overlay and recorder. No command file is needed.

1. For the overlay, run Ravenswatch once and close it. Close RSMM if you already use it. Keep the default profile on a new install.
2. Run `ravenswatch-buddy-setup-<version>-windows-x86_64.exe`. Choose Desktop Buddy, the overlay or both. On a fresh interactive install, Setup selects both when it detects the RSMM CLI and Desktop Buddy alone otherwise. Setup runs as the current user and includes a private Python runtime for the overlay.
3. Confirm the game folder and **active RSMM profile**. Setup applies all enabled mods in that profile and checks the shared loader. If RSMM's local data is out of date, Setup asks RSMM for an update matching your game. If no match is available, install just the viewer or update the game and RSMM before retrying.
4. Open **Ravenswatch with Buddy** from Start to play and record. The shortcut launches the game or attaches to a running copy that already has the mod loaded. Use windowed or borderless mode. The panel hides when you switch away and the recorder stops when the game closes.

The Windows launcher uses standard telemetry and leaves Steam launch options alone. Buddy tracks observed rerolls and Star balances. Experimental marker tracing, reroll cost probes and Sandman slot readings require SDK-private functions and are unavailable on Windows. This also limits Sandman purchase advice. On restricted loaders, randomized talent and chest suggestions may be unavailable. Check `%LOCALAPPDATA%\Ravenswatch Buddy\logs\launch.log` if no panel appears. Buddy uses DejaVu Sans when installed, then Segoe UI. Set `RW_BUDDY_FONT` to override the body font.

Setup looks in Steam libraries and `%APPDATA%\rsmm\mods\profiles`. For custom paths set `RW_BUDDY_GAME_DIR`, `RSMM_MODS_DIR` and `RSMM_CLI` (absolute path to `rsmm.exe`). For unattended installation use `/VERYSILENT /COMPONENTS="viewer,overlay" /GAME="..." /PROFILE="..."` with the game and active profile folders.

Run Setup again to update or to restore files after a vanilla launch. To remove the overlay or switch profiles, close the game and RSMM and uninstall Buddy in **Settings → Apps** first. If the game, profile or RSMM is missing, you can remove just the application and shortcuts. The mod may remain active until you remove it in RSMM. Saves, recordings, mod settings and the shared loader stay in place. Save restoration requires Linux.

RSMM can disable public matchmaking while gameplay mods are active. See the [Windows build and troubleshooting notes](packaging/windows/README.md) for version checks, launch logs and instructions for testing on a current game build.

## Private co-op test

Start a private lobby. Each player who wants suggestions or a recording runs Buddy on their own machine. No connection between Buddy apps is required.

- Open the map to see ally damage from enemy hits observed on this device during the current chapter. Death’s Door alerts also appear during combat.
- Co-op telemetry and recordings automatically include available lobby display names, even for teammates without Buddy. This also applies to synced copies. The overlay, Run History and comparison report keep names hidden.
- In Run History, select an observed ally or press **P** (controller **View**, **Share**/**Create** or **−**). The Chronicle and recommendations belong to the recording player. A lobby pick alone cannot identify a damage slot.
- To compare clients, run `ravenswatch-buddy party <recording>` on each machine. The summary omits player names and account IDs. Keep raw recordings and saves private.

## Browse runs

- **Linux** — Open **Ravenswatch Buddy** from the applications menu or run `ravenswatch-buddy` directly.
- **Mac with Apple silicon** — Open the DMG from [Releases](https://github.com/pegasd/mod-ravenswatch-buddy/releases), drag **Ravenswatch Buddy** into **Applications**, then eject the disk image. The app is ad-hoc signed and has not been notarized.
- **Windows x64** — Open **Ravenswatch Buddy** from Start after [installing the viewer](#install-on-windows-x64). With both components installed, the viewer reads icons from the game folder you selected.

The viewer can open existing libraries without the game or mod. Run History lists files directly in `recordings/`. Saved Games reads backups from `checkpoints/<backup>/`. Move copies outside those locations to keep them out of the viewer. New runs record automatically while you play through the launcher, even with the viewer closed. Completed recordings use Zstandard compression.

- In **Run History**, select a run and scrub the timeline or select a Chronicle event. Hover over a talent or item for details. Hover over the total duration to see how Buddy calculated it.
- Hover over **?** for page shortcuts or click to pin them. Toggle help with **F1** or **?**, **Menu** on Xbox or Steam Deck, **Options** on PlayStation, or **+** on Switch. Click the end of the timeline to follow the latest event.
- With a controller, change tabs with the triggers, browse runs and events with the D-pad, inspect items with the left stick, and scroll the Chronicle with the right stick.
- On Windows, the viewer supports Xbox and other XInput-compatible controllers.
- To browse another device, select **Add server** and enter an SSH alias or `user@host` with working key authentication. Remote access is read-only. Buddy caches recordings, save profiles and artwork locally and retries disconnected hosts every minute. Favorites are local to the viewer. To remove a server, switch to another library and choose **Forget**. This deletes its cached runs, saves and server-specific favorites on this device. Shared artwork and remote files stay intact.
- On Windows, **Add server** uses the Windows OpenSSH Client optional feature.
- Each remote library refresh downloads up to 512 MiB of recording and checkpoint data from up to 128 new or changed files. Later refreshes continue the download. Each remote host has an 8 GiB library cache limit. All hosts share one local artwork cache with a 128 MiB texture budget.

## Where Buddy stores your data

Close the old viewer and game before updating. The first launch moves managed data from the old `ravenswatch-overlay` folder, or from the previous portable layout. Buddy checks the copied files before removing originals. Leave enough free space for a second copy during the move. If two recordings conflict, Buddy stops and keeps both. Manually archived runs stay where you put them.

| System | Application | Data folder |
| --- | --- | --- |
| Windows Setup | `%LOCALAPPDATA%\Programs\Ravenswatch Buddy` | `%LOCALAPPDATA%\Ravenswatch Buddy` |
| Windows portable | Extracted folder | `Data` beside the EXE |
| macOS | `/Applications/Ravenswatch Buddy.app` | `~/Library/Application Support/Ravenswatch Buddy` |
| Linux and SteamOS | `~/Applications/ravenswatch-buddy` | `~/.local/share/ravenswatch-buddy` |

- Local runs live in `library/recordings`, save backups in `library/checkpoints` and local stars in `library/favorites.json`. Remote libraries in `devices/<host>` include downloaded save profiles. Treat them as private. All Devices and imported folders store favorites under `all-devices` and `imports`.
- On Windows, settings are in `config/settings.json`, artwork in `cache/artwork` and logs in `logs` inside the data folder. On Mac, settings use the same relative path, artwork lives in `~/Library/Caches/Ravenswatch Buddy/artwork` and the log directory is `~/Library/Logs/Ravenswatch Buddy`.
- Linux uses `~/.config/ravenswatch-buddy/settings.json`, `~/.cache/ravenswatch-buddy/artwork` and `~/.local/state/ravenswatch-buddy/` for logs and overlay positions. Absolute `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_CACHE_HOME` and `XDG_STATE_HOME` override the defaults. The desktop installer adds `~/.local/bin/ravenswatch-buddy` if available.
- Run `ravenswatch-buddy paths` with an installed build to print resolved directories. For testing, set `RW_BUDDY_HOME` to an absolute, dedicated directory to isolate Buddy data. The portable marker always takes precedence.

The game keeps its live profile in `_Save`. RSMM manages its own profile, mod settings and loader. Buddy uses your existing SSH client and keys.

## Save and restore

Enable **Settings → Mods → Ravenswatch Buddy → Back up saves on Save & Quit** in the game. Use **Save & Quit** after a boss and wait at the menu for the backup. Buddy expects one local save profile.

**Restoring replaces the whole profile, including ranks and unlocks.** Close Ravenswatch and use **Saved Games → Restore** on the Linux gaming PC. Buddy verifies a recovery copy before switching. To undo, select the matching **Previous profile** by date and time. Progress from different profiles stays separate.

Run and backup retention default to **Unlimited**. In the mod settings, choose 5, 20 or 50 for either list. Older entries are removed as new ones are archived. Local favorites, manual backups and recovery copies are protected.

## Troubleshooting

- If Steam artwork is missing, open Buddy from Game Mode after Steam saves the shortcut. Restart Steam if the artwork still hasn't refreshed. Existing custom artwork takes priority.
- For terminal installation, run `sh install.sh --help`. For custom RSMM paths set `RSMM_CLI` to the executable and `RSMM_MODS_DIR` to the active profile folder.
- If the overlay is missing, verify the mod is enabled and check `~/.local/state/ravenswatch-buddy/logs/launch.log`.
- Buddy checks Steam libraries including SD cards. To select a specific installation, set `RW_BUDDY_GAME_DIR` to the full path of the folder containing `Ravenswatch.exe` for the launcher and Linux viewer.
- If icons are missing, run `./ravenswatch-buddy icon-check "/path/to/Ravenswatch"`.
- For optional Linux screenshot copies with Buddy visible, set `RW_BUDDY_SCREENSHOTS` to an existing absolute directory or set `overlay.screenshots_directory` in `settings.json`. For a new file, use `{"version":1,"overlay":{"screenshots_directory":"/home/deck/.screenshots"}}`. A missing folder disables copies for that session. Steam lists only the original.
- Damage by source can differ slightly from the game. **Since resume** means earlier damage could not be verified. Higher-difficulty epilogue tracking still needs confirmation.

## Build from source

Use stable Rust, Python 3 and a C compiler. Run `bash package.sh` on x86-64 Linux or `bash package.sh --macos` on macOS with Xcode command line tools. The Mac build installs pinned DMG tools in a Python virtual environment under `target/`.

On Windows x64, use Git Bash with PowerShell 7, MSVC Rust and the Visual Studio C++ build tools. Run `bash package.sh --windows` to build the viewer and overlay. The script verifies pinned Inno Setup and embedded Python downloads. Follow the [Windows test instructions](packaging/windows/README.md#build-and-test) to exercise Setup, capture a sample run and check the mod against RSMM.

Local builds write packages and SHA-256 checksums to `target/`. Windows builds produce both Setup and the portable ZIP. Run `ravenswatch-buddy --help` on an installed copy for recording and analysis commands. Buddy includes Germania One and third-party dependency notices in `licenses/` on Linux and Windows and `Contents/Resources/` on Mac.
