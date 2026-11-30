"""Fuzzy search passages in PDFs in the file picker's current scope."""

import argparse
import base64
import os
from pathlib import Path
import re
import shlex
import signal
import sqlite3
import subprocess
import sys
import zlib


def extract_passages(path):
    extract = subprocess.run(
        ["pdftotext", "-enc", "UTF-8", path, "-"],
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
    )
    if extract.returncode:
        return None
    rows = []
    identifier = base64.urlsafe_b64encode(path).decode("ascii")
    name = os.path.basename(path).decode("utf-8", "replace")
    name = "".join(c if c.isprintable() else "�" for c in name)
    for page, content in enumerate(
        extract.stdout.decode("utf-8", "replace").split("\f"), 1
    ):
        for paragraph in re.split(r"\n[ \t]*\n", content):
            # Preserve compound words when a PDF wraps immediately after a hyphen.
            joined = re.sub(r"(?<=-)\n[ \t]*", "", paragraph)
            passage = " ".join(
                "".join(c if c.isprintable() else " " for c in joined).split()
            )
            if passage:
                rows.append(f"{identifier}\t{page}\t{name} · p. {page}\t{passage}\n")
    return "".join(rows).encode("utf-8")


def open_cache():
    root = Path(os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache")
    directory = root / "file-picker"
    try:
        directory.mkdir(parents=True, exist_ok=True, mode=0o700)
        db = sqlite3.connect(directory / "pdf-passages-v1.sqlite3", timeout=0.2)
        db.execute(
            "CREATE TABLE IF NOT EXISTS documents "
            "(path BLOB PRIMARY KEY, stamp TEXT, passages BLOB)"
        )
        return db
    except (OSError, sqlite3.Error):
        return None


def cached_passages(db, path):
    try:
        stat = os.stat(path)
    except OSError:
        return None
    stamp = f"{stat.st_dev}:{stat.st_ino}:{stat.st_size}:{stat.st_mtime_ns}:{stat.st_ctime_ns}"
    if db is not None:
        try:
            row = db.execute(
                "SELECT passages FROM documents WHERE path=? AND stamp=?", (path, stamp)
            ).fetchone()
            if row is not None:
                return zlib.decompress(row[0])
        except (sqlite3.Error, zlib.error):
            pass
    passages = extract_passages(path)
    if db is not None and passages is not None:
        try:
            with db:
                db.execute(
                    "INSERT OR REPLACE INTO documents VALUES (?, ?, ?)",
                    (path, stamp, zlib.compress(passages, level=1)),
                )
        except sqlite3.Error:
            pass
    return passages


def write_passages(root, all_files):
    command = [
        os.environ.get("FILE_PICKER_EXECUTABLE", "file-picker"),
        "--list",
        "--pdf",
        "--sort",
        "recent",
        "--root",
        root,
    ]
    if all_files:
        command.append("--all")
    paths = subprocess.check_output(command).split(b"\0")
    db = open_cache()
    for path in paths:
        if not path:
            continue
        passages = cached_passages(db, path)
        if passages:
            sys.stdout.buffer.write(passages.replace(b"\n", b"\0"))
            sys.stdout.buffer.flush()
    if db is not None:
        db.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root")
    parser.add_argument("--all", action="store_true")
    parser.add_argument("--query", default="")
    parser.add_argument("--entries", action="store_true", help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.entries:
        os.umask(0o077)
        signal.signal(signal.SIGPIPE, signal.SIG_DFL)
        write_passages(args.root, args.all)
        return 0

    source = [sys.executable, __file__, "--entries"]
    if args.all:
        source.append("--all")
    source.extend(["--", args.root])
    preview = [sys.executable, str(Path(__file__).with_name("pdf_page_preview.py"))]
    # fzf owns the producer process group and cancels extraction when the picker closes.
    env = {**os.environ, "FZF_DEFAULT_COMMAND": shlex.join(source), "SHELL": "sh"}
    # Kitty image IDs are encoded in the placeholder text's foreground color.
    # fzf's monochrome mode would erase those IDs before Ghostty receives them.
    env.pop("NO_COLOR", None)
    with open("/dev/tty", "rb") as terminal:
        picked = subprocess.run(
            [
                "fzf",
                "--layout=reverse",
                "--delimiter=\t",
                "--read0",
                "--with-nth={3}\n\t{4}",
                "--tabstop=2",
                "--nth=2..",
                "--prompt=PDF text › ",
                "--query",
                args.query,
                "--no-multi",
                "--header=↑↓ select  •  Enter open page  •  Esc close",
                "--preview",
                shlex.join(preview) + " {1} {2}",
                "--preview-window=right,48%,noinfo,<32(down,65%,noinfo)",
                "--info=inline-right",
            ],
            stdin=terminal,
            stdout=subprocess.PIPE,
            env=env,
        )
    if picked.returncode in (1, 130):
        return 0
    if picked.returncode:
        return picked.returncode
    identifier, page, _ = picked.stdout.split(b"\t", 2)
    return subprocess.run(
        [
            "zathura",
            "--fork",
            f"--page={int(page)}",
            base64.urlsafe_b64decode(identifier),
        ]
    ).returncode


if __name__ == "__main__":
    sys.exit(main())
