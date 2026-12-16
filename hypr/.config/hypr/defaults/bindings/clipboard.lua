-- Copy / Paste
hl.bind(
    "SUPER + C",
    hl.dsp.send_shortcut({ mods = "CTRL", key = "Insert", window = "activewindow" }),
    { description = "Universal copy" }
)
hl.bind(
    "SUPER + V",
    hl.dsp.exec_cmd("ssh-paste-image"),
    { description = "Universal paste (uploads images to SSH sessions)" }
)
hl.bind(
    "CTRL + V",
    hl.dsp.exec_cmd("ssh-paste-image ctrl-v"),
    { description = "Paste (uploads images to SSH sessions)" }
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
