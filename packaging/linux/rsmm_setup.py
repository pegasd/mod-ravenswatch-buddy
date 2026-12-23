"""Install Buddy through the RSMM CLI. Never run a global repair or restore."""
from contextlib import contextmanager
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

MOD = "RavenswatchOverlay"


def game_open(proc=Path("/proc")):
    for pid in proc.iterdir():
        if not pid.name.isdigit():
            continue
        try:
            if (pid / "comm").read_bytes().lower().startswith(b"ravenswatch.exe"):
                return True
            if any(arg.lower().endswith(b"ravenswatch.exe")
                   for arg in (pid / "cmdline").read_bytes().split(b"\0")):
                return True
        except (FileNotFoundError, ProcessLookupError, PermissionError):
            continue
    return False


def profiles(data):
    if os.getenv("RSMM_MODS_DIR"):
        return [Path(os.environ["RSMM_MODS_DIR"]).expanduser().resolve()]
    root = data / "rsmm/mods/profiles"
    return sorted(p for p in root.glob("*") if p.is_dir()) or [root / "default"]


def discover(source, data):
    if game_open():
        raise ValueError("Close Ravenswatch before changing the overlay.")
    cli = Path(os.getenv("RSMM_CLI") or data / "dev.rsmm.desktop/cli/current/rsmm")
    if not cli.is_file() or not os.access(cli, os.X_OK):
        if os.getenv("RSMM_CLI"):
            raise ValueError(f"Cannot execute RSMM_CLI at {cli}.")
        cli = shutil.which("rsmm")
    game = Path(subprocess.run(["sh", source / "steam.sh"], check=True, capture_output=True,
                               text=True).stdout.strip())
    if not game.is_absolute() or not (game / "Ravenswatch.exe").is_file():
        raise ValueError("Cannot locate Ravenswatch. Set RW_BUDDY_GAME_DIR and retry.")
    return cli, game


@contextmanager
def runtime(cli, binary, *, offline=False):
    if cli:
        yield cli
        return
    with tempfile.TemporaryDirectory(prefix="buddy-runtime-") as work:
        folder = Path(work) / "cli"
        result = subprocess.run([binary, "setup-runtime", folder, *(["--offline"] if offline else [])],
                                stdin=subprocess.DEVNULL, capture_output=True, timeout=420,
                                creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        if result.returncode:
            raise RuntimeError(result.stderr.decode("utf-8", "replace").strip()[-1000:]
                               or "Could not prepare the verified RSMM CLI.")
        yield folder / ("rsmm.exe" if os.name == "nt" else "rsmm")


def command(cli, game, profile, *args):
    env = dict(os.environ, RSMM_MODS_DIR=str(profile), RSMM_GAME_DIR=str(game))
    return subprocess.run([cli, *args], env=env, stdin=subprocess.DEVNULL,
                          capture_output=True, text=True, check=True, timeout=240,
                          creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0)).stdout


def verify_loader(run, game):
    def present():
        return all((game / path).is_file() for path in
                   ("winhttp.dll", "rsmm/lib/rsmm.lua", "asset_map.json"))

    def diagnose():
        report = json.loads(run("doctor", "--game-dir", game, "--json",
                                "--only", "loader", "--only", "loader-flags",
                                "--only", "asset-map", "--only", "mods"))
        # Doctor can report success with a missing loader because it is optional for asset mods.
        problems = {"loader.not-installed", "loader.runtime-missing", "loader.stale-dll",
                    "loader.stale-plant", "loader.patterns-missing"}
        codes = {r.get("code") for section in report.get("sections", [])
                 for r in section.get("results", [])}
        return report.get("ok"), present() and not codes.intersection(problems)

    ok, ready = diagnose() if present() else (False, False)
    if not ready:
        run("install-loader", game)
        ok, ready = diagnose()
    if not ok or not ready:
        raise ValueError("Loader verification failed. Open RSMM > Settings > Diagnostics > "
                         "Commands and run Doctor.")
    flags = game / "rsmm_loader_flags.json"
    if not flags.is_file() or "RSMM_ENABLE_HERO_CAPTURE" not in json.loads(flags.read_text()):
        raise ValueError("RSMM did not enable hero capture. Check the selected profile.")


def apply(source, cli, game, profile, previous, remove=False, is_running=game_open, backup=None):
    if is_running():
        raise ValueError("Ravenswatch is running. Close it before changing the mod.")
    profile.mkdir(parents=True, exist_ok=True)
    library = profile / MOD
    runtime = game / "mods" / MOD
    for folder in (library, runtime):
        if folder.is_symlink() or (os.name == "nt" and folder.is_junction()):
            raise ValueError(f"Refusing to replace linked mod directory {folder}")
        manifest = folder / "manifest.toml"
        # An uninstall leaves the user's settings and loader state in the mod folder.
        if manifest.is_file():
            recognized = f'id = "{MOD}"' in manifest.read_text()
        else:
            recognized = not folder.exists() or all(
                p.name in {"config.toml", ".rsmm_state"} for p in folder.iterdir())
        if not recognized:
            raise ValueError(f"Unrecognized mod directory {folder}. Check the selected profile.")
    for manifest in (game / "mods").glob("*/manifest.toml"):
        if manifest.parent != runtime and not (profile / manifest.parent.name).is_dir():
            raise ValueError("Other active mods belong to a different profile. "
                             "Select the active RSMM profile and retry.")

    def run(*args):
        return command(cli, game, profile, *args)

    with tempfile.TemporaryDirectory(prefix="buddy-import-") as work:
        staging = Path(work)
        files = set(previous)
        if not remove:
            result = json.loads(command(cli, game, staging, "json", "install-local-mod",
                                        source / "RavenswatchOverlay.zip"))
            if not result.get("ok") or result.get("slug") != MOD:
                raise ValueError(result.get("error", "RSMM could not import Buddy."))
            mod = staging / MOD
            incoming = {p.name for p in mod.iterdir()}
            if not {"init.lua", "manifest.toml"} <= incoming:
                raise ValueError("Incomplete Buddy mod archive.")
            files.update(incoming)
        else:
            incoming = set()

        if any(Path(f).name != f or ":" in f or not (f.endswith(".lua") or f in
               {"manifest.toml", "config_schema.toml"}) for f in files):
            raise ValueError("Unexpected file in Buddy's mod list.")
        # Only the shipped scripts and manifests are ours. Preserve settings and runtime state.
        before = {}
        for folder in (library, runtime):
            for name in files:
                path = folder / name
                if path.is_symlink():
                    raise ValueError(f"Unexpected linked mod file {path}")
                before[path] = path.read_bytes() if path.exists() else None
        if backup:
            backup(before)
        try:
            if not remove:
                library.mkdir(exist_ok=True)
                for name in incoming:
                    shutil.copyfile(mod / name, library / name)
            for name in files - incoming:
                for folder in (library, runtime):
                    (folder / name).unlink(missing_ok=True)
            run("apply", "--game-dir", game)
            if remove:
                if (runtime / "init.lua").exists():
                    raise ValueError("RSMM still has Buddy enabled.")
                for folder in (library, runtime):
                    if folder.is_dir() and not any(folder.iterdir()):
                        folder.rmdir()
                return []
            for name in ("init.lua", "collector.lua"):
                if (runtime / name).read_bytes() != (mod / name).read_bytes():
                    raise ValueError("RSMM did not activate Buddy. Check the selected profile.")
            verify_loader(run, game)
            return sorted(incoming)
        except Exception:
            for path, content in before.items():
                if content is None:
                    path.unlink(missing_ok=True)
                else:
                    path.parent.mkdir(parents=True, exist_ok=True)
                    path.write_bytes(content)
            raise
