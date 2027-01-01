# Gaming mode

`gamer-mode on` temporarily stops the desktop bar, search/clipboard providers,
wallpaper daemon, break reminders and Taildrop receiver when they are running.
It also stops the managed background Chromium service if Hyprland confirms that
no Chromium windows are open. `gamer-mode on --close-browser` explicitly permits
closing that service with open browser windows: save browser work first.
Apps launched outside the managed browser service remain yours to close.

`gamer-mode off` restores only services that were running before entry.
`gamer-mode status` lists the stopped services. The desktop Trigger → Toggle →
Gaming mode entry uses `gamer-mode toggle --keep-menu`, keeping the bar and search
available so the same menu can turn gaming mode off again. This menu action
preserves open browser windows. The bar and its app launcher are unavailable during gaming mode. Keep a terminal
open to run `gamer-mode off`. Shortcuts that explicitly start services can bring
them back; avoid those while gaming. A reboot also clears the mode. If restoration fails,
run `off` again; the remaining state is retained for retries.

On installed NixOS hosts, the toggle also stops Tailscale, idle Docker (including
its container daemon), printing and the idle firmware updater. Docker stays on
if containers are running or cannot be inspected. Printing stays on with queued
jobs; firmware services stay on during a refresh or when the updater is busy.
Temporary systemd conditions prevent socket, timer and D-Bus activation while
gaming. Turning the mode off removes these guards and restores only previously
active units. The printer applet is also stopped and restored. Existing gaming
sessions can include newly installed system support by running `gamer-mode on`.
Stopping Tailscale disconnects tailnet access for the duration of gaming mode.

Sound, keyboard input, ordinary networking, locking and notifications stay available.
Open editors, terminals, Discord, Steam and games are preserved. No applications
are frozen (freezing does not release their RAM), no caches are flushed, and no
other system services or CPU power settings are changed. Linux automatically reclaims
filesystem cache when games need memory; the command reports **available** RAM,
including reclaimable cache. Savings depend on what was running.

The launcher is deployed on both NixOS hosts through the shared Home Manager
Stow manifest, with Python and systemd supplied by the workstation configuration.
On other distributions use the `bin` Stow package with Python 3 and systemd.
