-- Copy / Paste
hl.bind(
    "SUPER + C",
    hl.dsp.send_shortcut({ mods = "CTRL", key = "Insert", window = "activewindow" }),
    { description = "Universal copy" }
)
hl.bind(
    "SUPER + V",
    hl.dsp.send_shortcut({ mods = "SHIFT", key = "Insert", window = "activewindow" }),
    { description = "Universal paste" }
)
hl.bind(
    "SUPER + SHIFT + V",
    hl.dsp.exec_cmd("ssh-paste-image"),
    { description = "Paste clipboard image into a remote agent over SSH" }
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
