"""Render the selected PDF page inside fzf's preview pane."""

import base64
import os
import shutil
import subprocess
import sys


def preview(path, page):
    columns = max(1, int(os.environ.get("FZF_PREVIEW_COLUMNS", 60)))
    lines = max(1, int(os.environ.get("FZF_PREVIEW_LINES", 30)) - 1)
    label = "".join(c if c.isprintable() else "�" for c in os.fsdecode(path))
    print(f"p. {page}  {label[-max(1, columns - len(page) - 5) :]}", flush=True)
    page_args = ["-f", page, "-l", page]
    graphics = os.environ.get("TERM") in ("xterm-ghostty", "xterm-kitty") or (
        os.environ.get("TERM_PROGRAM") in ("ghostty", "kitty")
    )
    if graphics and shutil.which("kitten"):
        png = subprocess.run(
            ["pdftoppm", *page_args, "-singlefile", "-scale-to", "1400", "-png", path],
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
        )
        if png.returncode == 0:
            image = subprocess.run(
                [
                    "kitten",
                    "icat",
                    "--stdin=yes",
                    "--transfer-mode=stream",
                    "--unicode-placeholder",
                    "--align=left",
                    "--place",
                    f"{columns}x{lines}@0x0",
                ],
                input=png.stdout,
                stdout=subprocess.PIPE,
                stderr=subprocess.DEVNULL,
            )
            if image.returncode == 0:
                sys.stdout.buffer.write(image.stdout)
                return
    text = subprocess.run(
        ["pdftotext", *page_args, "-layout", "-enc", "UTF-8", path, "-"],
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
    )
    if text.returncode:
        print("Could not read this PDF page.")
        return
    for line in text.stdout.decode("utf-8", "replace").splitlines():
        print("".join(c if c.isprintable() else " " for c in line))


if __name__ == "__main__" and len(sys.argv) == 3 and sys.argv[2].isdigit():
    preview(base64.urlsafe_b64decode(sys.argv[1]), sys.argv[2])
