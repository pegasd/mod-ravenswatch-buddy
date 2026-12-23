"""Per-user Windows setup and launcher for the shared RSMM mod."""
import base64
import configparser
import ctypes
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import winreg

import rsmm_setup as rsmm

ROOT = Path(__file__).resolve().parent
STATE = ROOT / "install.json"
BACKUP = ROOT / "rollback.json"
LOCAL = Path(os.environ["LOCALAPPDATA"])


class MissingDependency(ValueError):
    """Setup can offer local-only removal before any external changes."""


def steam_game():
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, r"Software\Valve\Steam") as key:
            steam = Path(winreg.QueryValueEx(key, "SteamPath")[0])
    except OSError:
        return ""
    libraries = {steam}
    for path in (steam / "steamapps/libraryfolders.vdf", steam / "config/libraryfolders.vdf"):
        if path.is_file():
            for value in re.findall(r'^\s*"(?:path|\d+)"\s*"([^"]+)"', path.read_text(
                    encoding="utf-8", errors="replace"), re.MULTILINE | re.IGNORECASE):
                libraries.add(Path(value))
    games = {p.resolve() for lib in libraries if lib.is_absolute()
             for p in (lib / "steamapps/common/Ravenswatch",)
             if (p / "Ravenswatch.exe").is_file()}
    return str(games.pop()) if len(games) == 1 else ""


def defaults(app, output):
    state = app / "overlay/install.json"
    previous = json.loads(state.read_text()) if state.exists() else {}
    profiles = rsmm.profiles(Path(os.environ["APPDATA"]))
    config = configparser.ConfigParser(interpolation=None)
    config["paths"] = {
        "game": previous.get("game") or os.getenv("RW_BUDDY_GAME_DIR") or steam_game(),
        "profile": previous.get("profile") or (str(profiles[0]) if len(profiles) == 1 else ""),
    }
    with output.open("w", encoding="utf-16") as f:
        config.write(f, space_around_delimiters=False)


def manager():
    override = os.getenv("RSMM_CLI")
    candidates = [Path(override)] if override else [
        LOCAL / "dev.rsmm.desktop/cli/current/rsmm.exe",
        LOCAL / "Ravenswatch Mod Manager/rsmm.exe",
    ]
    for path in candidates:
        if path.is_absolute() and path.is_file() and path.suffix.lower() == ".exe":
            return path
    if override:
        raise MissingDependency("RSMM_CLI must point to an existing rsmm.exe.")
    return None


def game_open(game):
    # Compare paths so an unrelated installation doesn't block this profile.
    shell = Path(os.environ["SystemRoot"]) / "System32/WindowsPowerShell/v1.0/powershell.exe"
    script = ("$game = Get-Process -Name Ravenswatch -ErrorAction SilentlyContinue | "
              "Where-Object { !$_.Path -or $_.Path -eq $env:BUDDY_EXE }; "
              "if ($game) { exit 1 }; exit 0")
    result = subprocess.run([shell, "-NoProfile", "-NonInteractive", "-Command", script],
                            env=dict(os.environ, BUDDY_EXE=str(game / "Ravenswatch.exe")),
                            timeout=30, creationflags=subprocess.CREATE_NO_WINDOW)
    return result.returncode != 0


def check_game(cli, game, profile, *, refresh=False):
    report = json.loads(rsmm.command(cli, game, profile, "doctor", "--game-dir", game,
                                    "--json", "--only", "exe-hash"))
    checks = [r for s in report.get("sections", []) for r in s.get("results", [])]
    if not checks or not report.get("ok"):
        raise ValueError("RSMM Doctor could not check the game executable.")
    stale = {"patterns.stale", "patterns.missing", "patterns.stale-mtime"}
    if any(r.get("code") in stale for r in checks):
        # A current game can be newer than the DB bundled with the desktop app.
        # Only let RSMM update it when its rolling channel matches this executable.
        if refresh:
            args = ("update-data", "--game-dir", game, "--json")
            available = json.loads(rsmm.command(cli, game, profile, *args, "--check"))
            if available.get("exe_match") is True:
                rsmm.command(cli, game, profile, *args)
                return check_game(cli, game, profile)
        raise ValueError("RSMM cannot verify this game build. Update Ravenswatch and RSMM, "
                         "then run Doctor. You can install the viewer on its own.")


def backup(before):
    # Inno may roll back its own files after RSMM has applied the mod.
    saved = {str(path): base64.b64encode(data).decode() if data is not None else None
             for path, data in before.items()}
    BACKUP.write_text(json.dumps(saved))


def rollback():
    for path, data in json.loads(BACKUP.read_text()).items():
        if data is None:
            Path(path).unlink(missing_ok=True)
        else:
            Path(path).write_bytes(base64.b64decode(data))


def setup(game, profile, state, output=None):
    if game_open(game):
        raise ValueError("Close Ravenswatch before changing the overlay.")
    if not game.is_absolute() or not (game / "Ravenswatch.exe").is_file():
        raise MissingDependency(f"Cannot find Ravenswatch.exe in {game}.")
    default = Path(os.environ["APPDATA"]) / "rsmm/mods/profiles/default"
    fresh = output and not state and profile == default and rsmm.profiles(Path(os.environ["APPDATA"])) == [default]
    if not profile.is_absolute() or not (profile.is_dir() or fresh):
        raise MissingDependency(f"Cannot find the RSMM profile folder {profile}.")
    game, profile = game.resolve(), profile.resolve()
    if state and (Path(state["game"]) != game or Path(state["profile"]) != profile):
        raise ValueError("Uninstall the existing overlay before changing game or profile.")
    if (game / "mods").is_junction() or (game / "mods").is_symlink():
        raise ValueError("The game's mods folder must not be a link or junction.")
    binary = (output or ROOT.parent) / "ravenswatch-buddy.exe"
    try:
        with rsmm.runtime(manager(), binary, offline=not output) as cli:
            apply_setup(cli, game, profile, state, output)
    except RuntimeError as error:
        raise MissingDependency(str(error)) from error


def apply_setup(cli, game, profile, state, output):
    if output:
        check_game(cli, game, profile, refresh=True)
    files = rsmm.apply(ROOT, cli, game, profile, state.get("mod_files", []),
                       remove=not output, is_running=lambda: game_open(game),
                       backup=backup if output else None)
    if output:
        new = dict(game=str(game), profile=str(profile), mod_files=files)
        try:
            # install-loader can replace the pattern database. Verify the installed copy.
            check_game(cli, game, profile)
            (output / "install.json").write_text(json.dumps(new))
        except Exception:
            rollback()
            raise


def launch(game):
    binary = ROOT.parent / "ravenswatch-buddy.exe"
    result = subprocess.run([binary, "paths"], check=True, stdout=subprocess.PIPE,
                            creationflags=subprocess.CREATE_NO_WINDOW)
    logs = Path(json.loads(result.stdout)["logs"])
    logs.mkdir(parents=True, exist_ok=True)
    with (logs / "launch.log").open("w", encoding="utf-8") as log:
        # RSMM may restore vanilla files between sessions, even when attaching.
        required = ("Ravenswatch.exe", "winhttp.dll", "rsmm/lib/rsmm.lua",
                    "mods/RavenswatchOverlay/init.lua", "mods/RavenswatchOverlay/collector.lua")
        missing = [name for name in required if not (game / name).is_file()]
        if missing:
            message = ("Missing " + ", ".join(missing) + ". Close the game, check your active "
                       "RSMM profile and rerun Buddy Setup with the overlay selected.")
            print(message, file=log)
            raise ValueError(message)
        running = game_open(game)
        print("Attaching to" if running else "Launching", game, file=log, flush=True)
        if not running:
            if (game.parent.parent / "appmanifest_2071280.acf").is_file():
                os.startfile("steam://rungameid/2071280")
            else:
                subprocess.Popen([game / "Ravenswatch.exe"], cwd=game)
        result = subprocess.run([binary, "bridge", "--game", game],
                                stdout=log, stderr=log, creationflags=subprocess.CREATE_NO_WINDOW)
        if result.returncode:
            raise ValueError(f"Buddy could not run the overlay. Check the game folder, active RSMM "
                             f"profile and loader. See {log.name} for details.")


def main():
    action, *args = sys.argv[1:]
    if action == "defaults":
        defaults(*map(Path, args[:2]))
        return
    if action == "rollback":
        rollback()
        return
    path = Path(args[2]) / "overlay/install.json" if action == "install" else STATE
    state = json.loads(path.read_text()) if path.exists() else {}
    if action == "launch":
        if not state.get("game"):
            raise ValueError("Run Buddy Setup and select the in-game overlay before playing.")
        launch(Path(state["game"]))
    elif action == "remove":
        setup(Path(state["game"]), Path(state["profile"]), state)
    elif action == "install":
        setup(Path(args[0]), Path(args[1]), state, Path(args[3]))
    else:
        raise ValueError("Unknown setup action")


if __name__ == "__main__":
    try:
        main()
    except Exception as error:
        detail = str(error)
        if isinstance(error, subprocess.CalledProcessError) and error.stderr:
            detail = error.stderr.strip()[-1200:]
        if sys.argv[1] == "launch" and Path(sys.executable).name.lower() == "pythonw.exe":
            ctypes.windll.user32.MessageBoxW(None, detail,
                                             "Ravenswatch Buddy", 0x10)
        elif sys.argv[1] == "launch":
            print(detail, file=sys.stderr)
        else:
            Path(sys.argv[-1]).write_text(detail, encoding="utf-8")
        # Only missing prerequisites allow the uninstaller to skip RSMM cleanup.
        sys.exit(20 if sys.argv[1] == "remove" and isinstance(error, MissingDependency) else 1)
