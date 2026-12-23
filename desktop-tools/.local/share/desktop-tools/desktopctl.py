#!/usr/bin/env python3
"""Portable desktop coordination. Configuration is read-only; choices are XDG state."""
from __future__ import annotations

import contextlib
import fcntl
import json
import math
import os
from pathlib import Path
import re
import select
import signal
import subprocess
import sys
import threading
import time

import desktop_process as processes
import bar_config
import bar_catalog

# Most keybinding commands never need these; functions import them on first use.
DEFERRED_MODULES = frozenset({"hashlib", "shlex", "shutil", "socket", "tempfile", "uuid"})


def __getattr__(name):
    """Keep deferred modules and the renderer identity available as module attributes."""
    if name in DEFERRED_MODULES:
        return __import__(name)
    if name == "THEME_RENDERER":
        return theme_renderer()
    raise AttributeError(f"module {__name__!r} has no attribute {name!r}")


def runtime_directory():
    if "XDG_RUNTIME_DIR" in os.environ:
        return Path(os.environ["XDG_RUNTIME_DIR"])
    import tempfile
    return Path(tempfile.gettempdir()) / f"desktop-{os.getuid()}"


HOME = Path.home()
CONFIG = Path(os.environ.get("XDG_CONFIG_HOME", HOME / ".config"))
DATA = Path(os.environ.get("XDG_DATA_HOME", HOME / ".local/share"))
STATE = Path(os.environ.get("XDG_STATE_HOME", HOME / ".local/state")) / "desktop"
RUNTIME = runtime_directory() / "desktop"
SYS_CLASS = Path("/sys/class")
THEME_FILES = ("clipboard.css", "swayosd.css", "mako.ini", "hyprland.conf", "hyprlock.conf",
               "btop.theme", "eza.yml")

STATE_VERSION = 1
_held_state_locks = threading.local()


def state_text(value):
    return isinstance(value, str) and bool(value.strip()) and not re.search(r"[\x00-\x1f\x7f-\x9f\ud800-\udfff]", value)


# Unversioned state is version 0. Version 1 adds schemaVersion without changing
# the flat format shared with background-grid. Unknown fields survive migration.
STATE_SCHEMA = {
    "theme": ("a lowercase theme name", lambda v: state_text(v) and re.fullmatch(r"[a-z0-9][a-z0-9_-]*", v)),
    "font": ("a nonempty font family without control characters", state_text),
    "wallpaper": ("a nonempty image path without control characters", state_text),
    "lockBackground": ("a nonempty image path without control characters", state_text),
    "terminalTheme": ("a boolean", lambda v: type(v) is bool),
    "desktopTheme": ("a boolean", lambda v: type(v) is bool),
    "aboutArt": ("a boolean", lambda v: type(v) is bool),
    "screensaver": ("naruto, tomoe-sharingan, matrix, or custom", lambda v: isinstance(v, str) and v in ("naruto", "tomoe-sharingan", "matrix", "custom")),
    "bar": ("a lowercase bar name", lambda v: state_text(v) and re.fullmatch(r"[a-z0-9][a-z0-9_-]*", v)),
}
STATE_MIGRATIONS = {0: lambda value: {**value, "schemaVersion": 1}}


class UnsupportedStateVersion(ValueError):
    pass


def check_json_depth(value):
    pending = [(value, 0)]
    while pending:
        item, depth = pending.pop()
        if depth > 64:
            raise ValueError("JSON nesting exceeds the maximum depth of 64")
        children = item.values() if isinstance(item, dict) else item if isinstance(item, list) else ()
        pending.extend((child, depth + 1) for child in children if isinstance(child, (dict, list)))


def decode_json(raw: bytes, path: Path):
    def unique_object(pairs):
        value = {}
        for key, item in pairs:
            if key in value:
                raise ValueError("duplicate object key")
            value[key] = item
        return value

    def reject_constant(_):
        raise ValueError("non-finite numbers are not valid JSON")

    def finite_float(text):
        value = float(text)
        if not math.isfinite(value):
            reject_constant(text)
        return value

    try:
        value = json.loads(raw.decode("utf-8"), object_pairs_hook=unique_object,
                           parse_constant=reject_constant, parse_float=finite_float)
        check_json_depth(value)
        return value
    except UnicodeDecodeError as error:
        raise ValueError(f"{path}: invalid UTF-8 at byte {error.start}") from None
    except json.JSONDecodeError as error:
        raise ValueError(f"{path}: invalid JSON at line {error.lineno}, column {error.colno}: {error.msg}") from None
    except RecursionError:
        raise ValueError(f"{path}: JSON nesting is too deep") from None
    except ValueError as error:
        raise ValueError(f"{path}: invalid JSON: {error}") from None


def read_json(path: Path, default=None):
    try:
        raw = path.read_bytes()
    except FileNotFoundError:
        return {} if default is None else default
    value = decode_json(raw, path)
    if not isinstance(value, dict):
        raise ValueError(f"{path}: expected a JSON object")
    return value


def atomic_write(path: Path, content: str | bytes, mode=0o600):
    raw = content.encode() if isinstance(content, str) else content
    path.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
    if path.is_file() and not path.is_symlink() and path.read_bytes() == raw:
        return
    if path.is_symlink():
        raise ValueError(f"Refusing to overwrite a link: {path}")
    import tempfile
    descriptor, name = tempfile.mkstemp(prefix=f".{path.name}.", dir=path.parent)
    try:
        with os.fdopen(descriptor, "wb") as stream:
            stream.write(raw)
            stream.flush()
            os.fsync(stream.fileno())
        os.chmod(name, mode)
        os.replace(name, path)
    finally:
        with contextlib.suppress(FileNotFoundError):
            os.unlink(name)


def atomic_link(path: Path, target: Path):
    path.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
    if path.exists() and not path.is_symlink():
        raise ValueError(f"Refusing to replace a file with a link: {path}")
    import tempfile
    with tempfile.TemporaryDirectory(prefix=f".{path.name}.", dir=path.parent) as directory:
        link = Path(directory) / "link"
        link.symlink_to(target)
        os.replace(link, path)


@contextlib.contextmanager
def state_lock(name="state", *, wait=True):
    # Reads can migrate/recover state, including while a command already holds
    # this lock. Reuse locks in the same thread; other threads/processes flock.
    path = STATE / f"{name}.lock"
    held = getattr(_held_state_locks, "paths", None)
    if held is None:
        held = _held_state_locks.paths = set()
    if wait and path in held:
        yield True
        return
    STATE.mkdir(parents=True, exist_ok=True, mode=0o700)
    with path.open("a") as stream:
        try:
            fcntl.flock(stream, fcntl.LOCK_EX | (0 if wait else fcntl.LOCK_NB))
        except BlockingIOError:
            yield False
            return
        held.add(path)
        try:
            yield True
        finally:
            held.remove(path)


def settings():
    return read_json(CONFIG / "desktop/settings.json")


def normalize_state(value):
    """Return migrated state and diagnostics, dropping only invalid choices."""
    issues = []
    if not isinstance(value, dict):
        value = {}
        issues.append("$: expected a JSON object")
    value = dict(value)
    version = value.get("schemaVersion", 0)
    if type(version) is int and version > STATE_VERSION:
        raise UnsupportedStateVersion(
            f"$.schemaVersion: version {version} is newer than supported version {STATE_VERSION}; "
            "use an updated desktopctl or restore a compatible state file; state was left unchanged")
    if type(version) is not int or version < 0:
        issues.append("$.schemaVersion: expected a nonnegative integer")
        value.pop("schemaVersion", None)
        version = 0
    for key, (description, valid) in STATE_SCHEMA.items():
        if key in value and not valid(value[key]):
            issues.append(f"$.{key}: expected {description}")
            del value[key]
    if "wallpapers" in value:
        wallpapers = value["wallpapers"]
        if not isinstance(wallpapers, dict):
            issues.append("$.wallpapers: expected an object mapping outputs to image paths")
            del value["wallpapers"]
        else:
            value["wallpapers"] = {}
            for output, image in wallpapers.items():
                if not state_text(output) or not state_text(image):
                    # Do not log paths or untrusted output names from private state.
                    issues.append("$.wallpapers: each output and image path must be nonempty text without control characters")
                else:
                    value["wallpapers"][output] = image
    while version < STATE_VERSION:
        value = STATE_MIGRATIONS[version](value)
        version = value["schemaVersion"]
    return value, issues


def write_state(value):
    atomic_write(STATE / "state.json", json.dumps(value, indent=2, allow_nan=False) + "\n")


def load_state():
    """Load under state_lock; preserve invalid bytes before replacing state."""
    path = STATE / "state.json"
    if path.is_symlink():
        raise ValueError(f"Refusing to read or replace linked desktop state: {path}")
    try:
        raw = path.read_bytes()
    except FileNotFoundError:
        return {"schemaVersion": STATE_VERSION}
    try:
        original = decode_json(raw, path)
    except ValueError as error:
        value, issues = {"schemaVersion": STATE_VERSION}, [str(error)]
    else:
        try:
            value, issues = normalize_state(original)
        except UnsupportedStateVersion as error:
            raise UnsupportedStateVersion(f"{path}: {error}") from None
        if not issues:
            if value != original:
                write_state(value)
            return value
    backup = None
    import tempfile
    try:
        descriptor, name = tempfile.mkstemp(prefix="state.json.invalid-", suffix=".json", dir=STATE)
        backup = Path(name)
        with os.fdopen(descriptor, "wb") as stream:
            stream.write(raw)
            stream.flush()
            os.fsync(stream.fileno())
        write_state(value)
    except OSError as error:
        retained = f"; recovery copy: {backup}" if backup else ""
        raise OSError(f"{path}: state recovery failed: {error}{retained}") from error
    print(f"desktopctl: {path}: recovered invalid state ({'; '.join(dict.fromkeys(issues))}); "
          f"original saved to {backup}; valid choices retained, invalid choices use defaults", file=sys.stderr)
    return value


def state():
    with state_lock():
        return load_state()


def save_state(value):
    value, issues = normalize_state(value)
    if issues:
        raise ValueError("Refusing to save invalid desktop state: " + "; ".join(dict.fromkeys(issues)))
    # Validate serialization before touching existing state, including unknown
    # extension fields passed by callers rather than read from JSON.
    check_json_depth(value)
    content = json.dumps(value, indent=2, allow_nan=False) + "\n"
    with state_lock():
        load_state()  # Recover corruption and refuse newer schemas before writing.
        atomic_write(STATE / "state.json", content)


def expand(value):
    return Path(os.path.expandvars(os.path.expanduser(str(value))))


def run(argv, *, check=True, capture=False, **kwargs):
    return processes.run(argv, log_directory=STATE / "processes", check=check,
                         capture=capture, **kwargs)


def background(argv, **kwargs):
    return processes.background(argv, log_directory=STATE / "processes", **kwargs)


def managed(argv, **kwargs):
    return processes.ManagedProcess(argv, log_directory=STATE / "processes", **kwargs)


def hyprland(request):
    """Answer a read-only JSON query from Hyprland's request socket without spawning hyprctl."""
    signature = os.environ.get("HYPRLAND_INSTANCE_SIGNATURE")
    if not signature:
        raise ValueError("Hyprland queries require a Hyprland session")
    runtime = Path(os.environ.get("XDG_RUNTIME_DIR", f"/run/user/{os.getuid()}"))
    import socket
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as connection:
        connection.settimeout(processes.TIMEOUTS["control"])
        connection.connect(str(runtime / "hypr" / signature / ".socket.sock"))
        connection.sendall(b"j/" + request.encode())
        reply = b"".join(iter(lambda: connection.recv(65536), b""))
    return json.loads(reply)


def child_processes(pid):
    """Return the direct children of pid in ascending order, like `pgrep -P pid`."""
    try:
        return sorted({int(child) for task in Path(f"/proc/{pid}/task").iterdir()
                       for child in (task / "children").read_text().split()})
    except FileNotFoundError:
        if not Path(f"/proc/{pid}").exists():
            return []
    # Kernels without CONFIG_PROC_CHILDREN: compare every process's parent.
    children = []
    for entry in os.scandir("/proc"):
        if entry.name.isdigit():
            with contextlib.suppress(OSError, IndexError, ValueError):
                if int(Path(entry.path, "stat").read_text().rsplit(") ", 1)[1].split()[1]) == pid:
                    children.append(int(entry.name))
    return sorted(children)


def executable(name):
    variable = "DESKTOP_" + re.sub(r"[^A-Z0-9]", "_", name.upper()) + "_BIN"
    selected = os.environ.get(variable) or read_json(CONFIG / "desktop/paths.json").get(name)
    if selected:
        if not Path(selected).exists():
            raise ValueError(f"Declared {name} path is missing: {selected}")
        return selected
    for directory in os.get_exec_path():
        candidate = Path(directory) / name
        if candidate.is_file() and os.access(candidate, os.X_OK):
            # Skip our portable launch adapters when resolving their native binary.
            with candidate.open("rb") as stream:
                first = stream.read(512)
            if b"desktopctl run " not in first:
                return str(candidate)
    raise ValueError(f"{name} is unavailable; install it or declare desktop/paths.json")


def theme_directories():
    return [expand(x) for x in settings().get("themeDirectories", [str(CONFIG / "desktop/themes")])] + [DATA / "desktop/themes"]


def theme_path(name):
    if not re.fullmatch(r"[a-z0-9][a-z0-9_-]*", name):
        raise ValueError("Theme names use lowercase letters, digits, underscores, and hyphens")
    for directory in theme_directories():
        candidate = directory / name
        if candidate.is_dir():
            return candidate
    raise ValueError(f"Unknown theme: {name}")


def selected_theme():
    return state().get("theme", settings().get("defaultTheme", "tokyoled"))


def theme_backgrounds(name):
    directories = (theme_path(name) / "backgrounds", DATA / "wallpapers" / name)
    backgrounds = sorted({p.resolve() for directory in directories for p in directory.rglob("*")
                          if p.is_file() and p.suffix.lower() in {".png", ".jpg", ".jpeg", ".webp", ".avif"}})
    defaults = settings()
    if name == defaults.get("defaultTheme", "tokyoled") and defaults.get("defaultWallpaper"):
        preferred = expand(defaults["defaultWallpaper"]).resolve()
        if preferred in backgrounds:
            backgrounds.remove(preferred)
            backgrounds.insert(0, preferred)
    return backgrounds


def selected_font():
    return state().get("font", settings().get("defaultFont", "JetBrainsMono Nerd Font"))


DEFAULT_BAR = bar_config.DEFAULT_BAR


def bar_names():
    return bar_config.names()


def selected_bar():
    return bar_config.selected(state())


def write_bar_theme(value, palette=None, light=None):
    bar_config.visibility_marker(STATE)
    if palette is None:
        source = theme_path(value.get("theme", settings().get("defaultTheme", "tokyoled")))
        palette = colors(source)
        light = (source / "light.mode").exists()
    data = bar_config.theme_data(value, settings(), palette, light, read_json(CONFIG / "desktop/bar-outputs.json"))
    target = RUNTIME / "bar-theme.json"
    content = json.dumps(data) + "\n"
    if not target.is_file() or target.read_text() != content:
        atomic_write(target, content)


def signal_application(name, signum):
    # Linux limits process names to 15 bytes; Nix runs .<name>-wrapped.
    pattern = "|".join(re.escape(value[:15]) for value in (name, f".{name}-wrapped"))
    run(["pkill", "-" + signum, "-u", str(os.getuid()), "-x", pattern], check=False)


def bar(args):
    if bar_catalog.handle(args, preferences=state(), config=CONFIG, data=DATA,
                          cache=Path(os.environ.get("XDG_CACHE_HOME", HOME / ".cache")),
                          theme_directories=theme_directories, theme_path=theme_path,
                          theme_backgrounds=theme_backgrounds, selected_theme=selected_theme):
        return
    if args[:1] == ["panel"] and len(args) == 2:
        if not bar_config.open_panel(RUNTIME, args[1], state(), force=True):
            raise ValueError("The native bar is not running")
        return
    action = args[0] if args else "current"
    names = bar_names()
    if action == "current":
        print(selected_bar())
        return
    if action == "list":
        print("\n".join(names))
        return
    if action == "next":
        args = ["set", names[(names.index(selected_bar()) + 1) % len(names)]]
    elif action != "set" or len(args) != 2 or args[1] not in names:
        raise ValueError("bar: list, current, next, or set " + ", ".join(names))
    with state_lock():
        value = state(); value["bar"] = args[1]
        write_bar_theme(value)
        save_state(value)
    if bar_config.visibility_marker(STATE).exists():
        return
    run(["systemctl", "--user", "kill", "--kill-whom=main", "--signal=SIGUSR2", "desktop-bar.service"], check=False)


def font(args):
    action = args[0] if args else "current"
    if action == "current":
        print(selected_font())
        return
    families = sorted(set(run(["fc-list", ":spacing=mono", "--format", "%{family[0]}\n"], capture=True).stdout.splitlines()))
    if action == "list":
        print("\n".join(families))
        return
    if action != "set" or len(args) not in (2, 3) or args[1] not in families or (len(args) == 3 and args[2] != "--no-reload"):
        raise ValueError("font: list, current, or set an installed monospace font")
    with state_lock():
        value = state(); value["font"] = args[1]
        _prepare_theme(value)
        save_state(value)
    if "--no-reload" not in args:
        run(["gsettings", "set", "org.gnome.desktop.interface", "monospace-font-name", args[1] + " 11"], check=False)
        run(["makoctl", "reload"], check=False)
        signal_application("ghostty", "USR2")
        signal_application("kitty", "USR1")
        restart("theme")


def prepare_terminal_theme(target, c, follow_theme, family):
    from xml.sax.saxutils import escape as xml_escape
    quoted = json.dumps(family)
    ghostty = f"font-family = \"\"\nfont-family = {quoted}\n"
    if follow_theme:
        ghostty += "theme =\n" + "\n".join(f"{key} = {c[key]}" for key in ("background", "foreground")) + f"\ncursor-color = {c['cursor']}\n"
        ghostty += "\n".join(f"palette = {i}={c[f'color{i}']}" for i in range(16)) + "\n"
        ghostty += f"selection-background = {c.get('selection_background', c['accent'])}\nselection-foreground = {c.get('selection_foreground', c['background'])}\n"
    atomic_write(target / "ghostty.conf", ghostty)
    kitty = "\n".join(f"{key} {c[key]}" for key in ("background", "foreground", "cursor")) + "\n"
    kitty += "\n".join(f"color{i} {c[f'color{i}']}" for i in range(16)) + f"\nfont_family {family}\n"
    atomic_write(target / "kitty.conf", kitty)
    alacritty = f"[font]\nnormal = {{ family = {quoted}, style = 'Regular' }}\nbold = {{ family = {quoted}, style = 'Bold' }}\nitalic = {{ family = {quoted}, style = 'Italic' }}\n"
    alacritty += f"[colors.primary]\nbackground = '{c['background']}'\nforeground = '{c['foreground']}'\n[colors.cursor]\ncursor = '{c['cursor']}'\ntext = '{c['background']}'\n"
    names = ["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white"]
    for offset, section in [(0, "normal"), (8, "bright")]:
        alacritty += f"[colors.{section}]\n" + "\n".join(f"{name} = '{c[f'color{i + offset}']}'" for i, name in enumerate(names)) + "\n"
    atomic_write(target / "alacritty.toml", alacritty)
    atomic_write(target / "fontconfig.conf", '<?xml version="1.0"?>\n<fontconfig><match target="pattern"><test name="family"><string>monospace</string></test><edit name="family" mode="assign" binding="strong"><string>' + xml_escape(family) + '</string></edit></match></fontconfig>\n')


def colors(path):
    return _theme_colors((path / "colors.toml").read_text(), path.name)


def _theme_colors(content, name):
    import tomllib
    palette = tomllib.loads(content)
    for key in ("accent", "foreground", "background", *[f"color{i}" for i in range(16)]):
        if not re.fullmatch(r"#[0-9a-fA-F]{6}", palette.get(key, "")):
            raise ValueError(f"Invalid or missing color {key} in {name}")
    palette.setdefault("cursor", palette["accent"])
    return palette


def hyprlock_palette(c):
    return "\n".join(f"${k} = rgba({v[1:]}ff)" for k, v in {
        "color": c["background"], "inner_color": c["background"], "outer_color": c["foreground"],
        "font_color": c["foreground"], "check_color": c["accent"],
    }.items()) + "\n"


def prepare_theme(name=None, *, follow_terminal=None):
    # Every launch path uses this lock; state-changing callers already holding
    # it use the private helper with their pending preference snapshot.
    with state_lock():
        return _prepare_theme(state(), name, follow_terminal=follow_terminal)


def theme_renderer():
    """Identify this renderer's source, so a code change invalidates cached themes."""
    if "THEME_RENDERER" not in globals():
        import hashlib
        globals()["THEME_RENDERER"] = hashlib.sha256(Path(__file__).read_bytes()).hexdigest()
    return globals()["THEME_RENDERER"]


def _prepare_theme(value, name=None, *, follow_terminal=None):
    import hashlib
    import tempfile
    import uuid
    defaults = settings()
    name = name or value.get("theme", defaults.get("defaultTheme", "tokyoled"))
    source = theme_path(name)
    inputs = {
        "renderer": theme_renderer(),
        "name": name,
        "font": value.get("font", defaults.get("defaultFont", "JetBrainsMono Nerd Font")),
        "terminalTheme": value.get("terminalTheme", False) if follow_terminal is None else follow_terminal,
        "light": (source / "light.mode").exists(),
        "files": {filename: (source / filename).read_text() if (source / filename).is_file() else None
                  for filename in THEME_FILES},
        "colors": (source / "colors.toml").read_text(),
    }
    c = _theme_colors(inputs["colors"], name)
    key = hashlib.sha256(json.dumps(inputs, sort_keys=True).encode()).hexdigest()
    target = STATE / "theme"
    generation = target.resolve()
    if not target.is_symlink() or not _cached_theme(generation, key):
        generations = STATE / "theme-generations"
        generations.mkdir(parents=True, exist_ok=True, mode=0o700)
        with tempfile.TemporaryDirectory(prefix=".staging-", dir=generations) as directory:
            staged = Path(directory) / "theme"
            staged.mkdir(mode=0o700)
            _render_theme(staged, inputs, c)
            paths = sorted(staged.rglob("*"))
            files = {str(path.relative_to(staged)): hashlib.sha256(path.read_bytes()).hexdigest()
                     for path in paths if path.is_file()}
            directories = [str(path.relative_to(staged)) for path in paths if path.is_dir()]
            atomic_write(staged / ".generation.json", json.dumps({"key": key, "files": files,
                                                                  "directories": directories}) + "\n")
            # Keep completed generations so readers can pin a resolved path
            # while another process publishes the next theme.
            generation = generations / (key + "-" + uuid.uuid4().hex)
            staged.rename(generation)
    # These fixed aliases all traverse the one publication pointer. They are
    # also repaired on cache hits after XDG_RUNTIME_DIR has been recreated.
    _theme_aliases(target)
    _publish_theme_link(target, generation)
    config_dirs = os.environ.get("XDG_CONFIG_DIRS", "/etc/xdg").split(":")
    os.environ["XDG_CONFIG_DIRS"] = ":".join([str(RUNTIME), *[p for p in config_dirs if p != str(RUNTIME)]])
    write_bar_theme(value, c, inputs["light"])
    return source, c, inputs["light"]


def _cached_theme(generation, key):
    import hashlib
    try:
        manifest = read_json(generation / ".generation.json")
        return (manifest.get("key") == key
                and isinstance(manifest.get("directories"), list)
                and isinstance(manifest.get("files"), dict) and bool(manifest["files"])
                and all((generation / path).is_dir() and not (generation / path).is_symlink()
                        for path in manifest["directories"])
                and all(not (generation / path).is_symlink()
                        and hashlib.sha256((generation / path).read_bytes()).hexdigest() == digest
                        for path, digest in manifest["files"].items()))
    except (OSError, ValueError, AttributeError, TypeError):
        return False


def mix_colors(base, overlay, amount):
    channels = (round(int(base[i:i + 2], 16) * (1 - amount) + int(overlay[i:i + 2], 16) * amount)
                for i in (1, 3, 5))
    return "#" + "".join(f"{channel:02x}" for channel in channels)


def lazygit_theme(c, terminal_theme):
    # Lazygit refuses to start when a listed config file is missing, so a
    # terminal with its own palette still gets this file, just without colors.
    if not terminal_theme:
        return "# The terminal keeps its own palette, so config.yml's ANSI colors apply.\n"
    # ANSI black and bright black sit almost on some backgrounds, which made
    # inactive panel titles unreadable. Blend from the palette instead.
    return (
        "gui:\n  theme:\n"
        f"    activeBorderColor: ['{c['accent']}', bold]\n"
        f"    inactiveBorderColor: ['{mix_colors(c['background'], c['foreground'], 0.55)}']\n"
        f"    selectedLineBgColor: ['{mix_colors(c['background'], c['accent'], 0.25)}']\n"
    )


def _publish_theme_link(path, target):
    if path.is_symlink() and path.readlink() == target:
        return
    path.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
    import tempfile
    with tempfile.TemporaryDirectory(prefix=f".{path.name}.", dir=path.parent) as directory:
        pending = Path(directory) / "link"
        pending.symlink_to(target)
        if path.is_dir() and not path.is_symlink():
            # Linux rename exchange migrates the old nonempty generated
            # directory without ever making its public path disappear.
            import ctypes
            libc = ctypes.CDLL(None, use_errno=True)
            exchange = libc.renameat2
            exchange.argtypes = (ctypes.c_int, ctypes.c_char_p, ctypes.c_int, ctypes.c_char_p, ctypes.c_uint)
            exchange.restype = ctypes.c_int
            if exchange(-100, os.fsencode(pending), -100, os.fsencode(path), 2):
                error = ctypes.get_errno()
                raise OSError(error, os.strerror(error), path)
        else:
            os.replace(pending, path)


def _theme_aliases(target):
    alias = STATE / "fontconfig.conf"
    destination = target / "fontconfig.conf"
    # Keep the previous font readable until the generation pointer switches.
    if target.is_dir() and not target.is_symlink() and alias.exists() and not alias.is_symlink():
        atomic_write(destination, alias.read_bytes())
    _publish_theme_link(alias, destination)


def _render_theme(target, inputs, c):
    family = inputs["font"]
    css = {
        "base": c["background"], "text": c["foreground"], "border": c["accent"],
        "selected-text": c["accent"], "background-color": c["background"],
        "border-color": c["accent"], "label": c["foreground"], "image": c["foreground"],
        "progress": c["accent"], "foreground": c["foreground"], "background": c["background"],
    }
    css_text = "\n".join(f"@define-color {k} {v};" for k, v in css.items()) + "\n"
    templates = {
        "clipboard.css": css_text,
        "swayosd.css": css_text,
        "mako.ini": f"background-color={c['background']}\ntext-color={c['foreground']}\nborder-color={c['accent']}\nborder-size=2\nfont=JetBrainsMono Nerd Font 11\n",
        "hyprland.conf": "general {\n    col.active_border = rgba(" + c['accent'][1:] + "ee)\n    col.inactive_border = rgba(" + c['color8'][1:] + "aa)\n}\n",
        "hyprlock.conf": hyprlock_palette(c),
    }
    for filename, fallback in templates.items():
        original = inputs["files"][filename]
        content = original if original is not None else fallback
        if filename == "mako.ini":
            content = re.sub(r"(?m)^font=.*$", lambda _: "font=" + family + " 11", content)
        atomic_write(target / filename, content)
    prepare_terminal_theme(target, c, inputs["terminalTheme"], family)
    atomic_write(target / "lazygit.yml", lazygit_theme(c, inputs["terminalTheme"]))
    atomic_write(target / "colors.toml", inputs["colors"])
    fallback = "\n".join(f'theme[{key}]="{value}"' for key, value in {
        "main_bg": c["background"], "main_fg": c["foreground"], "title": c["foreground"],
        "hi_fg": c["accent"], "selected_bg": c["accent"], "selected_fg": c["background"],
    }.items()) + "\n"
    btop = inputs["files"]["btop.theme"]
    atomic_write(target / "current.theme", btop if btop is not None else fallback)
    eza = inputs["files"]["eza.yml"]
    if eza is not None:
        atomic_write(target / "theme.yml", eza)
    if inputs["light"]:
        atomic_write(target / "light.mode", "")
    atomic_write(target / "name", inputs["name"] + "\n")


def notify(title, body=""):
    import shutil
    if shutil.which("notify-send"):
        run(["notify-send", title, body], check=False)


def restart(group):
    groups = {
        "launcher": ["desktop-search", "desktop-bar"],
        "bar": ["desktop-bar"],
        "theme": ["desktop-swayosd", "desktop-bar"],
    }
    if group not in groups:
        raise ValueError(f"Unknown service group: {group}")
    return run(["systemctl", "--user", "try-reload-or-restart" if group == "theme" else "try-restart", *[x + ".service" for x in groups[group]]], check=False).returncode


def theme(args):
    action = args[0] if args else "current"
    if action == "list":
        print("\n".join(sorted({p.name for d in theme_directories() if d.is_dir() for p in d.iterdir() if p.is_dir()})))
    elif action == "current":
        print(selected_theme())
    elif action in ("init", "set"):
        with state_lock():
            name = args[1] if action == "set" and len(args) > 1 else selected_theme()
            value = state(); value["theme"] = name
            if action == "set":
                value["terminalTheme"] = True
                value["desktopTheme"] = True
            source, _, light = _prepare_theme(value)
            save_state(value)
        if action == "set" and "--no-reload" not in args:
            apply_appearance(source, light)
            run(["hyprctl", "reload"], check=False)
            run(["makoctl", "reload"], check=False)
            signal_application("ghostty", "USR2")
            signal_application("kitty", "USR1")
            signal_application("nvim", "USR1")
            restart("theme")
            # Keep a wallpaper the user picked from this theme; otherwise use the theme's first one.
            backgrounds = theme_backgrounds(name)
            if backgrounds:
                current = expand(default_wallpaper(state())).resolve()
                wallpaper(["set", str(current if current in backgrounds else backgrounds[0])])
    elif action == "generate":
        image_args = [x for x in args[1:] if not x.startswith("--")]
        if not image_args:
            chosen = run(["zenity", "--file-selection", "--title=Choose a wallpaper for the new palette"], check=False, capture=True)
            if chosen.returncode or not chosen.stdout.strip():
                return
            image_args = [chosen.stdout.strip()]
        if len(image_args) != 1:
            raise ValueError("usage: desktopctl theme generate [IMAGE] [--light] [--no-reload]")
        image = expand(image_args[0]).resolve()
        if not image.is_file():
            raise ValueError(f"Missing image: {image}")
        mode = "light" if "--light" in args else "dark"
        config = RUNTIME / "matugen.toml"
        atomic_write(config, "[config]\n[templates]\n")
        result = run(["matugen", "image", image, "--dry-run", "--json", "hex", "--config", config,
                      "--source-color-index", "0", "--mode", mode], capture=True)
        roles = json.loads(result.stdout)["colors"]
        def role(name):
            value = roles[name][mode]["color"]
            if not re.fullmatch(r"#[0-9a-fA-F]{6}", value):
                raise ValueError("Matugen returned an invalid color")
            return value
        stem = re.sub(r"[^a-z0-9]+", "-", image.stem.lower()).strip("-")[:32] or "wallpaper"
        import hashlib
        name = f"generated-{stem}-{hashlib.sha256(image.read_bytes()).hexdigest()[:8]}-{mode}"
        directory = DATA / "desktop/themes" / name
        palette = {"background": role("background"), "foreground": role("on_surface"), "accent": role("primary"), "cursor": role("primary")}
        ansi = ["surface_container_lowest", "error", "tertiary", "secondary", "primary", "tertiary", "inverse_primary", "on_surface_variant",
                "surface_bright", "error", "tertiary", "secondary", "primary", "tertiary", "inverse_primary", "on_surface"]
        palette.update({f"color{i}": role(key) for i, key in enumerate(ansi)})
        atomic_write(directory / "colors.toml", "\n".join(f'{key} = "{value}"' for key, value in palette.items()) + "\n")
        if mode == "light":
            atomic_write(directory / "light.mode", "")
        theme(["set", name, *(["--no-reload"] if "--no-reload" in args else [])])
        if "--no-reload" not in args:
            wallpaper(["set", str(image)])
        print(name)
    else:
        raise ValueError("theme: list, current, init, set NAME [--no-reload], or generate IMAGE")


def apply_appearance(source, light):
    values = dict([
        ("color-scheme", "prefer-light" if light else "prefer-dark"),
        ("gtk-theme", "Adwaita" if light else "Adwaita-dark"),
        ("icon-theme", (source / "icons.theme").read_text().strip() if (source / "icons.theme").exists() else "Yaru-magenta"),
    ])
    values.update(read_json(CONFIG / "desktop/interface.json"))
    if state().get("font"):
        values["monospace-font-name"] = selected_font() + " 11"
    for key, value in values.items():
        run(["gsettings", "set", "org.gnome.desktop.interface", key, value], check=False)


def apply_wallpaper(command, image, output, duration):
    command = list(command)
    # awww reports the canonical path, so a symlinked library image shows its target.
    displayed = tuple(f"currently displaying: image: {path}" for path in {str(image), os.path.realpath(image)})
    for attempt in range(2):
        if attempt:
            # A compositor reload can resize an output after awww accepted the image.
            command[command.index("--transition-type") + 1] = "none"
        run([*command, image])
        settling = 1 if command[command.index("--transition-type") + 1] == "none" else max(1, float(duration) + .5)
        deadline = time.monotonic() + settling + 2
        confirmed_since = None
        while True:
            result = run(["awww", "query"], check=False, capture=True)
            outputs = [line for line in result.stdout.splitlines()
                       if not output or re.search(r"(?:^|: )" + re.escape(output) + r": ", line)]
            now = time.monotonic()
            if not result.returncode and outputs and all(
                    line.endswith(displayed) for line in outputs):
                if confirmed_since is None:
                    confirmed_since = now
                # Output reconfiguration can launch a delayed cache restore after acceptance.
                if now - confirmed_since >= settling:
                    return
            else:
                confirmed_since = None
            if now >= deadline:
                break
            time.sleep(.05)
    raise ValueError(f"The wallpaper renderer did not display: {image}")


def default_wallpaper(value, *, fallback=None):
    # Older per-output selections also overwrote the top-level wallpaper.
    saved = value.get("wallpapers", {}).get("*") or value.get("wallpaper")
    if saved:
        return saved
    background = STATE / "background"
    if background.is_symlink():
        return str(background.resolve())
    return settings().get("defaultWallpaper", "") if fallback is None else fallback


def wallpaper(args):
    action = args[0] if args else "current"
    if action == "current":
        print(default_wallpaper(state()))
        return
    if action == "grid":
        if bar_config.open_panel(RUNTIME, "wallpapers", state()):
            return
        os.execvp("background-grid", ["background-grid"])
    # Share background-grid's lock order. Release state.lock during rendering.
    with state_lock("wallpaper"):
        update_wallpaper(action, args, state())


def update_wallpaper(action, args, value):
    overrides = {}
    if action == "next":
        choices = sorted(p for d in settings().get("wallpaperDirectories", [str(DATA / "wallpapers")])
                         for p in expand(d).rglob("*") if p.is_file() and p.suffix.lower() in {".png", ".jpg", ".jpeg", ".webp", ".avif"})
        if not choices:
            raise ValueError("No wallpapers found")
        current = expand(default_wallpaper(value)).resolve()
        index = next((i for i, choice in enumerate(choices) if choice.resolve() == current), -1)
        image = choices[(index + 1) % len(choices)]
    elif action == "restore":
        image = expand(default_wallpaper(value))
        for name, path in value.get("wallpapers", {}).items():
            saved = expand(path)
            if name != "*" and saved.is_file():
                overrides[name] = saved
    elif action == "set" and len(args) >= 2:
        image = expand(args[1]).resolve()
    else:
        raise ValueError("wallpaper: current, grid, next, restore, or set IMAGE [OUTPUT]")
    has_image = image.is_file()
    if not has_image and not overrides:
        raise ValueError(f"Wallpaper is missing: {image}")
    output = args[2] if action == "set" and len(args) > 2 else None
    if output in ("", "*"):
        raise ValueError("Omit OUTPUT to select all outputs")
    background_link = STATE / "background"
    if background_link.exists() and not background_link.is_symlink():
        raise ValueError(f"Refusing to replace a file with a link: {background_link}")
    if run(["awww", "query"], check=False, capture=True).returncode:
        managed = run(["systemctl", "--user", "start", "desktop-awww.service"], check=False, capture=True)
        if managed.returncode:
            background(["awww-daemon", "--no-cache"])
        for _ in range(80):
            if not run(["awww", "query"], check=False, capture=True).returncode:
                break
            time.sleep(.05)
        else:
            raise ValueError("The wallpaper daemon did not become ready")
    transition = read_json(CONFIG / "background-grid/transition.json", {"type": "any", "duration": 2, "fps": 60, "step": 80})
    command = ["awww", "img", "--resize", "crop", "--transition-type", "none" if action == "restore" else transition['type'],
               "--transition-duration", str(transition['duration']), "--transition-fps", str(transition['fps']), "--transition-step", str(transition['step'])]
    if output:
        command += ["--outputs", output]
    if has_image:
        apply_wallpaper(command, image, output, transition['duration'])
    if action == "restore":
        # A restore repairs the link without rewriting saved choices, including
        # overrides for monitors that are currently disconnected.
        if has_image:
            atomic_link(background_link, image.resolve())
        for monitor, saved in overrides.items():
            run(["awww", "img", "--outputs", monitor, "--transition-type", "none", saved], check=False)
        return
    with state_lock():
        value = state()
        if output:
            value.setdefault("wallpapers", {})[output] = str(image)
        else:
            value["wallpaper"] = str(image)
            value["wallpapers"] = {"*": str(image)}
        save_state(value)
        if not output:
            atomic_link(background_link, image.resolve())


def cwd():
    try:
        pid = hyprland("activewindow").get("pid")
        for child in reversed(child_processes(pid) if type(pid) is int and pid > 0 else []):
            path = Path(f"/proc/{child}/cwd").resolve()
            if path.is_dir():
                return str(path)
    except (OSError, ValueError):
        pass
    return str(HOME)


def terminal(args):
    args = list(args)
    floating = "--float" in args
    shell = "--shell" in args
    args = [x for x in args if x not in ("--float", "--shell")]
    app_id = "TUI.float" if floating else "org.desktop.terminal"
    if args and args[0] == "--app-id":
        app_id, args = args[1], args[2:]
    command = ["xdg-terminal-exec", "--dir=" + cwd(), "--app-id=" + app_id]
    if args:
        command += ["-e", "bash", "-lc", args[0]] if shell else ["-e", *args]
    command = bar_catalog.application_command(command)
    os.execvp(command[0], command)


def launch(args):
    if not args:
        raise ValueError("launch: browser, webapp URL, tui COMMAND, editor, focus CLASS COMMAND, audio, bluetooth, wifi")
    what, rest = args[0], args[1:]
    if what == "focus":
        if not rest:
            raise ValueError("focus requires a window pattern and optional launch command")
        windows = json.loads(run(["hyprctl", "-j", "clients"], capture=True).stdout)
        pattern = re.compile(rest[0], re.IGNORECASE)
        found = next((w for w in windows if pattern.search(w.get("class", "")) or pattern.search(w.get("title", ""))), None)
        if found:
            selector = json.dumps("address:" + found["address"])
            run(["hyprctl", "eval", f'hl.dispatch(hl.dsp.focus({{ window = {selector} }}))'])
        else:
            import shlex
            command = bar_catalog.application_command([rest[0]] if len(rest) == 1 else shlex.split(rest[1]) if len(rest) == 2 else rest[1:])
            os.execvp(command[0], command)
    elif what in ("audio", "bluetooth", "wifi"):
        if what in ("audio", "bluetooth", "wifi") and not rest and bar_config.open_panel(RUNTIME, what, state()):
            return
        terminal(["--app-id", "org.desktop." + {"audio": "wiremix", "bluetooth": "bluetui", "wifi": "impala"}[what], {"audio": "wiremix", "bluetooth": "bluetui", "wifi": "impala"}[what]])
    elif what == "tui":
        if not rest:
            raise ValueError("tui requires a command")
        terminal(["--app-id", "org.desktop." + Path(rest[0]).name, *rest])
    elif what == "editor":
        terminal([settings().get("editor", "nvim"), *rest])
    elif what in ("browser", "webapp"):
        command = [settings().get("browser", "chromium")]
        if what == "webapp":
            if len(rest) != 1 or not re.match(r"https?://", rest[0]):
                raise ValueError("webapp requires one HTTP(S) URL")
            command += ["--app=" + rest[0]]
        else:
            command += ["--incognito" if x == "--private" else x for x in rest]
        command = bar_catalog.application_command(command)
        os.execvp(command[0], command)
    else:
        raise ValueError(f"Unknown launch action: {what}")


def run_application(args):
    if not args:
        raise ValueError("run requires an application")
    app, rest = args[0], args[1:]
    if rest[:1] == ["--"]:
        rest = rest[1:]
    prepare_theme()
    raw = executable(app)
    if app == "mako":
        source = (CONFIG / "mako/config").read_text().replace("~/.local/state/desktop", str(STATE))
        target = RUNTIME / "mako.conf"; atomic_write(target, source)
        rest = ["--config", str(target), *rest]
    elif app == "swayosd-server":
        css = (STATE / "theme/swayosd.css").read_text() + (CONFIG / "swayosd/style.css").read_text()
        css += "\nlabel { font-family: " + json.dumps(selected_font()) + "; }\n"
        target = RUNTIME / "swayosd.css"; atomic_write(target, css)
        rest = ["--style", str(target), *rest]
    elif app == "btop":
        rest = ["--themes-dir", str(STATE / "theme"), *rest]
    os.execv(raw, [raw, *rest])


def launcher(args):
    if "--dmenu" in args:
        return run_application(["desktop-bar-native", *args])
    panel = bar_config.launcher_panel(args)
    if panel == "clipboard" or any(args[i] in ("-m", "--modules") and args[i + 1] == "clipboard" for i in range(len(args) - 1)):
        remember_clipboard_target()
    if panel not in ("apps", "notifications") and not (RUNTIME.parent / "desktop-search/search.sock").exists():
        run(["systemctl", "--user", "start", "desktop-search.service"], check=False)
    if not bar_config.open_panel(RUNTIME, panel, state()):
        run_application(["desktop-bar-native", "--menu", panel])


def clipboard(args):
    launcher(args if args else ["-m", "clipboard"])


def remember_clipboard_target():
    try:
        window = json.loads(run(["hyprctl", "-j", "activewindow"], capture=True).stdout)
        target = window.get("address", "")
    except (OSError, subprocess.CalledProcessError, ValueError, AttributeError):
        target = ""
    atomic_write(RUNTIME / "clipboard-target.json", json.dumps({"address": target}))


def clipboard_paste(args):
    target = read_json(RUNTIME / "clipboard-target.json").get("address")
    if not target:
        raise ValueError("No clipboard paste target; the item remains copied")
    # The provider calls us only after wl-copy has acquired the selection.
    # Wait for the picker to release keyboard focus before delivering the shortcut.
    deadline = time.monotonic() + 2
    while time.monotonic() < deadline:
        layers = json.loads(run(["hyprctl", "-j", "layers"], capture=True).stdout)
        if not any(layer.get("namespace", "") == "clipboard-picker"
                   or layer.get("namespace", "").startswith(("desktop-bar-menu-", "desktop-bar-panel-"))
                   for monitor in layers.values() for level in monitor.get("levels", {}).values()
                   for layer in level):
            window = json.loads(run(["hyprctl", "-j", "activewindow"], capture=True).stdout)
            if window.get("address") != target:
                raise ValueError("Paste target changed; the item remains copied")
            # Ghostty's desktop configuration binds paste to Ctrl+V.
            shift_paste = window.get("class", "").lower() in {
                "kitty", "alacritty", "foot", "footclient",
                "org.wezfurlong.wezterm", "wezterm", "org.gnome.terminal", "gnome-terminal-server",
                "konsole", "xterm", "urxvt", "st-256color",
            }
            mods = "CTRL SHIFT" if shift_paste else "CTRL"
            selector = json.dumps("address:" + target)
            run(["hyprctl", "eval", f'hl.dispatch(hl.dsp.send_shortcut({{ mods = "{mods}", key = "V", window = {selector} }}))'])
            return
        time.sleep(0.02)
    raise ValueError("Clipboard picker still has focus; the item remains copied")


def toggle(args):
    if not args:
        raise ValueError("toggle requires a feature")
    feature = args[0]
    marker = STATE / "toggles" / feature
    if feature == "enabled":
        return 0 if len(args) > 1 and (STATE / "toggles" / args[1]).exists() else 1
    if feature == "keep-awake-lid":
        with state_lock(feature):
            enabled = processes.toggle_lid_inhibitor(run, executable)
        notify("Lid close", "Keep-awake is on. Connect to your phone’s hotspot before closing the lid to stay online." if enabled else "Normal lid behavior restored")
        return
    if feature == "idle":
        # Automatic locking is opt-in for this login. Sleep protection always runs.
        with state_lock("idle"):
            marker = RUNTIME / "idle-enabled"
            enabled = not marker.exists()
            if args[1:2] in (["on"], ["off"]):
                enabled = args[1] == "on"
            if enabled:
                atomic_write(marker, "")
            else:
                marker.unlink(missing_ok=True)
            run(["systemctl", "--user", "restart", "desktop-hypridle.service"])
        return
    services = {"bar": ["desktop-bar"], "nightlight": ["desktop-hyprsunset"]}
    if feature in services:
        service = services[feature][0] + ".service"
        active = run(["systemctl", "--user", "is-active", "--quiet", service], check=False).returncode == 0
        if feature == "bar":
            with state_lock():
                disabled = bar_config.visibility_marker(STATE)
                if active:
                    atomic_write(disabled, "")
                else:
                    disabled.unlink(missing_ok=True)
        run(["systemctl", "--user", "stop" if active else "start", *[x + ".service" for x in services[feature]]])
        return
    if feature == "notifications":
        run(["makoctl", "mode", "-t", "do-not-disturb"])
        return
    if feature == "screensaver":
        with state_lock():
            marker = STATE / "toggles/screensaver-off"
            if marker.exists():
                marker.unlink()
                enabled = True
            else:
                atomic_write(marker, "")
                enabled = False
        notify("Screensaver", "Automatic screensaver enabled" if enabled else "Automatic screensaver disabled")
        return
    if feature == "layout":
        workspace = json.loads(run(["hyprctl", "-j", "activeworkspace"], capture=True).stdout)
        layout = "scrolling" if workspace.get("tiledLayout") == "dwindle" else "dwindle"
        run(["hyprctl", "eval", f'hl.workspace_rule({{ workspace = {json.dumps(str(workspace["id"]))}, layout = {json.dumps(layout)} }})'])
        return
    with state_lock():
        enabled = not marker.exists()
        if args[1:2] in (["on"], ["off"]):
            enabled = args[1] == "off"  # marker records the disabled state
        if enabled:
            atomic_write(marker, "")
        else:
            marker.unlink(missing_ok=True)
        values = {"gaps": "general {\n gaps_in = 0\n gaps_out = 0\n}\n", "square": "layout {\n single_window_aspect_ratio = 1 1\n}\n"}
        if feature == "touchpad":
            devices = json.loads(run(["hyprctl", "-j", "devices"], capture=True).stdout)
            values[feature] = "".join("device {\n name = " + m["name"] + "\n enabled = false\n}\n" for m in devices.get("mice", []) if "touchpad" in m["name"])
        if feature not in values:
            marker.unlink(missing_ok=True)
            raise ValueError(f"Unknown toggle: {feature}")
        path = STATE / "toggles/hypr" / (feature + ".conf")
        if enabled:
            atomic_write(path, values[feature])
        else:
            path.unlink(missing_ok=True)
    run(["hyprctl", "reload"])


def display(args):
    monitors = json.loads(run(["hyprctl", "-j", "monitors", "all"], capture=True).stdout)
    external = [m for m in monitors if not m["name"].startswith(("eDP", "LVDS")) and not m.get("disabled")]
    if args == ["external"]:
        return 0 if external else 1
    if (CONFIG / "desktop/ring.json").exists():
        command = "rescan" if args[-1:] in (["on"], ["off"]) else "menu"
        return run(["desktop-ring", command], check=False).returncode
    internal = next((m for m in monitors if m["name"].startswith(("eDP", "LVDS"))), None)
    if not internal:
        raise ValueError("No internal display is present")
    action = args[1] if len(args) > 1 else "toggle"
    mirror = args[:1] == ["mirror"]
    file = STATE / "toggles/hypr/internal-display.conf"
    disabled = not file.exists() if action == "toggle" else action == "off"
    if disabled and not external:
        raise ValueError("Refusing to disable the only available display")
    if mirror and action == "toggle" and file.exists() and "mirror" in file.read_text():
        file.unlink()
    elif mirror and external and action != "off":
        atomic_write(file, f"monitor = {internal['name']}, preferred, auto, auto, mirror, {external[0]['name']}\n")
    elif disabled:
        atomic_write(file, f"monitor = {internal['name']}, disable\n")
    else:
        file.unlink(missing_ok=True)
    run(["hyprctl", "reload"])


def brightness(args):
    if len(args) < 2:
        raise ValueError("brightness requires display|keyboard and an adjustment")
    kind, value = args[:2]
    if kind == "display" and value in ("on", "off"):
        display_power(value); return
    directory = SYS_CLASS / ("leds" if kind == "keyboard" else "backlight")
    devices = sorted(p.name for p in directory.glob("*") if kind != "keyboard" or "kbd_backlight" in p.name)
    if not devices:
        raise ValueError(f"No {kind} brightness device is available")
    device = devices[0]
    # brightnessctl get/max read these files too, but first probe every device;
    # ThinkPad keyboard backlights answer that probe through the EC in ~16 ms.
    def level(name):
        return int((directory / device / name).read_text())
    if kind == "keyboard":
        if value in ("off", "restore"):
            run(["brightnessctl", "-d", device, "-s" if value == "off" else "-r", *(["set", "0"] if value == "off" else [])]); return
        current = level("brightness")
        maximum = level("max_brightness")
        step = max(1, maximum // 10)
        target = (current + step) % (maximum + 1) if value == "cycle" else min(maximum, max(0, current + (step if value == "up" else -step)))
        value = str(target)
    run(["brightnessctl", "-d", device, "set", value])
    percent = round(100 * level("brightness") / level("max_brightness"))
    run(["swayosd-client", "--custom-icon", "keyboard-brightness-symbolic" if kind == "keyboard" else "display-brightness-symbolic", "--custom-progress", str(percent / 100)], check=False)


def osd(args):
    monitor = hyprland("activeworkspace").get("monitor")
    command = ["swayosd-client", *(["--monitor", monitor] if monitor else []), *args]
    return run(command, check=False).returncode


def display_power(value, *, check=True):
    """Hyprland's Lua dispatcher rejects `hyprctl dispatch dpms`; call its dpms dispatcher."""
    return run(["hyprctl", "eval", f'hl.dispatch(hl.dsp.dpms({{ action = "{value}" }}))'], check=check)


@contextlib.contextmanager
def optional_lock_step(description):
    # Leaving the managed locker early would terminate it before unlock.
    try:
        yield
    except (OSError, subprocess.SubprocessError) as error:
        print(f"desktopctl: {description} failed ({type(error).__name__})", file=sys.stderr)


def lock_lighting(power, keyboard):
    with optional_lock_step(f"display power {power}"):
        display_power(power, check=False)
    with optional_lock_step(f"keyboard backlight {keyboard}"), contextlib.suppress(ValueError):
        brightness(["keyboard", keyboard])


def wake():
    lock_lighting("on", "restore")


def lock(args):
    if run(["pgrep", "-u", str(os.getuid()), "-x", "hyprlock"], check=False, capture=True).returncode == 0:
        return
    unit = "desktop-lock-only.service" if "--only" in args or os.environ.get("DESKTOP_LOCK_ONLY") == "true" else "desktop-lock.service"
    result = run(["systemctl", "--user", "start", unit], check=False, capture=True)
    if result.returncode:
        background([sys.executable, __file__, "lock-worker", *(args or [])], operation="lock")


def idle_worker(args):
    config = "hypridle.conf" if (RUNTIME / "idle-enabled").exists() else "hypridle-sleep.conf"
    binary = executable("hypridle")
    os.execv(binary, [binary, "--config", str(CONFIG / "hypr" / config)])


def lock_worker(args):
    with state_lock("screen-lock", wait=False) as acquired:
        if not acquired:
            return
        import shutil
        if shutil.which("1password"):
            background(["1password", "--lock"], operation="control")
        with optional_lock_step("keyboard layout"):
            run(["hyprctl", "switchxkblayout", "all", "0"], check=False)
        source = lock_config()
        target = RUNTIME / "hyprlock.conf"; atomic_write(target, source)
        with managed(["hyprlock", "--config", str(target)], operation="lock") as child:
            try:
                if "--only" not in args:
                    time.sleep(3)
                    if child.poll() is None:
                        lock_lighting("off", "off")
                result = child.wait()
            finally:
                wake()
        if result:
            raise processes.ProcessError(child)


def copy_data(data, mime):
    background(["wl-copy", "--foreground", "--type", mime], operation="clipboard-owner", input=data)


def copy_text(text):
    copy_data(text.encode(), "text/plain;charset=utf-8")


def screenshot_geometry(mode):
    if mode == "region":
        selected = run(["slurp"], check=False, capture=True)
        return selected.stdout.strip() if not selected.returncode else None
    monitors = json.loads(run(["hyprctl", "-j", "monitors"], capture=True).stdout)
    focused = next((m for m in monitors if m.get("focused")), monitors[0] if monitors else None)
    if not focused:
        raise ValueError("No output is available for capture")
    def rect(m):
        w, h = int(m["width"] / m["scale"]), int(m["height"] / m["scale"])
        if m.get("transform", 0) % 2:
            w, h = h, w
        return f'{m["x"]},{m["y"]} {w}x{h}'
    if mode == "fullscreen":
        return rect(focused)
    clients = json.loads(run(["hyprctl", "-j", "clients"], capture=True).stdout)
    rectangles = [f'{w["at"][0]},{w["at"][1]} {w["size"][0]}x{w["size"][1]}' for w in clients
                  if w.get("workspace", {}).get("id") == focused.get("activeWorkspace", {}).get("id")
                  and not w.get("hidden")]
    rectangles.append(rect(focused))
    selected = run(["slurp", *(["-r"] if mode == "windows" else [])], input="\n".join(rectangles), check=False, capture=True)
    if selected.returncode or not selected.stdout.strip():
        return None
    geometry = selected.stdout.strip()
    click = re.fullmatch(r"(-?\d+),(-?\d+) (\d+)x(\d+)", geometry)
    if mode == "smart" and click and int(click[3]) * int(click[4]) < 20:
        x, y = int(click[1]), int(click[2])
        for rectangle in rectangles:
            r = re.fullmatch(r"(-?\d+),(-?\d+) (\d+)x(\d+)", rectangle)
            if r and int(r[1]) <= x < int(r[1]) + int(r[3]) and int(r[2]) <= y < int(r[2]) + int(r[4]):
                return rectangle
    return geometry


@contextlib.contextmanager
def frozen_display(enabled):
    if not enabled:
        yield
        return
    freezer = background(["hyprpicker", "-r", "-z"], operation="selection")
    try:
        # Match the reference capture's render allowance before area selection.
        time.sleep(.1)
        yield
    finally:
        with processes.cancellation_ignored():
            freezer.close()


def edit_screenshot(path, editor="satty"):
    if editor == "satty":
        run(["satty", "--filename", path, "--output-filename", path, "--actions-on-enter", "save-to-clipboard", "--save-after-copy", "--copy-command", "wl-copy"])
    else:
        import shlex
        run([*shlex.split(editor), path], operation="interactive")


def save_screenshot(directory: Path, image: bytes) -> Path:
    import tempfile
    import uuid
    directory.mkdir(parents=True, exist_ok=True)
    descriptor, temporary = tempfile.mkstemp(prefix=".screenshot-", suffix=".tmp", dir=directory)
    try:
        with os.fdopen(descriptor, "wb") as stream:
            stream.write(image)
            stream.flush()
            os.fsync(stream.fileno())
        stem = time.strftime("screenshot-%Y-%m-%d_%H-%M-%S")
        while True:
            output = directory / f"{stem}-{uuid.uuid4().hex}.png"
            try:
                # Publish complete bytes atomically, refusing to replace any
                # existing entry (including dangling symlinks) on collision.
                os.link(temporary, output)
            except FileExistsError:
                continue
            return output
    finally:
        with contextlib.suppress(FileNotFoundError):
            os.unlink(temporary)


RECORDING_STOP_TIMEOUT = 30


def recording_identity(pid):
    """Identify one Linux process incarnation, including its actual executable."""
    import hashlib
    proc = Path(f"/proc/{pid}")
    # comm may contain spaces and closing parentheses; starttime is field 22.
    fields = (proc / "stat").read_text().rsplit(") ", 1)[1].split()
    binary = (proc / "exe").stat()
    return {"boot_id": Path("/proc/sys/kernel/random/boot_id").read_text().strip(),
            "start_time": int(fields[19]), "uid": proc.stat().st_uid,
            "executable": [binary.st_dev, binary.st_ino],
            "command_sha256": hashlib.sha256((proc / "cmdline").read_bytes()).hexdigest()}


@contextlib.contextmanager
def recording_process(current):
    """Pin the PID before inspecting /proc; never signal a recycled numeric PID."""
    pid = current.get("pid")
    if type(pid) is not int or pid <= 1:
        raise ValueError("Invalid recorder PID; recording state retained for inspection")
    try:
        descriptor = os.pidfd_open(pid)
    except ProcessLookupError:
        yield None
        return
    try:
        poller = select.poll()
        poller.register(descriptor, select.POLLIN)
        if poller.poll(0):
            yield None
            return
        try:
            identity = recording_identity(pid)
        except (FileNotFoundError, ProcessLookupError):
            if not poller.poll(0):
                raise
            identity = None
        # If /proc changed while reading it, the pinned process has exited.
        if poller.poll(0):
            yield None
            return
        if identity != current.get("identity") or identity["uid"] != os.getuid():
            raise ValueError("Refusing to signal an unverified recorder; recording state retained for inspection")
        yield descriptor
    finally:
        os.close(descriptor)


def finish_recording(current, status, error=None):
    import uuid
    result = {**current, "status": status, "finished_at": time.time()}
    if error:
        result["error"] = error
    # Archive before clearing the active marker, including for stale/startup failures.
    atomic_write(STATE / "recordings" / f"{uuid.uuid4().hex}.json", json.dumps(result, indent=2) + "\n")
    (STATE / "recording.json").unlink(missing_ok=True)


def stop_recording(current):
    log = current.get("log", "unavailable (legacy recording state)")
    with recording_process(current) as descriptor:
        if descriptor is None:
            if current.get("status") == "stopping":
                finish_recording(current, "stopped")
                notify("Recording stopped", current.get("output", ""))
                return
            finish_recording(current, "failed", "Recorder exited before stop was requested or completed")
            raise ValueError(f"Recorder is no longer running; session details retained under {STATE / 'recordings'}; log: {log}")
        if current.get("status") != "stopping":
            current.update(status="stopping", stop_requested_at=time.time())
            atomic_write(STATE / "recording.json", json.dumps(current) + "\n")
            try:
                signal.pidfd_send_signal(descriptor, signal.SIGINT)
            except ProcessLookupError:
                pass
            except OSError as error:
                current.update(status="recording", error=f"Could not interrupt recorder: {error}")
                atomic_write(STATE / "recording.json", json.dumps(current) + "\n")
                raise
        poller = select.poll()
        poller.register(descriptor, select.POLLIN)
        if not poller.poll(int(RECORDING_STOP_TIMEOUT * 1000)):
            current["error"] = "Timed out waiting for recorder finalization"
            atomic_write(STATE / "recording.json", json.dumps(current) + "\n")
            raise ValueError(f"Recorder is still finalizing; recording state retained; retry to wait again; log: {log}")
        finish_recording(current, "stopped")
    notify("Recording stopped", current.get("output", ""))


def start_recording(args):
    import tempfile
    import uuid
    directory = HOME / settings().get("recordings", "Videos")
    directory.mkdir(parents=True, exist_ok=True)
    # Rapid stop/start cycles must not reuse an output from the same second.
    output = directory / f"{time.strftime('%Y-%m-%d_%H-%M-%S')}-{uuid.uuid4().hex}.mp4"
    mode = args[1] if len(args) > 1 else "screen"
    command = [executable("gpu-screen-recorder"), "-w", "portal" if mode == "screen" else mode,
               "-f", "60", "-fallback-cpu-encoding", "yes"]
    if mode == "region":
        geometry = screenshot_geometry("smart")
        if not geometry:
            return
        rectangle = re.fullmatch(r"(-?\d+),(-?\d+) (\d+)x(\d+)", geometry)
        if not rectangle:
            raise ValueError("Invalid recording region")
        command += ["-region", f"{rectangle[3]}x{rectangle[4]}+{rectangle[1]}+{rectangle[2]}"]
    if "--silent" not in args:
        command += ["-a", "default_output"]
    if "--microphone" in args:
        command += ["-a", "default_input"]
    command += ["-o", str(output)]
    logs = STATE / "recordings"
    logs.mkdir(parents=True, exist_ok=True, mode=0o700)
    descriptor, name = tempfile.mkstemp(prefix="recorder-", suffix=".log", dir=logs)
    current = {"output": str(output), "log": name, "command": command,
               "status": "recording", "started_at": time.time()}
    child = None
    try:
        with os.fdopen(descriptor, "wb") as stream:
            child = subprocess.Popen(command, stdin=subprocess.DEVNULL, stdout=stream,
                                     stderr=subprocess.STDOUT, start_new_session=True)
        current["pid"] = child.pid
        current["identity"] = recording_identity(child.pid)
        atomic_write(STATE / "recording.json", json.dumps(current) + "\n")
        time.sleep(.25)
        if child.poll() is not None:
            raise ValueError(f"Screen recorder exited during startup (status {child.returncode})")
        # A launcher may exec its native binary during the startup allowance.
        current["identity"] = recording_identity(child.pid)
        atomic_write(STATE / "recording.json", json.dumps(current) + "\n")
    except (OSError, ValueError) as error:
        if child is not None and child.poll() is None:
            child.send_signal(signal.SIGINT)
            try:
                child.wait(timeout=RECORDING_STOP_TIMEOUT)
            except subprocess.TimeoutExpired:
                current.update(status="stopping", error=str(error))
                atomic_write(STATE / "recording.json", json.dumps(current) + "\n")
                raise ValueError(f"Recorder startup failed and PID {child.pid} is still finalizing; state retained; log: {name}") from error
        if child is not None:
            current["returncode"] = child.returncode
        finish_recording(current, "failed", str(error))
        raise ValueError(f"Screen recorder failed to start: {error}; log: {name}") from error
    notify("Recording started", str(output))


def recording(args):
    if not hasattr(os, "pidfd_open") or not hasattr(signal, "pidfd_send_signal"):
        raise ValueError("Recording control requires Linux pidfd support and Python 3.9 or newer")
    with state_lock("recording"):
        pidfile = STATE / "recording.json"
        if pidfile.exists():
            current = read_json(pidfile)
            if not isinstance(current, dict) or not current:
                raise ValueError("Invalid recording state retained for inspection")
            return stop_recording(current)
        # Fail before spawning if the running kernel does not support pidfds.
        descriptor = os.pidfd_open(os.getpid())
        os.close(descriptor)
        return start_recording(args)


def capture(args):
    action = args[0] if args else "screenshot"
    if action == "record":
        return recording(args)
    if action == "edit-latest":
        directory = HOME / settings().get("screenshots", "Pictures")
        files = sorted([*directory.glob("screenshot-*.png"), *directory.glob("Screenshot_*.png")], key=lambda path: path.stat().st_mtime_ns)
        if not files:
            raise ValueError("No saved screenshot is available")
        edit_screenshot(files[-1])
        return
    if action == "notify" and len(args) >= 2:
        output = expand(args[1])
        response = run(["notify-send", "Screenshot saved to clipboard and file", "Edit with Super + Alt + , (or click this)", "-t", "10000", "-i", output, "-A", "default=edit"], capture=True, check=False, operation="notification")
        if response.stdout.strip() == "default" and output.is_file():
            edit_screenshot(output, args[2] if len(args) > 2 else "satty")
        return
    editor = next((value.split("=", 1)[1] for value in args if value.startswith("--editor=")), "satty")
    positional = [value for value in args[1:] if not value.startswith("--")]
    mode = positional[0] if positional else ("region" if action == "ocr" else "smart")
    if mode not in ("smart", "region", "windows", "fullscreen"):
        raise ValueError("Screenshot mode: smart, region, windows, or fullscreen")
    processing = positional[1] if len(positional) > 1 else "slurp"
    if processing not in ("slurp", "copy", "save"):
        raise ValueError("Screenshot processing: slurp, copy, or save")
    with frozen_display(mode != "fullscreen"):
        geometry = screenshot_geometry(mode)
        if not geometry:
            return
        image = run(["grim", "-g", geometry, "-"], capture=True, text=False).stdout
    if action == "ocr":
        result = run(["tesseract", "stdin", "stdout", "--oem", "1", "--psm", "6", "-l", "eng", "--dpi", "300"], input=image, capture=True, text=False)
        copy_text(result.stdout.decode()); notify("Text copied from selection")
    else:
        if processing == "copy":
            copy_data(image, "image/png")
            return
        directory = HOME / settings().get("screenshots", "Pictures")
        output = save_screenshot(directory, image)
        if "--edit" in args:
            edit_screenshot(output, editor)
        elif processing == "slurp":
            copy_data(image, "image/png")
            background(["desktopctl", "capture", "notify", output, editor], operation="interactive")
        if processing == "save":
            print(output)


def reminder(args):
    action = args[0] if args else "show"
    if action == "show":
        now = time.time()
        pending = []
        for path in sorted((RUNTIME / "reminders").glob("*.json")):
            item = read_json(path)
            if item.get("due", 0) <= now:
                path.unlink(missing_ok=True)
                continue
            remaining = max(1, int((item["due"] - now + 59) // 60))
            pending.append(f'{item["message"]} — in {remaining} min ({time.strftime("%H:%M", time.localtime(item["due"]))})')
        notify("Upcoming reminders", "\n".join(pending) or "No outstanding reminders")
    elif action == "clear":
        units = run(["systemctl", "--user", "list-units", "--all", "--plain", "--no-legend", "desktop-reminder-*.timer"], capture=True).stdout
        names = [line.split()[0] for line in units.splitlines() if line.split()]
        if names:
            run(["systemctl", "--user", "stop", *names])
        for path in (RUNTIME / "reminders").glob("*.json"):
            path.unlink(missing_ok=True)
        notify("Reminders", "All reminders cleared")
    else:
        minutes = float(action)
        if not 0 < minutes <= 525600:
            raise ValueError("Reminder delay must be positive and at most one year")
        message = " ".join(args[1:]) or "Reminder"
        import uuid
        unit = "desktop-reminder-" + uuid.uuid4().hex
        run(["systemd-run", "--user", "--quiet", "--collect", "--unit=" + unit,
             f"--on-active={minutes * 60}s", "notify-send", "Reminder", message])
        due = time.time() + minutes * 60
        atomic_write(RUNTIME / "reminders" / (unit + ".json"), json.dumps({"message": message, "due": due}))
        notify("Reminder set", f'{message} — at {time.strftime("%H:%M", time.localtime(due))}')


def share(args):
    if not args or args[0] not in ("clipboard", "file", "folder"):
        raise ValueError("share: clipboard, file [PATH], or folder [PATH]")
    kind = args[0]
    if kind == "clipboard":
        types = run(["wl-paste", "--list-types"], capture=True).stdout.splitlines()
        mime = next((m for m in ("text/plain;charset=utf-8", "text/plain", "image/png", "image/jpeg") if m in types), None)
        if mime is None:
            raise ValueError("The clipboard has no shareable text or image; choose File instead")
        folder = RUNTIME / "shares"
        folder.mkdir(parents=True, exist_ok=True, mode=0o700)
        import tempfile
        suffix = ".png" if mime == "image/png" else ".jpg" if mime == "image/jpeg" else ".txt"
        descriptor, filename = tempfile.mkstemp(prefix="clipboard-", suffix=suffix, dir=folder)
        path = Path(filename)
        try:
            with os.fdopen(descriptor, "wb") as stream:
                run(["wl-paste", "--type", mime], stdout=stream, text=False)
        except BaseException:
            path.unlink(missing_ok=True)
            raise
        # LocalSend can hand the request to its existing GUI; retain this private
        # file until logout rather than unlinking before the recipient is chosen.
    elif len(args) == 2:
        path = expand(args[1]).resolve()
    else:
        command = ["zenity", "--file-selection", "--title=Share " + kind]
        if kind == "folder":
            command.append("--directory")
        result = run(command, capture=True, check=False)
        if result.returncode or not result.stdout.strip():
            return
        path = expand(result.stdout.strip()).resolve()
    if not (path.is_dir() if kind == "folder" else path.is_file()):
        raise ValueError("Choose an existing " + kind)
    run(["localsend", "--headless", "send", str(path)])


def edit_config(args):
    choices = {
        "Hyprland": "hypr/.config/hypr/looknfeel.lua", "Keybindings": "hypr/.config/hypr/bindings.lua",
        "Hyprland configuration": "hypr/.config/hypr/hyprland.lua",
        "Input": "hypr/.config/hypr/input.lua", "Monitors": "hypr/.config/hypr/monitors.lua",
        "Hypridle": "hypr/.config/hypr/hypridle.conf", "Hyprlock": "hypr/.config/hypr/hyprlock.conf",
        "Night light": "hypr/.config/hypr/hyprsunset.conf", "Desktop search": "desktop-search/.config/desktop-search/config.toml",
        "Weather": "desktop-bar/.config/desktop/weather.json", "Desktop menu": "desktop-settings/.config/desktop/menus.json",
        "SwayOSD": "appearance/.config/swayosd/config.toml", "XCompose": "desktop-settings/.XCompose",
        "Application launchers": "appearance/.config/desktop/settings.json",
        "Default terminal": "desktop-settings/.config/xdg-terminals.list",
        "File and URL handlers": "desktop-settings/.config/mimeapps.list",
    }
    if len(args) != 1 or args[0] not in choices:
        raise ValueError("config: " + ", ".join(choices))
    root = expand(os.environ.get("DOTFILES", HOME / "nixos-config/dotfiles")).resolve()
    if args[0] == "Monitors":
        import socket
        host = socket.gethostname()
        path = root.parent / "hosts" / (host if host in ("lambda", "desktop") else "desktop") / "monitors.lua"
    else:
        path = root / choices[args[0]]
    if not path.is_file() or str(root).startswith("/nix/store/"):
        raise ValueError("Open an editable nixos-config checkout and set DOTFILES to its dotfiles directory")
    launch(["editor", str(path)])


def lock_config():
    source = (CONFIG / "hypr/hyprlock.conf").read_text().replace("~/.local/state/desktop", str(STATE))
    include = f"source = {STATE / 'theme/hyprlock.conf'}"
    # Login can precede desktop preparation; no generated theme files are required.
    fallback = source.replace(include, hyprlock_palette({
        "background": "#000000", "foreground": "#a9b1d6", "accent": "#449dab",
    }).rstrip())
    try:
        # Read a snapshot without recovery, migration or the shared appearance
        # lock: an in-flight theme change must not hold up login or suspend.
        preferences = read_json(STATE / "state.json")
        defaults = settings()
        theme = theme_path(preferences.get("theme", defaults.get("defaultTheme", "tokyoled")))
        template = theme / "hyprlock.conf"
        palette = template.read_text() if template.is_file() else hyprlock_palette(colors(theme))
        themed = source.replace(include, palette.rstrip())
        family = preferences.get("font", defaults.get("defaultFont", "JetBrainsMono Nerd Font"))
        if (not isinstance(family, str) or not family.strip()
                or re.search(r"[\x00-\x1f\x7f-\x9f\ud800-\udfff]", family)):
            raise ValueError("Invalid lock screen font")
        themed = re.sub(r"(?m)^(\s*font_family\s*=).*$", lambda m: m[1] + " " + family, themed)
        image = preferences.get("lockBackground")
        if image is not None and not isinstance(image, str):
            raise ValueError("Invalid lock screen background")
        if image and expand(image).is_file():
            atomic_link(STATE / "lock-background", expand(image).resolve())
            themed = themed.replace(str(STATE / "background"), str(STATE / "lock-background"))
        return themed
    except (OSError, ValueError, TypeError, AttributeError) as error:
        # Invalid JSON shapes, missing palettes and unwritable appearance state
        # must not prevent the locker from starting. Locker failures still propagate.
        print(f"desktopctl: lock appearance unavailable; using defaults: {error}", file=sys.stderr)
        return fallback


def appearance(args):
    if args[:1] == ["terminal-colors"] and args[1:] in (["personal"], ["desktop"]):
        with state_lock():
            value = state(); value["terminalTheme"] = args[1] == "desktop"
            _prepare_theme(value)
            save_state(value)
        signal_application("ghostty", "USR2")
        signal_application("kitty", "USR1")
        restart("theme")
    elif args == ["lock-background", "reset"]:
        with state_lock():
            value = state(); value.pop("lockBackground", None); save_state(value)
    elif args[:1] == ["lock-background"]:
        if len(args) > 1:
            image = expand(args[1]).resolve()
        else:
            result = run(["zenity", "--file-selection", "--title=Choose lock screen background", "--file-filter=Images | *.png *.jpg *.jpeg *.webp"], capture=True, check=False)
            if result.returncode or not result.stdout.strip():
                return
            image = expand(result.stdout.strip()).resolve()
        if not image.is_file() or image.suffix.lower() not in (".png", ".jpg", ".jpeg", ".webp"):
            raise ValueError("Choose an existing PNG, JPEG or WebP image")
        with state_lock():
            value = state(); value["lockBackground"] = str(image); save_state(value)
    else:
        raise ValueError("appearance: terminal-colors personal|desktop, or lock-background [IMAGE|reset]")


def image_art(args, *, width=80, height=26):
    if args:
        image = expand(args[0]).resolve()
    else:
        result = run(["zenity", "--file-selection", "--title=Choose artwork image",
                      "--file-filter=Images | *.svg *.png *.jpg *.jpeg *.webp"], capture=True, check=False)
        if result.returncode or not result.stdout.strip():
            return None
        image = expand(result.stdout.strip()).resolve()
    if not image.is_file() or image.suffix.lower() not in (".svg", ".png", ".jpg", ".jpeg", ".webp"):
        raise ValueError("Choose an existing SVG, PNG, JPEG or WebP image")
    # Detect actual source transparency before padding, so opaque photos use
    # luminance while transparent logos retain their silhouette, of either color.
    limits = run(["magick", "-background", "none", str(image), "-alpha", "extract",
                  "-format", "%[fx:minima] %[fx:maxima]", "info:"], capture=True).stdout.split()
    transparent = len(limits) == 2 and float(limits[0]) < .999 and float(limits[1]) > float(limits[0])
    command = ["magick", "-background", "none", str(image), "-auto-orient"]
    command += ["-alpha", "extract", "-alpha", "off"] if transparent else ["-background", "white", "-alpha", "remove", "-alpha", "off", "-colorspace", "Gray", "-negate"]
    command += ["-bordercolor", "black", "-border", "1", "-trim", "+repage", "-resize", f"{width * 2}x{height * 4}",
                "-gravity", "center", "-background", "black", "-extent", f"{width * 2}x{height * 4}", "-depth", "8", "gray:-"]
    pixels = run(command, capture=True, text=False).stdout
    stride = width * 2
    if len(pixels) != stride * height * 4:
        raise ValueError("Image conversion returned unexpected dimensions")
    dots = ((0, 0, 1), (0, 1, 2), (0, 2, 4), (1, 0, 8), (1, 1, 16), (1, 2, 32), (0, 3, 64), (1, 3, 128))
    lines = []
    for y in range(0, height * 4, 4):
        line = ""
        for x in range(0, stride, 2):
            code = sum(bit for dx, dy, bit in dots if pixels[(y + dy) * stride + x + dx] >= 128)
            line += chr(0x2800 + code) if code else " "
        lines.append(line.rstrip())
    art = "\n".join(lines).strip("\n")
    if not art.strip():
        raise ValueError("No artwork pixels found; choose an image with visible contrast")
    return art + "\n"


def about(args):
    action = args[0] if args else "show"
    target = STATE / "about.txt"
    if action in ("edit", "image", "reset"):
        if action == "reset":
            with state_lock():
                value = state(); value.pop("aboutArt", None); save_state(value)
            notify("About artwork", "Restored the NixOS logo")
            return
        if action == "image":
            art = image_art(args[1:], width=54)
            if art is None:
                return
            atomic_write(target, art)
        else:
            if target.is_symlink():
                raise ValueError("About artwork must be a writable state file, not a link")
            if not target.exists():
                atomic_write(target, "NixOS\n")
        with state_lock():
            value = state(); value["aboutArt"] = True; save_state(value)
        if action == "edit":
            launch(["editor", str(target)])
        else:
            notify("About artwork", "Image converted; open About to preview")
    elif action == "show":
        command = "fastfetch"
        import shlex
        if state().get("aboutArt") and target.is_file():
            command += " --logo-type file-raw --logo " + shlex.quote(str(target))
        terminal(["--shell", command + "; read -r -n 1 -s"])
    else:
        raise ValueError("about: show, edit, image [PATH], or reset")


def screensaver(args):
    action = args[0] if args else "start"
    name = state().get("screensaver", "naruto")
    if action == "current":
        print(name)
    elif action == "set" and len(args) == 2:
        if args[1] not in ("naruto", "tomoe-sharingan", "matrix", "custom"):
            raise ValueError("Unknown screensaver")
        if args[1] == "custom" and not (STATE / "screensaver.txt").is_file():
            raise ValueError("Use screensaver edit to create your artwork first")
        with state_lock():
            value = state(); value["screensaver"] = args[1]; save_state(value)
    elif action == "edit":
        target = STATE / "screensaver.txt"
        if target.is_symlink():
            raise ValueError("Custom screensaver artwork must be a writable state file, not a link")
        if not target.exists():
            atomic_write(target, (DATA / "screensavers/naruto.txt").read_text())
        screensaver(["set", "custom"])
        launch(["editor", str(target)])
    elif action == "image":
        art = image_art(args[1:])
        if art is not None:
            atomic_write(STATE / "screensaver.txt", art)
            screensaver(["set", "custom"])
            notify("Screensaver", "Image converted; choose Start to preview")
    elif action == "reset":
        screensaver(["set", "naruto"])
        notify("Screensaver", "Restored the Naruto artwork")
    elif action in ("start", "idle"):
        if action == "idle" and (STATE / "toggles/screensaver-off").exists():
            return
        if run(["pgrep", "-u", str(os.getuid()), "-x", "hyprlock"], check=False, capture=True).returncode == 0:
            return
        clients = json.loads(run(["hyprctl", "-j", "clients"], capture=True).stdout)
        if any(window.get("class") == "org.desktop.screensaver" for window in clients):
            return
        command = [sys.executable, __file__, "screensaver-worker"]
        os.execvp("ghostty", ["ghostty", "--class=org.desktop.screensaver", "--fullscreen=true", "--background-opacity=1",
                             "--font-size=18", "--window-padding-x=0", "--window-padding-y=0", "-e", *command])
    else:
        raise ValueError("screensaver: start, current, set NAME, edit, image [PATH], or reset")


def screensaver_worker(args):
    # Own only this child: leaving the saver never kills unrelated TTE processes.
    import select
    import termios
    import tty
    name = state().get("screensaver", "naruto")
    path = STATE / "screensaver.txt" if name == "custom" else DATA / "screensavers" / (name + ".txt")
    if name != "matrix" and not path.is_file():
        raise ValueError(f"Missing screensaver artwork: {path}")
    previous = termios.tcgetattr(sys.stdin)
    child = None
    try:
        tty.setcbreak(sys.stdin.fileno())
        while True:
            command = ["cmatrix", "-abs", "-u", "4"] if name == "matrix" else ["tte", "-i", str(path), "--frame-rate", "30", "--canvas-width", "0", "--canvas-height", "0",
                       "--anchor-canvas", "c", "--anchor-text", "c", "--random-effect", "--exclude-effects", "dev_worm", "--no-eol"]
            if child is not None:
                child.close()
            child = managed(command, operation="screensaver", stdin=None if name == "matrix" else subprocess.DEVNULL)
            while child.poll() is None:
                if select.select([sys.stdin], [], [], .2)[0]:
                    return
                try:
                    if hyprland("activewindow").get("class") != "org.desktop.screensaver":
                        return
                except (OSError, ValueError):
                    return
            if child.returncode:
                raise ValueError("Screensaver animation exited unsuccessfully")
            if name == "matrix":
                return
    finally:
        if child is not None:
            with processes.cancellation_ignored():
                child.close()
        termios.tcsetattr(sys.stdin, termios.TCSADRAIN, previous)
        print("\033[?25h", end="", flush=True)


def menu(args):
    group = args[0] if args else "main"
    panel = {"bar": "styles", "theme": "themes", "background": "wallpapers"}.get(group)
    if panel is None:
        if group not in {"font", "power-profile", "hardware", "toggle", "config", "reminder-set"} and group not in read_json(bar_catalog.menus_path(CONFIG)):
            raise ValueError(f"Unknown menu: {group}")
        panel = "menu/" + group
    if not bar_config.open_panel(RUNTIME, panel, state()):
        run_application(["desktop-bar-native", "--menu", panel])


def transcode(args):
    backend = executable("desktop-transcode")
    if not (len(args) > 1 and all(expand(value).is_file() for value in args)):
        # Keep the public command's PID through the picker and Rust supervisor.
        os.execv(backend, [backend, *args])
        return

    child = None
    cancelled = 0

    def cancel(signum, _frame):
        nonlocal cancelled
        cancelled = signum
        if child is not None and child.poll() is None:
            try:
                child.send_signal(signum)
            except ProcessLookupError:
                pass

    previous = {number: signal.signal(number, cancel)
                for number in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP)}
    try:
        for value in args:
            if cancelled:
                raise SystemExit(128 + cancelled)
            command = [backend, str(expand(value))]
            child = subprocess.Popen(command)
            # A signal can arrive between the loop check and starting the child.
            if cancelled:
                cancel(cancelled, None)
            status = child.wait()
            if cancelled:
                raise SystemExit(128 + cancelled)
            if status:
                raise subprocess.CalledProcessError(status, command)
    finally:
        for number, handler in previous.items():
            signal.signal(number, handler)


def active_keybindings():
    # Query the compositor after unbinds, overrides and generated bindings apply.
    bindings = json.loads(run(["hyprctl", "-j", "binds"], capture=True).stdout)
    missing_keys = [binding for binding in bindings if binding.get("description", "").strip()
                    and not (binding.get("key") or binding.get("keycode") or binding.get("catch_all"))]
    if missing_keys:
        # Some Hyprland versions expose Lua keycodes only in the text response.
        # Match live records by identity; a reload can change their row order.
        readable = []
        for line in run(["hyprctl", "binds"], capture=True).stdout.splitlines():
            if line.startswith("bind"):
                readable.append({})
            elif line.startswith("\t") and readable:
                field, separator, value = line[1:].partition(": ")
                if separator:
                    readable[-1][field] = value
        fields = ("modmask", "submap", "description", "dispatcher", "arg")
        for binding in missing_keys:
            keys = {entry["key"] for entry in readable if entry.get("key")
                    and all(entry.get(field) == str(binding.get(field, "")) for field in fields)}
            if len(keys) != 1:
                raise ValueError(f"Hyprland did not report an unambiguous key for: {binding['description']}")
            binding["display_key"] = keys.pop()
    return bindings


def keybindings():
    if not bar_config.open_panel(RUNTIME, "keybindings", state()):
        run_application(["desktop-bar-native", "--menu", "keybindings"])


def seed_appearance(defaults):
    """Fill missing choices without replacing a saved global or per-output wallpaper."""
    with state_lock():
        saved = load_state()
        image = default_wallpaper(saved, fallback=defaults["wallpaper"])
        seeded = {**defaults, "wallpaper": image, **saved}
        seeded["wallpapers"] = {"*": image, **saved.get("wallpapers", {})}
        if seeded != saved:
            save_state(seeded)


def seed_preferences():
    for kind, destination in [("config", CONFIG), ("state", STATE), ("home", HOME)]:
        defaults = DATA / "desktop-defaults" / kind
        if not defaults.is_dir():
            continue
        for source in defaults.rglob("*"):
            if not source.is_file():
                continue
            target = destination / source.relative_to(defaults)
            if target.exists() or target.is_symlink():
                continue
            # State toggles can be deliberately removed; seed them only once.
            if kind == "state" and (STATE / "initial-preferences-seeded").exists():
                continue
            atomic_write(target, source.read_bytes())
    atomic_write(STATE / "initial-preferences-seeded", "")


def seed_application_preferences():
    marker = STATE / "application-preferences-seeded"
    import shutil
    if marker.exists() or not all(shutil.which(name) for name in ("dconf", "gsettings")):
        return
    complete = True
    for schema, values in read_json(CONFIG / "desktop/applications.json").items():
        for key, value in values.items():
            path = "/" + schema.replace(".", "/") + "/" + key
            existing = run(["dconf", "read", path], check=False, capture=True)
            if existing.returncode:
                complete = False
                continue
            if existing.stdout.strip():
                continue
            result = run(["gsettings", "set", schema, key, json.dumps(value)], check=False)
            complete = complete and not result.returncode
    if complete:
        atomic_write(marker, "")


def prepare_break_reminders():
    defaults = CONFIG / "breakd/default.toml"
    preferences = CONFIG / "breakd/config.toml"
    if defaults.is_file() and not preferences.exists():
        atomic_write(preferences, defaults.read_text())
    if not preferences.is_file() or preferences.is_symlink():
        return
    source = preferences.read_text()
    import tomllib
    coop = tomllib.loads(source).get("coop", {})
    if not isinstance(coop, dict) or not all(isinstance(coop.get(key, ""), str) for key in ("mode", "room_token")):
        raise ValueError("Invalid [coop] preferences")
    if coop.get("mode") not in ("host", "guest") or coop.get("room_token"):
        return
    # A private invite must be configured before enabling authenticated co-op.
    section = re.compile(r"(?ms)^(\[coop\][^\n]*\n)(.*?)(?=^\[|\Z)")
    def disable_unconfigured_coop(match):
        content = re.sub(r'(?m)^(\s*mode\s*=\s*)[\"\'](?:host|guest)[\"\']',
                         r'\1"off"', match[2], count=1)
        return match[1] + content
    atomic_write(preferences, section.sub(disable_unconfigured_coop, source, count=1))


def integrate():
    import shutil
    seed_preferences()
    seed_application_preferences()
    try:
        prepare_break_reminders()
    except (OSError, ValueError, RecursionError):
        # A parser error can quote a private invite. Keep the rest of the session available.
        print(f"desktopctl: could not prepare {CONFIG / 'breakd/config.toml'}", file=sys.stderr)
    for template, executable in (
        ("native-host.json", "chatgpt-dictate-audio-duck-host"),
        ("project-picker-native-host.json", "project-picker-host"),
    ):
        manifest = read_json(CONFIG / "desktop" / template)
        if not manifest:
            continue
        local = HOME / ".local/bin" / executable
        manifest["path"] = str(local) if local.is_file() else shutil.which(executable) or str(local)
        for browser in ("chromium", "google-chrome"):
            target = CONFIG / browser / "NativeMessagingHosts" / (manifest["name"] + ".json")
            if not target.is_symlink():
                atomic_write(target, json.dumps(manifest, indent=2) + "\n")


def session(args):
    desktop_environment = (
        "WAYLAND_DISPLAY", "DISPLAY", "HYPRLAND_INSTANCE_SIGNATURE", "XDG_CURRENT_DESKTOP", "XDG_SESSION_DESKTOP",
        "XDG_SESSION_TYPE", "XCURSOR_THEME", "XCURSOR_PATH", "XCURSOR_SIZE", "HYPRCURSOR_THEME", "HYPRCURSOR_SIZE", "GDK_BACKEND", "QT_QPA_PLATFORM",
        "QT_STYLE_OVERRIDE", "MOZ_ENABLE_WAYLAND", "ELECTRON_OZONE_PLATFORM_HINT", "OZONE_PLATFORM", "XCOMPOSEFILE",
    )
    names = [name for name in desktop_environment if name in os.environ]
    if names:
        run(["systemctl", "--user", "import-environment", *names], check=False)
        run(["dbus-update-activation-environment", "--systemd", *names], check=False)
    import shutil
    if shutil.which("uwsm"):
        run(["uwsm", "finalize", *names], check=False)
    # Re-entry can reuse an active session target. Refresh both pieces here,
    # but let independent services start even if one of them is unavailable.
    for label, prepare in (("theme", prepare_theme), ("integration", integrate)):
        try:
            prepare()
        except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
            # Private settings may appear in parser errors.
            print(f"desktopctl: session {label} failed ({type(error).__name__})", file=sys.stderr)
    flags = STATE / "toggles/hypr/internal-display.conf"
    if flags.is_file() and shutil.which("hyprctl"):
        monitors = json.loads(run(["hyprctl", "-j", "monitors", "all"], capture=True).stdout)
        if not any(not m["name"].startswith(("eDP", "LVDS")) and not m.get("disabled") for m in monitors):
            flags.unlink(); run(["hyprctl", "reload"], check=False)
    run(["systemctl", "--user", "start", "desktop-session.target"], check=False)
    recover_graphics_services()
    run(["hyprctl", "reload"], check=False)


def recover_graphics_services():
    # A compositor restart replaces its socket. Services that exhausted their
    # retries against the old socket need another start after environment import.
    result = run(["systemctl", "--user", "--failed", "--plain", "--no-legend", "--no-pager"],
                 check=False, capture=True)
    graphics = {"desktop-awww.service", "desktop-wallpaper.service", "desktop-polkit.service",
                "xdg-desktop-portal.service", "xdg-desktop-portal-hyprland.service"}
    failed = sorted({words[0] for line in (result.stdout or "").splitlines()
                     if (words := line.lstrip("● ").split()) and words[0] in graphics})
    if failed:
        run(["systemctl", "--user", "reset-failed", *failed], check=False)
        run(["systemctl", "--user", "start", *failed], check=False)


def monitor_watch(args):
    signature = os.environ.get("HYPRLAND_INSTANCE_SIGNATURE")
    if not signature:
        raise ValueError("Monitor watching requires a Hyprland session")
    runtime = Path(os.environ.get("XDG_RUNTIME_DIR", f"/run/user/{os.getuid()}"))
    import socket
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as connection:
        connection.connect(str(runtime / "hypr" / signature / ".socket2.sock"))
        with connection.makefile() as events:
            for event in events:
                if not event.startswith(("monitorremoved", "monitoradded")):
                    continue
                marker = STATE / "toggles/hypr/internal-display.conf"
                if not marker.exists():
                    continue
                monitors = json.loads(run(["hyprctl", "-j", "monitors", "all"], capture=True).stdout)
                external = [m for m in monitors if not m["name"].startswith(("eDP", "LVDS")) and not m.get("disabled")]
                if not external:
                    marker.unlink(missing_ok=True)
                    run(["hyprctl", "reload"], check=False)
                    wake()


def dispatch(command, args):
    functions = {"theme": theme, "wallpaper": wallpaper, "terminal": terminal, "launch": launch, "run": run_application,
                 "launcher": launcher, "toggle": toggle, "display": display, "brightness": brightness, "osd": osd,
                 "lock": lock, "lock-worker": lock_worker, "idle-worker": idle_worker, "capture": capture, "reminder": reminder, "menu": menu,
                 "transcode": transcode, "session": session, "monitor-watch": monitor_watch,
                 "font": font, "bar": bar, "appearance": appearance, "config": edit_config, "clipboard": clipboard,
                 "clipboard-paste": clipboard_paste,
                 "share": share, "about": about,
                 "screensaver": screensaver, "screensaver-worker": screensaver_worker}
    if command in functions:
        return functions[command](args)
    if command == "prepare":
        source, _, light = prepare_theme()
        apply_appearance(source, light)
        integrate()
    elif command == "seed-preferences":
        seed_preferences()
    elif command == "cwd":
        print(cwd())
    elif command == "path":
        if len(args) != 1:
            raise ValueError("path requires a tool name")
        print(executable(args[0]))
    elif command == "restart":
        return restart(args[0] if args else "theme")
    elif command == "wake":
        wake()
    elif command == "keybindings":
        keybindings()
    elif command == "integrate":
        integrate()
    elif command == "weather":
        os.execvp("desktop-bar", ["desktop-bar", "--weather", *args])
    elif command == "battery":
        batteries = list(Path("/sys/class/power_supply").glob("BAT*/capacity"))
        print(" · ".join(p.read_text().strip() + "%" for p in batteries) or "No battery")
        if "--notify" in args:
            low = [p for p in batteries if int(p.read_text()) <= 10 and (p.parent / "status").read_text().strip() == "Discharging"]
            marker = RUNTIME / "battery-notified"
            if low and not marker.exists():
                run(["notify-send", "-u", "critical", "Time to recharge", f"Battery is down to {low[0].read_text().strip()}%"], check=False)
                atomic_write(marker, "")
            elif not low:
                marker.unlink(missing_ok=True)
    elif command == "audio":
        if args == ["mic-mute"]:
            run(["wpctl", "set-mute", "@DEFAULT_SOURCE@", "toggle"])
            muted = "[MUTED]" in run(["wpctl", "get-volume", "@DEFAULT_SOURCE@"], capture=True).stdout
            run(["notify-send", "--app-name=Microphone", "--expire-time=2000",
                 "--hint=string:x-canonical-private-synchronous:microphone-mute",
                 "--hint=boolean:transient:true",
                 "--icon=microphone-sensitivity-muted-symbolic" if muted else "--icon=audio-input-microphone-symbolic",
                 "Microphone muted" if muted else "Microphone unmuted"], check=False)
        elif args == ["switch"]:
            sinks = run(["pactl", "list", "short", "sinks"], capture=True).stdout.splitlines()
            current = run(["pactl", "get-default-sink"], capture=True).stdout.strip()
            names = [line.split()[1] for line in sinks]
            if names:
                run(["pactl", "set-default-sink", names[(names.index(current) + 1) % len(names)] if current in names else names[0]])
        else:
            raise ValueError("audio: mic-mute or switch")
    elif command == "dictation-status":
        result = run(["dictate", "live", "status"], check=False, capture=True)
        print(json.dumps({"text": "󰍬" if "recording" in result.stdout.lower() else "", "tooltip": result.stdout.strip(), "class": "dictation"}))
    elif command == "iphone-folder":
        run(["nautilus", HOME / "From iPhone"])
    elif command == "power":
        if args == ["logout"]:
            run(["uwsm", "stop"])
        elif args == ["suspend"]:
            # Share the Rust backend's capability and lock-inhibitor checks.
            result = run([executable("desktop-ring"), "action", '{"kind":"suspend"}'],
                         check=False, capture=True)
            if result.returncode:
                raise ValueError(result.stderr.strip() or "Sleep request failed")
        elif args[:1] in (["reboot"], ["poweroff"]):
            run(["systemctl", args[0]])
        else:
            raise ValueError("power: suspend, reboot, poweroff, or logout")
    elif command == "guide":
        root = expand(os.environ.get("DOTFILES", HOME / "nixos-config/dotfiles")).resolve().parent
        launch(["editor", str(root / "docs/DESKTOP-MENUS.md")])
    elif command == "exec" and args:
        os.execvp(args[0], args)
    else:
        raise ValueError(f"Unknown command: {command}")
    return 0


def main(argv=None):
    arguments = sys.argv[1:] if argv is None else list(argv)
    # Equals the (command, REMAINDER) parse below without importing argparse; change both together.
    if arguments and not arguments[0].startswith("-") and "--" not in arguments:
        return run_command(arguments[0], arguments[1:])
    import argparse
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", help="theme, font, bar, appearance, wallpaper, clipboard, launcher, menu, launch, terminal, capture, reminder, toggle, lock, screensaver, config, session, prepare, or path")
    parser.add_argument("args", nargs=argparse.REMAINDER)
    parsed = parser.parse_args(argv)
    return run_command(parsed.command, parsed.args)


def run_command(command, args):
    try:
        with processes.cancellation_signals():
            return dispatch(command, args) or 0
    except processes.Cancelled as error:
        return 128 + error.signum
    except KeyboardInterrupt:
        return 130
    except (ValueError, OSError, subprocess.CalledProcessError, subprocess.TimeoutExpired) as error:
        print(f"desktopctl: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
