"""Exercise the unpacked SteamOS bundle without touching Steam, RSMM or game data."""
import json
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest

PACKAGE = Path(sys.argv.pop(1)).resolve()
sys.path.insert(0, str(PACKAGE))
import rsmm_setup
import steam_art


def shortcut(exe, name="Ravenswatch Buddy", appid=3500000001):
    return (b"\x00shortcuts\0\x000\0\x02appid\0" + struct.pack("<I", appid)
            + b"\x01AppName\0" + name.encode() + b"\0\x01Exe\0\""
            + str(exe).encode() + b"\"\0\x00tags\0\x08\x08\x08")


def script(file, body):
    file.write_text("#!/bin/sh\nset -eu\n" + body)
    file.chmod(0o755)


class Setup(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        home = self.home = Path(temp.name) / "Test Player"
        data = home / ".local/share"
        self.app = home / "Applications/ravenswatch-buddy"
        self.desktop = data / "applications/ravenswatch-buddy.desktop"
        self.config = data / "Steam/userdata/42/config"
        self.config.mkdir(parents=True)
        self.profile = data / "rsmm/mods/profiles/default"
        self.game = home / "SD Card/steamapps/common/Ravenswatch"
        (self.game / "DarkTalesResources/_Cooking").mkdir(parents=True)
        (self.game / "Ravenswatch.exe").touch()
        (data / "Steam/steamapps").mkdir()
        (data / "Steam/steamapps/libraryfolders.vdf").write_text(
            f'"path" "{home}/SD Card"\n')
        self.bin = home / "bin"
        self.bin.mkdir()
        self.env = dict(HOME=str(home), PATH=f"{self.bin}:{Path(sys.executable).parent}:/usr/bin:/bin",
                        RSMM_CLI=str(self.bin / "rsmm"), LC_ALL="C.UTF-8")
        script(self.bin / "rsmm", r'''
echo "$1" >> "$HOME/commands"
mod=$RSMM_MODS_DIR/RavenswatchOverlay
game=$RSMM_GAME_DIR
if [ -n "${RSMM_SRC:-}" ]; then
    export PYTHONPATH=$RSMM_SRC
    case "$1" in
      json) shift; exec python3 -B -m rsmm.cli.json_bridge "$@" ;;
      apply) shift; exec python3 -B -m rsmm.cli.apply_mods "$@" ;;
    esac
fi
case "$1" in
  json)
    test "$2" = install-local-mod
    python3 -m zipfile -e "$3" "$RSMM_MODS_DIR"
    echo '{"ok":true,"slug":"RavenswatchOverlay"}' ;;
  apply)
    test "$2" = --game-dir && test "$3" = "$game"
    if [ -f "$mod/manifest.toml" ]; then
        mkdir -p "$game/mods/RavenswatchOverlay"
        echo '["RSMM_ENABLE_HERO_CAPTURE"]' > "$game/rsmm_loader_flags.json"
        cp "$mod"/*.lua "$mod"/manifest.toml "$game/mods/RavenswatchOverlay/"
    fi ;;
  install-loader)
    test "$2" = "$game"
    mkdir -p "$game/rsmm/lib"
    touch "$game/winhttp.dll" "$game/rsmm/lib/rsmm.lua" "$game/asset_map.json" ;;
  doctor)
    if [ -e "$HOME/fail" ]; then echo '{"ok":false}'; else echo '{"ok":true}'; fi ;;
  *) exit 99 ;;
esac
''')

    def command(self, *args, script="install.sh", success=True):
        result = subprocess.run([PACKAGE / script, *args], env=self.env, cwd=self.home,
                                text=True, capture_output=True, timeout=20)
        self.assertEqual(result.returncode == 0, success, result.stdout + result.stderr)
        return result.stdout + result.stderr

    def test_setup_only_prepares_a_missing_cli_and_removal_stays_offline(self):
        helper = self.bin / "helper"
        script(helper, """
test "$1" = setup-runtime
test "$3" = --offline
mkdir "$2"
touch "$2/rsmm"
""")
        with rsmm_setup.runtime(None, helper, offline=True) as cli:
            self.assertTrue(cli.is_file())
        self.assertFalse(cli.parent.exists())
        with rsmm_setup.runtime(self.bin / "rsmm", self.bin / "absent") as cli:
            self.assertEqual(cli, self.bin / "rsmm")
        self.env["RSMM_CLI"] = str(self.bin / "missing")
        self.assertIn("RSMM_CLI", self.command("--overlay", success=False))
        self.assertFalse(self.app.exists())

    def test_graphical_setup_and_upgrade(self):
        script(self.bin / "kdialog", '''
case "$*" in
    *--checklist*) printf 'desktop\\nsteam\\nartwork\\n' ;;
    *--msgbox*) ;;
    *) exit 99 ;;
esac
''')
        vdf = self.config / "shortcuts.vdf"
        (self.home / "sample").write_bytes(shortcut(self.app / "viewer.sh"))
        script(self.bin / "steamos-add-to-steam", '''
test -f "$1"
echo request >> "$HOME/requests"
cp "$HOME/sample" "$HOME/.local/share/Steam/userdata/42/config/shortcuts.vdf"
''')
        self.command()
        cli = self.home / ".local/bin/ravenswatch-buddy"
        self.assertEqual(cli.readlink(), self.app / "ravenswatch-buddy")
        self.assertIn(str(self.app / "viewer.sh"), self.desktop.read_text())
        self.assertFalse((self.home / "commands").exists())
        self.assertTrue(os.access(self.app / "viewer.sh", os.X_OK))
        self.assertEqual(vdf.read_bytes(), (self.home / "sample").read_bytes())
        grid = self.config / "grid"
        self.assertEqual(sorted(p.name for p in grid.iterdir()),
                         ["3500000001.jpg", "3500000001_hero.jpg", "3500000001_icon.png",
                          "3500000001p.jpg"])
        custom = grid / "3500000001p.jpg"
        custom.write_bytes(b"custom")
        self.command("--desktop", "--steam", "--artwork")
        self.assertEqual((self.home / "requests").read_text(), "request\n")
        self.command("--yes", script="uninstall.sh")
        self.assertEqual(custom.read_bytes(), b"custom")
        self.assertEqual(list(grid.iterdir()), [custom])
        self.assertFalse(self.desktop.exists())
        self.assertTrue(vdf.exists())
        self.assertFalse(cli.is_symlink())

    def test_preserve_existing_command(self):
        cli = self.home / ".local/bin/ravenswatch-buddy"
        cli.parent.mkdir(parents=True)
        cli.write_text("custom")
        self.command("--desktop")
        self.command("--yes", script="uninstall.sh")
        self.assertEqual(cli.read_text(), "custom")

    def test_delayed_artwork(self):
        self.command("--desktop")
        (self.app / ".buddy-install.json").write_text(json.dumps({
            "desktop": True, "steam": str(self.config), "artwork": True}))
        (self.config / "shortcuts.vdf").write_bytes(shortcut(self.app / "viewer.sh"))
        self.command("--sync-artwork")
        self.assertTrue((self.config / "grid/3500000001_hero.jpg").exists())
        (self.config / "shortcuts.vdf").write_bytes(b"\x00shortcuts\0")
        with self.assertRaises(ValueError):
            steam_art.find_id(self.config, self.app, self.desktop)

    def test_overlay(self):
        if os.getenv("RSMM_SRC"):
            self.env["RSMM_SRC"] = str(Path(os.environ["RSMM_SRC"]).resolve())
        self.assertNotIn("RSMM_ALLOW_RAW_NATIVE", self.command("--overlay"))
        self.assertFalse(self.desktop.exists())
        self.assertEqual((self.home / "commands").read_text().splitlines(),
                         ["json", "apply", "install-loader", "doctor"])
        runtime = self.game / "mods/RavenswatchOverlay"
        profile = self.profile / "RavenswatchOverlay"
        (profile / "config.toml").write_text("keep_runs=20")
        (runtime / ".rsmm_state").write_text("old")
        (self.game / "_Save").mkdir()
        (self.game / "_Save/profile").write_bytes(b"profile")
        (self.home / ".local/state").mkdir()
        (self.home / ".local/state/history").touch()
        self.assertIn("RSMM_ALLOW_RAW_NATIVE=1", self.command("--desktop", "--overlay", "--native"))
        self.assertEqual((self.home / "commands").read_text().count("install-loader"), 1)
        self.assertEqual((runtime / ".rsmm_state").read_text(), "old")
        (self.app / "notes").touch()
        self.command("--yes", script="uninstall.sh")
        self.assertTrue((self.app / "notes").exists())
        self.assertTrue((self.home / ".local/state/history").exists())
        self.assertEqual((self.game / "_Save/profile").read_bytes(), b"profile")
        self.assertEqual((profile / "config.toml").read_text(), "keep_runs=20")
        self.assertFalse((runtime / "init.lua").exists())
        self.assertFalse((profile / "manifest.toml").exists())
        self.assertTrue((self.game / "winhttp.dll").exists())
        self.command("--overlay")
        self.assertTrue((runtime / "init.lua").is_file())
        self.assertEqual((profile / "config.toml").read_text(), "keep_runs=20")

    def test_failed_upgrade(self):
        self.command("--overlay")
        path = self.profile / "RavenswatchOverlay/init.lua"
        path.write_text("original")
        (self.home / "fail").touch()
        self.assertIn("Doctor", self.command("--overlay", success=False))
        self.assertEqual(path.read_text(), "original")

    def test_running_game(self):
        proc = self.home / "proc"
        (proc / "456").mkdir(parents=True)
        (proc / "456/comm").write_text("Main")
        (proc / "456/cmdline").write_bytes(b"proton\0D:\\game\\Ravenswatch.exe\0")
        self.assertTrue(rsmm_setup.game_open(proc))

    def test_incomplete_sdk_is_repaired_even_when_doctor_returns_ok(self):
        for name in ("winhttp.dll", "asset_map.json", "rsmm/lib/rsmm.lua"):
            path = self.game / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.touch()
        (self.game / "rsmm_loader_flags.json").write_text('["RSMM_ENABLE_HERO_CAPTURE"]')
        calls = []

        def run(*args):
            calls.append(args[0])
            if len(calls) == 1:
                return '{"ok":true,"sections":[{"results":[{"code":"loader.runtime-missing"}]}]}'
            return '{"ok":true}'

        rsmm_setup.verify_loader(run, self.game)
        self.assertEqual(calls, ["doctor", "install-loader", "doctor"])

    def test_different_profile_is_not_applied(self):
        other = self.game / "mods/OtherMod"
        other.mkdir(parents=True)
        (other / "manifest.toml").write_text("unchanged")
        self.assertIn("different profile", self.command("--overlay", success=False))
        self.assertFalse((self.home / "commands").exists())
        self.assertEqual((other / "manifest.toml").read_text(), "unchanged")


if __name__ == "__main__":
    unittest.main()
