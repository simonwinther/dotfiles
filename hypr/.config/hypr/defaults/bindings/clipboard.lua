-- Copy / Paste
hl.bind(
    "SUPER + V",
    hl.dsp.exec_cmd("ssh-paste-image"),
    { description = "Paste clipboard image into an SSH session" }
)
hl.bind(
    "SUPER + X",
    hl.dsp.send_shortcut({ mods = "CTRL", key = "X", window = "activewindow" }),
    { description = "Universal cut" }
)
hl.bind(
    "ALT + V",
    hl.dsp.exec_cmd("desktop-bar --menu clipboard"),
    { description = "Clipboard manager" }
)
