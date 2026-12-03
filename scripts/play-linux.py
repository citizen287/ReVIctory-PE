#!/usr/bin/env python3
"""Launch the Windows layer through Proton with the 720p/30 FPS low-spec preset.

Uses a dedicated prefix and persistent shader caches. No SDK download or game
file modification is performed. --dry-run prints the exact command/environment.
"""

import argparse
import fcntl
import os
from pathlib import Path
import re
import shlex
import subprocess
import sys


REPO = Path(__file__).resolve().parents[1]


def windows_path(path):
    """Proton's default Z: mapping; paths stay single argv values, never shell code."""
    return "Z:" + str(Path(path).resolve()).replace("/", "\\")


def outside_source(path):
    path = Path(path).expanduser().resolve()
    if any((parent / ".victory-root").is_file() for parent in (path, *path.parents)):
        raise ValueError(f"keep runtime state outside the source tree: {path}")
    return path


def steam_roots():
    roots = [Path.home() / ".local/share/Steam", Path.home() / ".steam/steam"]
    for root in list(roots):
        try:
            text = (root / "steamapps/libraryfolders.vdf").read_text()
        except OSError:
            continue
        roots.extend(Path(p.replace("\\\\", "\\")) for p in re.findall(r'"path"\s+"([^"\n]+)"', text))
    return list(dict.fromkeys(p.resolve() for p in roots))


def find_proton(named, roots):
    if named:
        path = Path(named).expanduser().resolve()
        return path / "proton" if path.is_dir() else path
    for name in ["Proton - Experimental", "Proton Hotfix", "Proton 10.0"]:
        for root in roots:
            path = root / "steamapps/common" / name / "proton"
            if path.is_file():
                return path
    raise ValueError("Proton was not found; pass --proton /path/to/Proton (install it in Steam first)")


def find_dxc(named):
    if named:
        path = Path(named).expanduser().resolve()
        return path / "dxcompiler.dll" if path.is_dir() else path
    # The common bin contains the PC compiler. The Scarlett compiler is for
    # console output and is deliberately not selected. No SDK files are copied.
    sdk = REPO.parent / "Xbox-DEV-Microsoft-GDKX/Files"
    return next(iter(sorted(sdk.glob("*/Microsoft GDK/bin/dxcompiler.dll"))), None)


def cgroup_memory_groups(proc=Path("/proc/self/cgroup"), root=Path("/sys/fs/cgroup")):
    """Finite v2 constraints as (directory, smallest high/max), leaf first."""
    try:
        group = next(line[3:] for line in proc.read_text().splitlines() if line.startswith("0::"))
        relative = Path(group.lstrip("/"))
        if ".." in relative.parts:
            return []
        current = root / relative
        groups = []
        while True:
            limits = []
            for name in ("memory.high", "memory.max"):
                try:
                    value = (current / name).read_text().strip()
                    if value.isascii() and value.isdecimal() and 0 < int(value) <= 2**64 - 1:
                        limits.append(int(value))
                except OSError:
                    pass
            if limits:
                groups.append((current, min(limits)))
            if current == root:
                return groups
            current = current.parent
    except (OSError, StopIteration):
        return []


def cgroup_memory_limit(proc=Path("/proc/self/cgroup"), root=Path("/sys/fs/cgroup")):
    """Smallest finite v2 high/max, including enclosing groups; bytes or None."""
    return min((limit for _, limit in cgroup_memory_groups(proc, root)), default=None)


def launch_plan(args, inherited, proton, steam):
    state = outside_source(args.state_dir)
    exe = Path(args.victory).expanduser().resolve()
    game = Path(args.game).expanduser().resolve()
    env = dict(inherited)
    env.update({
        "STEAM_COMPAT_CLIENT_INSTALL_PATH": str(steam),
        "STEAM_COMPAT_DATA_PATH": str(state / "compatdata"),
        "VICTORY_HOME": windows_path(state / "home"),
        "VICTORY_CACHE_DIR": windows_path(state / "cache"),
        "VICTORY_DATA_DIR": windows_path(state / "saves"),
        "VKD3D_SHADER_CACHE_PATH": str(state / "vkd3d"),
        # Enforce the requested maximum at presentation too, including
        # loading/menu frames and any title-clock experiments via --set.
        "VKD3D_FRAME_RATE": "30",
        "__GL_SHADER_DISK_CACHE": "1",
        "__GL_SHADER_DISK_CACHE_PATH": str(state / "nvidia"),
        "__GL_SHADER_DISK_CACHE_SIZE": "4294967295",
    })
    groups = cgroup_memory_groups()
    limit = min((limit for _, limit in groups), default=None)
    if limit is not None and limit >= 1024**2:
        env.setdefault("VICTORY_HOST_RAM_MB", str(limit // 1024**2))
        # Wine reports whole-machine free RAM. These virtual files expose
        # the actual constrained groups, including charges from siblings.
        # Quote each Windows path for std::env::split_paths on the guest.
        env.setdefault("VICTORY_HOST_MEMORY_GROUPS", ";".join(
            '"' + windows_path(directory) + '"' for directory, _ in groups))
    if args.dxc:
        env["VICTORY_DXC"] = windows_path(args.dxc)
        validator = args.dxc.parent / "dxil.dll"
        if validator.is_file():
            env["VICTORY_DXIL"] = windows_path(validator)
    # The title's RT is translated compute, not DXR. Disabling DXR in
    # vkd3d alone cannot disable it; --ray-tracing configures the layer.
    # Honour existing vkd3d workarounds rather than replacing the user's list.
    config = [v for v in env.get("VKD3D_CONFIG", "").split(",") if v]
    if "no_descriptor_heap" not in config:
        config.append("no_descriptor_heap")
    env["VKD3D_CONFIG"] = ",".join(config)
    disabled = [v for v in env.get("VKD3D_DISABLE_EXTENSIONS", "").split(",") if v]
    if "VK_NV_raw_access_chains" not in disabled:
        disabled.append("VK_NV_raw_access_chains")
    env["VKD3D_DISABLE_EXTENSIONS"] = ",".join(disabled)
    env.setdefault("WINEDEBUG", "-all")
    env.setdefault("PROTON_LOG", "0")
    # Do not inherit another game's prefix.
    env.pop("WINEPREFIX", None)
    command = [str(proton), "waitforexitandrun", str(exe)]
    if args.check:
        command += ["shader-model", "--output", windows_path(state / "shader-model.txt")]
    else:
        command += ["play", windows_path(game), "--low-spec", "--ray-tracing", args.ray_tracing]
        if args.preload:
            command.append("--preload")
        for setting in args.settings:
            if not re.fullmatch(r"VICTORY_[A-Z0-9_]+=.*", setting):
                raise ValueError(f"expected --set VICTORY_NAME=value: {setting}")
            command += ["--set", setting]
    return command, env, state


def wait_for_prefix(proton, state, env):
    """Proton returns when the original exe exits, even if F1 started a child.

    Keep the prefix lock (and a supervising service) alive until that child
    exits too. Use only this Proton's server and this launcher's own prefix.
    """
    server = proton.parent / "files/bin/wineserver"
    if server.is_file():
        return subprocess.call([str(server), "-w"], env=env | {"WINEPREFIX": str(state / "compatdata/pfx")})
    return 0


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("game", nargs="?", default=REPO.parent / "game/game_scarlett_master.exe", type=Path)
    parser.add_argument("--victory", type=Path, default=REPO / "target/x86_64-pc-windows-msvc/release/victory.exe")
    parser.add_argument("--proton", default=os.environ.get("PROTONPATH"))
    parser.add_argument("--dxc", type=Path, help="PC dxcompiler.dll or its directory; detects the adjacent local GDK")
    parser.add_argument("--state-dir", type=Path, default=Path(os.environ.get("XDG_DATA_HOME", str(Path.home() / ".local/share"))) / "victory-linux")
    parser.add_argument("--ray-tracing", choices=["off", "on"], default="off")
    parser.add_argument("--set", dest="settings", action="append", default=[], metavar="VICTORY_NAME=VALUE")
    parser.add_argument("--preload", action="store_true", help="precompile shaders before starting (can take a long time)")
    parser.add_argument("--check", action="store_true", help="check the D3D12 shader model through Proton without loading the game")
    parser.add_argument("--dry-run", action="store_true", help="print the launch plan without writing or launching")
    args = parser.parse_args(argv)
    try:
        roots = steam_roots()
        proton = find_proton(args.proton, roots)
        args.dxc = find_dxc(args.dxc)
        command, env, state = launch_plan(args, os.environ, proton, roots[0])
        if args.dry_run:
            for key in sorted(env):
                if env.get(key) != os.environ.get(key):
                    print(f"{key}={shlex.quote(env[key])}")
            print(shlex.join(command))
            return 0
        if not proton.is_file():
            raise ValueError(f"no Proton launcher: {proton}")
        if not Path(args.victory).is_file():
            raise ValueError("victory.exe is missing; build it with scripts/build-linux.sh first, or pass --victory")
        if not args.check and not Path(args.game).is_file():
            raise ValueError(f"game executable not found: {args.game}")
        if args.dxc and not args.dxc.is_file():
            raise ValueError(f"no PC DXC compiler: {args.dxc}")
        if not args.check and not args.dxc and not (Path(args.victory).parent / "dxcompiler.dll").is_file() and not any(s.startswith("VICTORY_DXC=") for s in args.settings):
            raise ValueError("DXC is needed for Series S composition under Wine; pass --dxc /path/to/PC/dxcompiler.dll")
        for name in ["compatdata", "home", "cache", "saves", "vkd3d", "nvidia"]:
            outside_source(state / name).mkdir(parents=True, exist_ok=True)
        print("Proton:", proton.parent, flush=True)
        print("State and logs:", state, flush=True)
        if args.dxc:
            print("PC shader compiler:", args.dxc, flush=True)
        print("Checking D3D12" if args.check else "Low-spec preset: Series S 720p, 30 FPS cap, ray tracing " + args.ray_tracing + " (--set overrides apply)", flush=True)
        print("Command:", shlex.join(command), flush=True)
        # Run outside the source tree: driver caches and third-party logs may
        # otherwise land in the caller's working directory.
        with (state / "launcher.lock").open("a") as lock:
            try:
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError as error:
                raise ValueError("this state directory is already in use; close its game before starting another run or check") from error
            if args.check:
                (state / "shader-model.txt").unlink(missing_ok=True)
            result = subprocess.call(command, env=env, cwd=state)
            if not args.check:
                wait_for_prefix(proton, state, env)
            if args.check and result == 0:
                report = (state / "shader-model.txt").read_text()
                print(report, end="", flush=True)
                model = report.splitlines()[-1] if report.splitlines() else "none"
                if not re.fullmatch(r"\d+\.\d+", model) or tuple(map(int, model.split("."))) < (6, 6):
                    raise ValueError("the layer needs D3D12 shader model 6.6 or newer; check the Vulkan driver and Proton")
        return result
    except (OSError, ValueError) as error:
        print(f"error: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
