# deskd on any distribution

Status: approved on 2026-12-28.

## Why

deskd is meant for others too, but `install.sh --system` only works on Fedora, updates only
know dnf5, and menus whose program is missing are still offered and then fail.

## Goals

- deskd installs and runs on Fedora, Debian, Ubuntu, Arch and openSUSE.
- The updates menu lists, holds and installs updates with dnf5, apt, pacman or zypper, and
  Flatpak next to each.
- A menu that can't work here isn't offered.
- Nothing changes for a Fedora user who has it all, except what runs automatic updates.

## Non-goals

- Desktops without Hyprland, Waybar or systemd. The README says that they are needed.
- The AUR, Snap, and systems that update as an image (Silverblue, NixOS). There the updates
  menu shows only Flatpak, or isn't offered.
- Upgrades to a new release of a distribution.
- The Lua files that the keybinds, display and pointer menus need. They come right after
  this, with a design of their own.

## Approaches

1. **Detect what is there; updates only with dnf5.** Smallest, but no updates elsewhere.
2. **The same, and updates with each package manager (picked).** More code, and each one
   needs tests against the real program.
3. **Only fix the installer.** Leaves menus that don't work.

PackageKit would be one interface for all, but its support for holding packages differs
between distributions, and holds are what this menu is about.

## Design

**Installing.** `install.sh` installs no packages and never asks for sudo. It stops if
something to build with is missing, and names other missing programs with what they are for.
The README lists the packages for each distribution. `--system` is gone.

A new `scripts/install-updates.sh` does the optional part that needs root. Without it the
updates menu still lists updates, and says to run it when asked to install or hold.

**Menus.** A menu can say what it needs, such as `clamscan`. The control panel and Settings
look each time they open, and leave out links whose need isn't met. `deskd open NAME` still
opens it, with a line that names what is missing. Notifications needs `swaync-client`, Apps
the launcher, and Updates a known package manager or Flatpak.

**Updates.** One type per package manager, behind a trait: what is pending, what is held, what
an earlier update changed. The first whose program exists is used, by `ID` and `ID_LIKE` in
`/etc/os-release` if there are several.

| | Pending | Holds | Install |
|---|---|---|---|
| dnf5 | as now | versionlock, as now | as now |
| apt | `apt-get -s --ignore-hold upgrade` | `apt-mark` | `apt-get install --only-upgrade NAMES` |
| pacman | `checkupdates`, and its database for held ones | `IgnorePkg` in a file of our own | `pacman -Syu`, all but the held |
| zypper | `zypper list-updates -a` | `zypper addlock` | `zypper update NAMES`; Tumbleweed: `zypper dup` |

Arch and Tumbleweed don't support updating only some packages. There it always updates all
but the held. That fits the menu, where what isn't ticked is held. The menu warns
about holds on these two.

pacman's holds are in `/etc/pacman.d/deskd-holds.conf`. `install-updates.sh` adds one `Include`
line for it to `/etc/pacman.conf`, after a backup, so that updates from a terminal keep to them.

**The root helper.** `update-holds` becomes `deskd-updates`, still one short script with the same arguments, except that
`dnf` becomes `system`. It finds the package manager itself and still refuses names that look
wrong. Installs still run as a system service that outlives the session.

**Automatic updates.** Today `dnf5-automatic` does them and deskd reads its text. Instead, deskd
brings its own system timer, `deskd-updates.timer`, which runs the helper once a day for all
that isn't held, then Flatpak. It writes one result in a format of ours. Off until the menu
switches it on.

- `install-updates.sh` switches it on in place of `dnf5-automatic.timer` if that was on and
  set to install everything, and removes the drop-in that deskd added to it.
- Not offered on Arch, which wants someone to watch its updates.
- Debian's own `unattended-upgrades` is left alone. If it is on, the menu says so.

**Other hardware and programs.** The CPU's temperature also comes from `coretemp` (Intel),
`zenpower` and `cpu_thermal` (ARM). ClamAV's update service is whichever of
`clamav-freshclam.service` and `freshclam.service` exists. The message about power profiles
names both `tuned-ppd` and `power-profiles-daemon`.

## Checked on 2026-12-28, in containers

- apt (Debian 12, Ubuntu 24.04): any user can list pending and held packages. Its history
  is readable too.
- pacman: `checkupdates` leaves held packages out, but `pacman -Qu` with its database lists
  them. The `Include` works. `checkupdates` comes from `pacman-contrib` and needs `fakeroot`.
- zypper (Leap 15.6): any user can read the locks. `list-updates` leaves out locked packages,
  but with `-a` it lists them and marks them with an `l`.

## Tests

- Each package manager: parsing of real output, saved from a container.
- `scripts/test-distros.sh` runs the helper in containers with podman: hold, install the
  rest, release. By hand, as it needs the network.
- Links appear and disappear with their programs, and a menu opened anyway says what's missing.
- `install.sh` builds in a container of each distribution. Hyprland itself isn't tested there.

## Order

Each step works by itself and gets its own commits.

1. The installer, menus that hide, and other hardware.
2. dnf5 behind the trait, without a change for users.
3. apt, then pacman, then zypper.
4. Automatic updates.
