# Windows x64 builds

[Installation and component selection](../../README.md#install-on-windows-x64) · [RSMM desktop guide](https://docs.rsmm.me/getting-started/desktop-app/) · [RSMM troubleshooting](https://docs.rsmm.me/getting-started/troubleshooting/)

## Build and test

Use Windows x64, stable Rust for `x86_64-pc-windows-msvc`, Visual Studio C++ Build Tools with the Windows SDK, Git Bash, PowerShell 7 and Python 3.12. Run the following in Git Bash from the repository root. Keep the checkout's LF endings for shell scripts.

```bash
rustup show active-toolchain
cargo fmt --check
cargo clippy --locked --all-features --all-targets -- -D warnings
cargo test --locked --all-features
bash package.sh --windows
```

The build uses the `desktop` feature and embeds the Buddy icon. `build-setup.ps1` downloads portable Inno Setup 7.1.1 and the [Python 3.14.4 embeddable distribution](https://www.python.org/downloads/release/python-3144/) and verifies both SHA-256 digests. The overlay component installs Python privately for setup, launch and removal. The viewer works without Python or RSMM.

Find the unsigned installer and portable Desktop Buddy ZIP in `target/`. Both use the same Windows GUI build. Setup installs the viewer as `BuddyViewer.exe` and keeps `ravenswatch-buddy.exe` as a console program for scripts, diagnostics and the recorder. The ZIP includes only the executable, the `Buddy.portable.txt` marker with instructions, and licenses. The marker selects the desktop interface and puts Buddy's library in `Data` beside the executable, even when `RW_BUDDY_HOME` is set. Extract it separately from an installed copy.

If a locally running Buddy locks its EXE, use a separate Cargo output directory, for example `CARGO_TARGET_DIR=target/verify bash package.sh --windows`. The final packages and their test checksums still go to `target/`.

Run the installer test on a machine without an installed copy of Buddy. It creates a temporary per-user installation, Start menu shortcuts and an uninstall entry, then removes them.

```bash
python -X utf8 tests/windows-portable.py
pwsh -NoProfile -File tests/test-setup.ps1
```

The portable test verifies the ZIP contents, checks that the overlay command is unavailable and opens a sample recording after moving the extracted directory.

The installer test covers all three component selections, Unicode paths, upgrades, matching and mismatched game data, loader refresh, failed apply and removal, local-only removal after moving the game, and retention of settings. A disposable command-line program simulates RSMM for these file operations. A separate hidden test window publishes sample rows in RSMM's state-file format. The installed launcher must detect that window, read fresh data and archive a run on exit. The Rust window test checks painting, topmost and click-through flags, and focus preservation.

To check the installer's embedded mod with a real RSMM CLI, run the following in PowerShell from the repository root. The test only imports and lints in a temporary profile. It does not apply mods or start Ravenswatch.

```powershell
$cli = Join-Path $env:LOCALAPPDATA 'dev.rsmm.desktop\cli\current\rsmm.exe'
python -X utf8 tests/windows-rsmm.py --cli $cli
```

CI runs Rust checks on pushes and pull requests. Only version tags build and test the installer and portable ZIP. Before uploading the installer, it checks the mod ZIP using the [source revision for CLI 60](https://github.com/Ravenswatch-Modding/RavenswatchModManager/tree/e36dbe8b3e8c385e09bd023185a213f3fa69d0bc), including the SDK event definitions and symbol map. To reproduce that check with a local checkout, run `python -X utf8 tests/windows-rsmm.py --source <rsmm-checkout>`. The pin is a test dependency. Setup prefers the player's installed CLI. Releases include one `SHA256SUMS` file for all platforms.

## RSMM compatibility

The [desktop app](https://github.com/Ravenswatch-Modding/RavenswatchModManager/releases/latest), [CLI](https://github.com/Ravenswatch-Modding/RavenswatchModManager/releases/tag/cli), [loader and Lua SDK](https://github.com/Ravenswatch-Modding/RavenswatchModManager/releases/tag/loader) and [game patterns](https://github.com/Ravenswatch-Modding/RavenswatchModManager/releases/tag/pattern-db) have separate update channels. A current manager can encounter an unsupported game executable.

- Setup honors `RSMM_CLI` first, then checks the desktop app's updated CLI and finally `%LOCALAPPDATA%\Ravenswatch Mod Manager\rsmm.exe`. When no CLI is installed, setup obtains a signed x64 package (CLI 62 or newer, ABI 1) and extracts it temporarily. An invalid override stops setup. Select the active profile explicitly when there are several. Keep the game and manager closed during installation and removal.
- Setup runs Doctor against the selected executable. If the local patterns are stale or missing, it calls `update-data --check --json` and only requests an update when `exe_match` is true. It checks again after loader installation. A mismatch stops overlay installation before import. No game hash is hardcoded.
- RSMM can report a successful Doctor result with a missing or outdated loader. Setup also checks the individual loader codes, runtime files, enabled mod and hero capture flag. RSMM's shared loader and game data remain after uninstall.
- The Windows overlay uses standard telemetry. RSMM reserves the pointer toolkit used by the experimental marker trace, reroll cost probe and Sandman slot modules for its SDK. The Windows build packages their inactive interfaces. It still records offer replacements and Star changes when the cards are identifiable. Linux retains all three probes. Setup does not enable raw native access or edit Steam launch options.

## Removing Buddy after moving the game

If the original game, RSMM profile or CLI is missing, the uninstaller offers to remove only Buddy’s application files and shortcuts. The mod can remain active. Remove it in RSMM when the profile is available again, then reinstall Buddy with the new paths if needed.

Unattended removal stops by default when a dependency is missing. Pass `/LOCALONLY=1` to the uninstaller to accept this fallback. A running game or failed RSMM apply still blocks removal.

## Pre-release playtests

Use the Setup EXE and portable ZIP from `bash package.sh --windows` on native Windows x64, with the same checks as the tag workflow. Record the commit, checksums, game version, RSMM version and selected components. If a native builder is unavailable, wait for the tagged packages. Keep private debug launchers out of the installation test.

## Verify a live game

1. On a matching game build, install both components and launch **Ravenswatch with Buddy** from Start. Steam installations use the Steam launch URI. Other installations use the selected game executable. If the game is already open, the launcher can attach only after the mod has loaded.
2. Start a run in windowed or borderless mode. Check that the panel appears above the minimap without taking focus, hides on Alt+Tab and reappears on return. Open a choice and check the hero and displayed suggestions against the game. Some offers are unavailable with restricted telemetry.
3. Finish the run or close the game. Open **Ravenswatch Buddy** and check the recording in Run History. Check `logs\launch.log` and `library\recordings` under `%LOCALAPPDATA%\Ravenswatch Buddy`. Setup keeps programs in the separate per-user Programs folder. The launcher queries `ravenswatch-buddy.exe paths` so it uses the same Windows known folder as the recorder.
4. If the panel stays hidden, compare `launch.log` with RSMM's Log page. `HUD active` means the collector published a fresh snapshot. An empty `overlay.rows` in `mods\RavenswatchOverlay\.rsmm_state` is normal in menus. During play, check for disabled hero capture or game values. A successful Lua initialization alone cannot confirm full telemetry. After RSMM restores a vanilla installation, reapply the active profile and rerun Setup if files are missing.

The automated tests exercise packaging, telemetry transport and recording. Confirm actual hero capture, damage values and choice timing in a live game before reporting them as verified.
