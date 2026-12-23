"""SteamOS user installation. No root privileges or third-party Python packages."""
import argparse
import contextlib
import fcntl
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

SOURCE = Path(__file__).resolve().parent
sys.path.insert(0, str(SOURCE))
import rsmm_setup
import steam_art

NAME = steam_art.NAME
DATA = Path(os.environ.get("XDG_DATA_HOME", ""))
if not DATA.is_absolute():
    DATA = Path.home() / ".local/share"
CLI = Path.home() / ".local/bin/ravenswatch-buddy"
APP = Path.home() / "Applications/ravenswatch-buddy"
ENTRY = DATA / "applications/ravenswatch-buddy.desktop"
STATE = APP / ".buddy-install.json"
PENDING = APP / ".steam-requested"
FILES = (
    "ravenswatch-buddy", "viewer.sh", "launch.sh", "steam.sh", "RavenswatchOverlay.zip",
    "install.sh", "uninstall.sh", "buddy_setup.py", "rsmm_setup.py", "steam_art.py",
    "README.md", "CHANGELOG.md", "licenses/ThirdPartyNotices.txt", "licenses/GermaniaOne-OFL.txt",
    *("artwork/" + name for name in steam_art.ART),
)


def dialog(*args):
    result = subprocess.run(["kdialog", "--title", NAME, *args], text=True, stdout=subprocess.PIPE)
    if result.returncode == 1:
        raise SystemExit(0)
    result.check_returncode()
    return result.stdout.strip()


def select(paths, prompt, gui):
    if len(paths) == 1:
        return paths[0]
    if not paths or not gui:
        raise ValueError(prompt)
    options = [item for p in paths for item in (str(p), str(p))]
    return Path(dialog("--menu", prompt, *options))


def write(path, content, mode=0o644):
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=path.parent) as tmp:
        staged = Path(tmp) / path.name
        staged.write_bytes(content)
        staged.chmod(mode)
        staged.replace(path)


def save(state):
    write(STATE, json.dumps(state, indent=2).encode(), 0o600)


def desktop():
    return (f"[Desktop Entry]\nType=Application\nName={NAME}\n"
            f'Exec="{APP}/viewer.sh"\nIcon={APP}/artwork/icon.png\n'
            "Terminal=false\nCategories=Game;\n").encode()


def install_files(managed):
    if not managed and (APP / "ravenswatch-buddy").exists():
        if not all((APP / name).is_file() for name in ("RavenswatchOverlay.zip", "launch.sh")):
            raise ValueError(f"Unrecognized installation at {APP}. Move it aside before setup.")
    elif not managed and any((APP / name).exists() for name in FILES):
        raise ValueError(f"Setup would overwrite files in {APP}. Move them aside before setup.")
    for name in FILES:
        if not (SOURCE / name).is_file():
            raise ValueError(f"Missing package file {name}. Extract the whole Linux archive.")
    for name in FILES:
        if (APP / name).parent.is_symlink():
            raise ValueError(f"Unexpected linked installation directory for {name}.")
        executable = name.endswith(".sh") or name == "ravenswatch-buddy"
        write(APP / name, (SOURCE / name).read_bytes(), 0o755 if executable else 0o644)


def remove_files(state):
    config = state.get("steam")
    if config and Path(config) in steam_art.accounts() and state.get("artwork"):
        steam_art.sync(Path(config), APP, ENTRY, remove=True)
    if state.get("desktop") and ENTRY.exists() and ENTRY.read_bytes() == desktop():
        ENTRY.unlink()
    if state.get("cli") and CLI.is_symlink() and CLI.readlink() == APP / "ravenswatch-buddy":
        CLI.unlink()
    for name in FILES:
        path = APP / name
        if not path.parent.is_symlink():
            path.unlink(missing_ok=True)
    PENDING.unlink(missing_ok=True)
    STATE.unlink()
    for folder in (APP / "licenses", APP / "artwork", APP):
        with contextlib.suppress(OSError):
            folder.rmdir()


def game_options(native):
    prefix = "RSMM_ALLOW_RAW_NATIVE=1 " if native else ""
    return f'{prefix}"{APP}/launch.sh" %command%'


def show_options(native):
    line = game_options(native)
    message = ("In Steam open Ravenswatch > Properties > Launch Options.\n"
               "Keep any existing options you need. Remove any older Buddy wrapper.\n\n" + line)
    if shutil.which("qdbus6"):
        dialog("--yes-label", "Copy launch options", "--no-label", "Done", "--yesno", message)
        if not subprocess.run(["qdbus6", "org.kde.klipper", "/klipper", "setClipboardContents", line],
                              capture_output=True).returncode:
            return
    dialog("--inputbox", "Copy this line into Ravenswatch launch options", line)


def choose(args):
    opts = dialog("--separate-output", "--checklist", f"Install or update in {APP}\n"
                  "Close Ravenswatch. Overlay setup downloads the signed RSMM CLI if missing.",
                  "desktop", "Desktop application", "on",
                  "steam", "Add desktop application to Steam", "on",
                  "artwork", "Install Steam library artwork", "on",
                  "overlay", "In-game overlay and run recording", "off").splitlines()
    for key in ("desktop", "steam", "artwork", "overlay"):
        setattr(args, key, key in opts)
    if not args.desktop:
        args.steam = args.artwork = False
    if not args.steam:
        args.artwork = False
    if args.overlay:
        choice = dialog("--menu", "Choose overlay permissions. Enhanced telemetry lets EVERY "
                        "loaded mod access native game memory. Use only with mods you trust.",
                        "basic", "Standard · stats, recording and starting talents",
                        "native", "Enhanced · randomized talent and chest recommendations")
        args.native = choice == "native"


def setup(args, gui):
    if APP.is_symlink() or any(c in str(APP) for c in '"$%`\\\r\n'):
        raise ValueError("Use a regular home directory without shell or desktop expansion characters.")
    state = json.loads(STATE.read_text()) if STATE.exists() else {}
    if args.sync_artwork:
        if state.get("steam") and Path(state["steam"]) in steam_art.accounts():
            config = Path(state["steam"])
            if state.get("artwork") and steam_art.sync(config, APP, ENTRY):
                PENDING.unlink(missing_ok=True)
        return
    if args.uninstall:
        if not state:
            raise ValueError("No installer-managed Buddy installation found.")
        if gui:
            dialog("--warningyesno", "Remove Buddy and its installed mod? Recordings, saves, "
                   "settings and the shared RSMM loader stay in place.\n\n"
                   "Also remove Buddy from Ravenswatch launch options before playing again.")
        if state.get("profile"):
            cli, game = rsmm_setup.discover(SOURCE, DATA)
            profile = Path(state["profile"])
            if not profile.is_dir() or str(game) != state["game"]:
                raise ValueError("Game or RSMM profile moved. Check the installation before removal.")
            with rsmm_setup.runtime(cli, SOURCE / "ravenswatch-buddy", offline=True) as manager:
                rsmm_setup.apply(SOURCE, manager, game, profile, state["mod_files"], remove=True)
        remove_files(state)
        msg = "Removed Buddy. Recordings, backups and settings are preserved."
        if state.get("profile"):
            msg += "\nRemove Buddy's wrapper and native access flag from Ravenswatch launch options."
        if state.get("steam"):
            msg += "\nIn Steam, right-click Buddy and select Manage > Remove non-Steam game."
        print(msg)
        if gui:
            dialog("--msgbox", msg)
        return

    if gui:
        choose(args)
    if not (args.overlay or args.desktop):
        raise ValueError("Select the desktop application or the overlay.")
    if args.desktop and ENTRY.exists() and ENTRY.read_bytes() != desktop():
        raise ValueError(f"Existing shortcut differs. Check {ENTRY} before continuing.")
    if args.overlay:
        cli, game = rsmm_setup.discover(SOURCE, DATA)
        profile = select(rsmm_setup.profiles(DATA), "Select the active RSMM profile. "
                         "For terminal setup set RSMM_MODS_DIR.", gui)
        if state.get("profile") and (state["profile"] != str(profile) or state["game"] != str(game)):
            raise ValueError("Buddy is already installed in a different game or profile.")
        if gui:
            dialog("--yes-label", "Apply mods", "--yesno",
                   f"Apply enabled mods from {profile} to {game}?\n"
                   "RSMM will install its loader if missing. Close RSMM before continuing.")
    if args.steam:
        configs = steam_art.accounts()
        if args.account:
            configs = [p for p in configs if p.parent.name == args.account]
        config = select(configs, "Choose the signed-in Steam account. Start Steam first. "
                        "For terminal setup use --account ID.", gui)

    install_files(state.get("installed"))
    state["installed"] = True
    save(state)
    notes = []
    if args.desktop:
        write(ENTRY, desktop(), 0o755)
        state["desktop"] = True
        try:
            CLI.parent.mkdir(parents=True, exist_ok=True)
            CLI.symlink_to(APP / "ravenswatch-buddy")
            state["cli"] = True
        except FileExistsError:
            pass  # Leave existing user commands alone.
        except OSError as error:
            notes.append(f"Could not add the optional command in {CLI.parent}: {error}")
        save(state)
        notes.append(f"Desktop application installed in {APP}.")
    if args.overlay:
        with rsmm_setup.runtime(cli, SOURCE / "ravenswatch-buddy") as manager:
            files = rsmm_setup.apply(SOURCE, manager, game, profile, state.get("mod_files", []))
        state.update(profile=str(profile), game=str(game), mod_files=files)
        save(state)
        notes.append("Overlay installed. Complete setup in Steam launch options.")
    if args.steam:
        state.update(steam=str(config), artwork=args.artwork or state.get("artwork", False))
        save(state)
        try:
            notes.append(steam_art.register(config, APP, ENTRY, PENDING, state["artwork"]))
            if state["artwork"]:
                notes.append("If the artwork is missing, open Buddy from Steam. "
                             "You may need to restart Steam for the artwork to appear.")
        except (ValueError, OSError, subprocess.SubprocessError) as error:
            notes.append(f"Steam integration needs attention. {error}")
    print("\n".join(notes))
    if args.overlay:
        print(game_options(args.native))
    if gui:
        dialog("--msgbox", "\n\n".join(notes))
        if args.overlay:
            show_options(args.native)


def main():
    parser = argparse.ArgumentParser(description="Install Ravenswatch Buddy for this Linux user.")
    parser.add_argument("--desktop", action="store_true", help="install the local run viewer")
    parser.add_argument("--steam", action="store_true", help="add the viewer to Steam")
    parser.add_argument("--account", help="Steam userdata folder number")
    parser.add_argument("--artwork", action="store_true", help="include Steam artwork")
    parser.add_argument("--overlay", action="store_true", help="apply the overlay through RSMM")
    parser.add_argument("--native", action="store_true",
                        help="include native access for ALL mods in the suggested Steam command")
    parser.add_argument("--uninstall", action="store_true")
    parser.add_argument("--yes", action="store_true", help="uninstall without graphical confirmation")
    parser.add_argument("--sync-artwork", action="store_true", help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.steam and not args.desktop or args.artwork and not args.steam or args.native and not args.overlay:
        parser.error("--steam requires --desktop, --artwork requires --steam, --native requires --overlay")
    gui = len(sys.argv) == 1 or (args.uninstall and not args.yes)
    if gui and not shutil.which("kdialog"):
        parser.error("Use KDE Desktop Mode or run install.sh --help for terminal options.")
    try:
        # Keep two setup windows from modifying the same installation at once.
        lock = os.open(Path.home(), os.O_RDONLY)
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            setup(args, gui)
        finally:
            os.close(lock)
    except (ValueError, OSError, KeyError, RuntimeError, subprocess.SubprocessError) as error:
        detail = str(error)
        if isinstance(error, subprocess.CalledProcessError):
            detail = (error.stderr or error.stdout or detail).strip()[-1000:]
        if gui:
            dialog("--error", detail)
        sys.exit(detail)


if __name__ == "__main__":
    main()
