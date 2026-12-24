# Ravenswatch Buddy

An unofficial in-game overlay and desktop run viewer for Ravenswatch. Get suggestions during choices, track damage, and revisit your build at any point in a recorded run.

## Playing and watching

Launch Ravenswatch with the installed SteamOS launch option or the Windows **Ravenswatch with Buddy** shortcut. The Rust Buddy Bridge runs alongside the game, feeds the HUD and archives runs independently of the desktop window. The viewer can stay closed, including on Steam Deck.

To follow a Deck run from a Mac, add the Deck as a device in Desktop Buddy using its SSH host name. Keep the Deck reachable with SSH enabled. Select the device and open the newest run. Closing the viewer or losing the connection leaves the recorder running on the Deck.

## Standalone Bridge

Download the installer for your platform from [Releases](https://github.com/pegasd/mod-ravenswatch-buddy/releases). Close the game before installing Buddy. Setup leaves game files alone.

**Upgrading from 0.3.0 or earlier?** Disable the old Buddy collector and restore a clean game installation first. On SteamOS, remove the old Buddy wrapper from Launch Options before setup. Keep unrelated custom options. Your recordings and backups can stay in place.

Bridge supports Ravenswatch **1.06.02.03.27532**. Bridge checks the executable hash and records only supported builds. It reads gameplay state from the selected game and watches its level log. It never writes to the game process. If access is denied, keep your normal system permissions and check the log.

### When Ravenswatch updates

Keep the Steam launch command unchanged. If Buddy cannot verify the game build, Steam can still start Ravenswatch. The overlay, recording and automatic backups pause. Check **Settings → Buddy Bridge** on the gaming device or select that device from your Mac. Install a compatible Buddy update in the same location and launch the game normally. Buddy checks again each launch. Existing runs and backups stay available.

## Install on SteamOS

In Desktop Mode, download **`ravenswatch-buddy-<version>-linux-x86_64.desktop`** from Releases and open it. Allow execution when KDE prompts. The installer contains the viewer, Bridge and Steam artwork. Leave the default choices selected for the complete installation.

When prompted, choose **Steam → Exit** and confirm after Steam closes. Reopen Steam and play Ravenswatch normally. Setup only fills empty launch options for the selected account. If the command is already installed, you can leave Steam running.

If Steam has a custom command, remains open, or has no Ravenswatch entry yet, Setup offers a command to copy into **Ravenswatch → Properties → Launch Options**. Keep any custom settings. For the standard SteamOS user, the command is

```sh
"/home/deck/Applications/ravenswatch-buddy/ravenswatch-buddy" play -- %command%
```

- **SteamOS / Linux** — Put `"/absolute/path/to/ravenswatch-buddy" play -- %command%` in the game's Steam launch options. Bridge uses the game in the launch command, including an installation on removable storage. To specify a folder, add `--game "/path/to/Ravenswatch"` before `--`. Add `--headless` for recording alone. Removing the launch option disables the integration.
- **Windows x64** — From a source build, run `ravenswatch-buddy.exe play --game "D:\SteamLibrary\steamapps\common\Ravenswatch"` before starting the game in Steam. Bridge waits up to two minutes for its window. Windows gameplay testing is pending.
- **Settings** — Select one gaming device in Desktop Buddy and open **Settings → Buddy Bridge**. Use up/down to select a row and left/right to change it. The preview updates as you browse. The Apply shortcut is Square on PlayStation, X on Xbox, Y on Switch or R on a keyboard. Choose **Apply to** the named device to save its overlay, solo Save & Quit backups (off by default), history and backup limits, and Linux screenshot preferences in `bridge.json` in its configuration directory. Restart Ravenswatch if already open. Steam launch options stay the same.
- **Melodies** — The Chronicle lists confirmed melodies when first observed, including ones already active on resume. They inform suggestions without an overlay announcement. Older recordings without melody data cannot establish when a melody was acquired.
- **Screenshot copies** — On Linux, enable Steam’s uncompressed PNG copies and keep the overlay visible. **Auto** checks Buddy’s configured folder first, then Steam’s enabled PNG folder if unambiguous. **On** falls back to `~/.screenshots`. The directory must exist. **Off** disables Buddy copies only. Steam keeps the original.
- **Mac** — Use the normal desktop viewer and the gaming device’s SSH library. The gaming device records independently.

Bridge reads the local hero, held talents and tiers, item stacks, stats, modifiers, game time and score counters. In co-op, talent advice requires a verified local menu owner. When Bridge identifies the full party, switch heroes in Run History to see observed teammate health. The host usually has no separate damage counter for an ally. Buddy leaves that total unavailable and keeps your damage separate. In solo and co-op, Buddy can suggest magical objects, consumables, Grimoire rewards and Sandman purchases, and explain known refugee and corpse trades. In co-op, Bridge checks that the menu belongs to your game window and waits for the choices to settle after a reroll. Opening advice can also use the fixed starting pool. These menu readers are experimental. Exact refugee trades, teammate details, hit targets and victory detection still need work. A sustained solo death with no feathers followed by a level exit can register as Defeat. A co-op defeat requires the game's loss signal, no feathers and verified zero health for everyone at exit. Ambiguous exits stay Recorded.

To uninstall, remove the Buddy launch command from Steam and run `sh ~/Applications/ravenswatch-buddy/uninstall.sh`. Recordings and backups stay in place.

## Install on Windows x64

### Windows Setup

Run **`ravenswatch-buddy-setup-<version>-windows-x86_64.exe`**. Setup defaults to Desktop Buddy and Bridge. Confirm the detected Steam library or select the folder containing `Ravenswatch.exe`. Find it in Steam under **Manage → Browse local files**. Start **Ravenswatch with Buddy** from the Start menu. It opens the game through Steam and waits for the selected game window. If the game moves, Buddy searches Steam libraries again. Rerun Setup to choose between multiple installations. Launching the game directly through Steam skips Bridge on Windows. To join an open game, select this PC in Desktop Settings and choose **Start Buddy Bridge**. You can close Desktop while recording.

## Browse runs

- **Linux** — Open **Ravenswatch Buddy** from the applications menu or run `ravenswatch-buddy` directly.
- **Mac with Apple silicon** — Open the DMG from [Releases](https://github.com/pegasd/mod-ravenswatch-buddy/releases), drag **Ravenswatch Buddy** into **Applications**, then eject the disk image. The app is ad-hoc signed and has not been notarized.
- **Windows x64** — Open **Ravenswatch Buddy** from Start after [installing the viewer](#install-on-windows-x64). With both components installed, the viewer reads icons from the game folder you selected.

The viewer can open existing libraries without the game. Run History lists files directly in `recordings/`. Saved Games reads backups from `checkpoints/<backup>/`. Move copies outside those locations to keep them out of the viewer. New runs record automatically while you play through the launcher, even with the viewer closed. Completed recordings use Zstandard compression.

- In **Run History**, select a run and scrub the timeline or select a Chronicle event. Hover over a talent or item for details. Hover over the total duration to see how Buddy calculated it.
- Hover over **?** for page shortcuts or click to pin them. Toggle help with **F1** or **?**, **Menu** on Xbox or Steam Deck, **Options** on PlayStation, or **+** on Switch. Click the end of the timeline to follow the latest event.
- With a controller, change tabs with the triggers, browse runs and events with the D-pad, inspect items with the left stick, and scroll the Chronicle with the right stick.
- On Windows, the viewer supports Xbox and other XInput-compatible controllers.
- To browse another device, open **Manage devices** from the device menu and enter an SSH alias or `user@host` with working key authentication. Remote libraries are read-only. Buddy can write Bridge settings only when you choose **Apply** for a specific device. Buddy caches recordings, save profiles and artwork locally and retries disconnected hosts every minute. Favorites are local to the viewer. To remove a server, switch to another library, select its row in **Manage devices** and confirm **Forget** (F, Triangle on PlayStation, Y on Xbox or X on Switch). This deletes its cached runs, saves and server-specific favorites on this device. Shared artwork and remote files stay intact.
- On Windows, **Manage devices** uses the Windows OpenSSH Client optional feature.
- Each remote library refresh downloads up to 512 MiB of recording and checkpoint data from up to 128 new or changed files. Later refreshes continue the download. Each remote host has an 8 GiB library cache limit. All hosts share one local artwork cache with a 128 MiB texture budget.

## Where Buddy stores your data

Close the old viewer and game before updating. The first launch moves managed data from the old `ravenswatch-overlay` folder, or from the previous portable layout. Buddy checks the copied files before removing originals. Leave enough free space for a second copy during the move. If two recordings conflict, Buddy stops and keeps both. Manually archived runs stay where you put them.

| System | Application | Data folder |
| --- | --- | --- |
| Windows Setup | `%LOCALAPPDATA%\Programs\Ravenswatch Buddy` | `%LOCALAPPDATA%\Ravenswatch Buddy` |
| Earlier Windows portable builds | Extracted folder | `Data` beside the EXE |
| macOS | `/Applications/Ravenswatch Buddy.app` | `~/Library/Application Support/Ravenswatch Buddy` |
| Linux and SteamOS | `~/Applications/ravenswatch-buddy` | `~/.local/share/ravenswatch-buddy` |

- Local runs live in `library/recordings`, save backups in `library/checkpoints` and local stars in `library/favorites.json`. Remote libraries in `devices/<host>` include downloaded save profiles. Treat them as private. All Devices and imported folders store favorites under `all-devices` and `imports`.
- On Windows, settings are in `config/settings.json`, artwork in `cache/artwork` and logs in `logs` inside the data folder. On Mac, settings use the same relative path, artwork lives in `~/Library/Caches/Ravenswatch Buddy/artwork` and the log directory is `~/Library/Logs/Ravenswatch Buddy`.
- Linux uses `~/.config/ravenswatch-buddy/settings.json`, `~/.cache/ravenswatch-buddy/artwork` and `~/.local/state/ravenswatch-buddy/` for logs and overlay positions. Absolute `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_CACHE_HOME` and `XDG_STATE_HOME` override the defaults. The desktop installer adds `~/.local/bin/ravenswatch-buddy` if available.
- Run `ravenswatch-buddy paths` with an installed build to print resolved directories. For testing, set `RW_BUDDY_HOME` to an absolute, dedicated directory to isolate Buddy data. The portable marker always takes precedence.

The game keeps its live profile in `_Save`. Buddy uses your existing SSH client and keys.

## Save and restore

Use **Desktop Buddy → Settings → Back up on Save & Quit** and apply before launching the game. Use **Save & Quit** after a boss and wait at the menu for the backup. Buddy expects one local save profile.

**Restoring replaces the whole profile, including ranks and unlocks.** Close Ravenswatch and use **Saved Games → Restore** on the Linux gaming PC. Buddy verifies a recovery copy before switching. To undo, select the matching **Previous profile** by date and time. Progress from different profiles stays separate.

Run and backup retention default to **Unlimited**. In Bridge settings, choose 5, 20 or 50 for either list. Older entries are removed as new ones are archived. Local favorites, manual backups and recovery copies are protected.

## Troubleshooting

If a run is missing, verify your launch option or shortcut, the game version and the selected device. The viewer alone cannot record gameplay. Close the game before changing installations. `ravenswatch-buddy paths` prints Buddy’s resolved directories.

For offline diagnostics, `inspect --state file.json` accepts a single JSON snapshot such as `{"status":"fresh","data":{"level":2}}`. Use `replay run.jsonl --instant` for recordings. File-based diagnostic commands require an explicit snapshot path.

Run `ravenswatch-buddy regression <recordings-directory>` to inspect solo and co-op menus. Each entry under `menus` reports the opening time and milliseconds until confirmed contents. A null delay means the recording has no confirmed contents for that opening. New captures distinguish searching, retrying, unverified data and waiting for a matching second sample. The timings measure Bridge recognition. They exclude rendering time. Starting menus wait for the actual cards, and local co-op picks require matching inventory or talent changes.

## Build from source

Use stable Rust, Python 3 and a C compiler. Run `bash package.sh` on x86-64 Linux or `bash package.sh --macos` on macOS with Xcode command line tools. The Mac build installs pinned DMG tools in a Python virtual environment under `target/`.

On Windows x64, use Git Bash with PowerShell 7, MSVC Rust and the Visual Studio C++ build tools. Run `bash package.sh --windows` to build the viewer and overlay. The script verifies pinned Inno Setup downloads. Follow the [Windows test instructions](packaging/windows/README.md#build-and-test) to exercise Setup.

Local builds write packages and SHA-256 checksums to `target/`. Run `ravenswatch-buddy --help` on an installed copy for recording and analysis commands. Buddy includes Germania One and third-party dependency notices in `licenses/` on Linux and Windows and `Contents/Resources/` on Mac.
