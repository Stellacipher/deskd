# deskd on Any Distribution Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** deskd installs on Fedora, Debian, Ubuntu, Arch and openSUSE, offers only menus that can work, and updates with dnf5, apt, pacman or zypper.

**Architecture:** `install.sh` only checks and builds. The control panel's links name the programs they need. In `deskd-updates` a `Manager` enum with one file for each package manager replaces the dnf5 calls. One root helper finds the package manager itself, and also does automatic updates from a timer of our own.

**Tech Stack:** Rust as in the workspace, bash for the scripts, podman for tests by hand.

**Spec:** `docs/superpowers/specs/2026-12-28-any-distro-design.md`

## Global Constraints

- `install.sh` never installs packages or uses sudo. `scripts/install-updates.sh` is the only script that does things as root.
- Hyprland, Waybar and systemd stay required. No AUR, Snap, image-based systems or release upgrades.
- Arch and Tumbleweed always update all but the held. No automatic updates on Arch.
- `unattended-upgrades` is never changed.
- Automatic updates are off until the menu switches them on, or `dnf5-automatic.timer` was on when `install-updates.sh` ran.
- The helper refuses names that don't match its patterns, and exits with 90 if a hold fails, before installing anything.
- No new dependencies outside the workspace's. `deskd` must still not load GTK.
- Tests never run a real package manager, `pkexec` or `systemctl`. Containers are only for `scripts/test-distros.sh`.
- Work on a branch, `any-distro`. End commit messages with `Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>`.

**Change from the spec:** the helper gets a new name, `/usr/local/libexec/deskd-updates`. The arguments change from `dnf` to `system`, and an `update-holds` from before, or from someone's dotfiles, would refuse them. With a new name the menu says that it is missing instead.

## Review Focus

- deskd is updated but `install-updates.sh` isn't run again: updates are still listed, and installing says which script to run. Task 4.
- Debian's package lists are old, as only root can refresh them: the menu says how old they are. Task 5.
- A package asks a question while installing (a changed config file with apt): the update keeps the old file and doesn't hang. Task 5.
- `pacman.conf` already has the `Include`, or an `IgnorePkg` of the user's: there is one `Include` line, and the user's own holds show as held but can't be released from the menu. Task 6.
- Both apt and dnf5 are installed on Debian: apt is used. Task 4.

### Task 1: An installer without packages

**Files:** Modify `scripts/install.sh`, `README.md`. Create `scripts/install-updates.sh`.

**Interfaces:** Produces `scripts/install-updates.sh`, without arguments; Tasks 4, 6 and 7 add to it.

- [ ] **Step 1:** Start the branch with the uncommitted edits of both files, the spec and this plan. Commit: `Install fewer packages`, then `Plan for other distributions`.
- [ ] **Step 2:** Remove `--system` from `install.sh`. Any argument prints the usage and exits with 2. The errors for missing build files point to "Packages" in the README.
- [ ] **Step 3:** Move the root steps to `install-updates.sh`, unchanged for now. It explains what it will do, then uses sudo.
- [ ] **Step 4:** README: a table with the packages to build with, and those to run with, for the five distributions. Look each name up in its container (`dnf`, `apt-cache`, `pacman -Si`, `zypper se`); say so where `gtk4-layer-shell` isn't packaged.
- [ ] **Step 5:** `bash -n` both. Run the part of `install.sh` that checks, with and without the programs, as before. Expected: exit 0 and a note for each missing one.
- [ ] **Step 6:** Commit: `Install no packages`.

### Task 2: Leave out links that lead nowhere

**Files:** Modify `crates/deskd-control/src/lib.rs`, `crates/deskd-core/src/command.rs`. Test: in `deskd-control`, and its display test.

**Interfaces:** Produces `pub fn exists(program: &str) -> bool` in `deskd_core::command`, which searches `PATH` for an executable file. `Link` gets `needs: &'static [&'static str]`, of which one is enough; empty means nothing.

- [ ] **Step 1: Failing tests.** `links_need_their_programs`: for `fn offered(link: &Link, launcher: &str, exists: &dyn Fn(&str) -> bool) -> bool`, with nothing there `clamav`, `Notifications`, `updates` and `Apps` are false and `disk` is true. With only `apt-get`, `updates` is true. With only `clamscan`, `clamav` is true. `finds_programs_in_the_path`: an executable is found, a plain file and a folder aren't.
- [ ] **Step 2:** `cargo test -p deskd-control -p deskd-core` fails to compile.
- [ ] **Step 3: Implement.** Needs: `clamscan`; `swaync-client`; `dnf5`, `apt-get`, `pacman`, `zypper` or `flatpak`; the first word of the launcher. Fill the rows in `opened`, so that a change shows with the next opening.
- [ ] **Step 4:** Display test: open `control`, add a stand-in launcher named in `config.toml`, open again; `Apps` appears.
- [ ] **Step 5:** `ClamavMenu` says "Install ClamAV to scan" without `clamscan`, tested with its own function that takes `exists`.
- [ ] **Step 6:** Both tests pass, headless too. Commit: `Offer only what is installed`.

### Task 3: Other hardware and service names

**Files:** Modify `crates/deskd-system/src/stats.rs`, `crates/deskd-clamav/src/scan.rs` and `menu.rs`, `crates/deskd-power/src/menu/power.rs`.

- [ ] **Step 1: Failing tests.** `finds_the_sensor_by_name` also with `coretemp`, `zenpower` and `cpu_thermal`; `k10temp` wins over `cpu_thermal`; `nvme` is never used. `finds_the_update_service`: `fn service(exists: impl Fn(&str) -> bool) -> &'static str` gives `freshclam.service` only if that alone exists, else `clamav-freshclam.service`.
- [ ] **Step 2:** They fail. **Step 3:** Implement; ask `systemctl cat` whether a service exists. `NO_PROFILES` becomes "Profiles need tuned-ppd or power-profiles-daemon".
- [ ] **Step 4:** Tests of the three crates pass. Commit: `Work with more hardware and service names`.

### Task 4: dnf5 behind an interface

**Files:** Create `crates/deskd-updates/src/manager.rs` and `manager/dnf.rs`, `system/deskd-updates`. Delete `system/update-holds`. Modify `packages.rs`, `past.rs`, `install.rs`, `programs.rs`, `menu.rs`, `scripts/install-updates.sh`, `systemd/`.

**Interfaces:** Produces:
- `pub enum Manager { Dnf, Apt, Pacman, Zypper }`, with `pub fn find(root: &Path, exists: impl Fn(&str) -> bool) -> Option<Manager>`. It reads `ID`, then `ID_LIKE`, from `etc/os-release`; if that names none that exists, the first that exists.
- `Source::{System, Flatpak}`, with the words `system` and `flatpak`.
- On `Updates<P>`, which gets `manager: Option<Manager>`: `pending_system() -> Option<Pending>`, `held_system() -> BTreeSet<String>`, `last_change(since: i64) -> Option<Detail>`, `system_changes(id: &str) -> Vec<String>`, each a `match` that calls the manager's file.
- `Detail::System(String)`, written `system=ID`. `dnf=ID` is still read, for notifications from before.
- The helper: `ACTION SOURCE KEY…` as now. Its unit is `deskd-update.service`.

- [ ] **Step 1: Failing tests** for `find`: Fedora, Debian with both programs (`Apt`), Mint through `ID_LIKE="ubuntu debian"`, `opensuse-tumbleweed`, no `os-release`, nothing there. And `a_missing_helper_names_the_script`: the note has `scripts/install-updates.sh`.
- [ ] **Step 2:** They fail. **Step 3:** Move the dnf5 code to `manager/dnf.rs` without changing what it runs; rename in the existing tests only `dnf` to `system` where steps are given.
- [ ] **Step 4:** Without a manager, the menu offers only Flatpak. Without either it says "No supported package manager".
- [ ] **Step 5:** Helper: bash as now, with `find_manager` by the same rules, and a function per action.
- [ ] **Step 6:** All `deskd-updates` tests pass, headless too. Commit: `Prepare updates for other package managers`.

### Task 5: apt

**Files:** Create `manager/apt.rs`, `scripts/test-distros.sh`. Modify `system/deskd-updates`, `menu.rs`.

- [ ] **Step 1:** Save real output from Debian 12 and Ubuntu 24.04 containers in `crates/deskd-updates/tests/data/apt/`: `apt-get -s --ignore-hold upgrade`, `apt-mark showhold`, `/var/log/apt/history.log`.
- [ ] **Step 2: Failing tests** against it: each `Inst` line gives `name` and `name  NEW-VERSION`; held ones are marked; the last `Upgrade:` entry of the history gives its changes; names with `:arch` keep it.
- [ ] **Step 3: Implement.** Install: `apt-get update`, then `apt-get install -y --only-upgrade NAMES`, with `DEBIAN_FRONTEND=noninteractive` and dpkg's `--force-confdef --force-confold`. Holds: `apt-mark hold|unhold`. Its pattern for names: `^[a-z0-9][a-z0-9+.-]*(:[a-z0-9-]+)?$`.
- [ ] **Step 4:** The menu shows "Package lists are N days old" if the newest file in `/var/lib/apt/lists` is over 2 days old. Test with a folder in `root`.
- [ ] **Step 5:** `test-distros.sh NAME` runs the helper in a container with a stand-in `systemd-run`: hold one package, install another, check both versions, release. It passes for `debian` and `ubuntu`.
- [ ] **Step 6:** Commit: `Update with apt`.

### Task 6: pacman, then zypper

**Files:** Create `manager/pacman.rs`, `manager/zypper.rs`. Modify `system/deskd-updates`, `scripts/install-updates.sh`, `scripts/test-distros.sh`, `menu.rs`.

**Interfaces:** Produces `Manager::updates_all(root: &Path) -> bool`: true for pacman, and for zypper if `ID` is `opensuse-tumbleweed`.

- [ ] **Step 1: pacman, failing tests** with saved output: `checkupdates` plus `pacman -Qu --dbpath DB` give `name  NEW-VERSION`, with `[ignored]` as held; `pacman-conf IgnorePkg` lists holds; `/var/log/pacman.log` gives the last upgrade's changes.
- [ ] **Step 2: Implement.** `CHECKUPDATES_DB` is a folder in deskd's cache. The helper alone writes `/etc/pacman.d/deskd-holds.conf`, in one step, and installs with `pacman -Syu --noconfirm`. A hold that isn't in that file can't be released: the row says "held in pacman.conf". Without `checkupdates` the menu says "Install pacman-contrib to check for updates".
- [ ] **Step 3:** `install-updates.sh` creates the file, backs up `pacman.conf` and adds the `Include` below `[options]`, once. Test in the container: run it twice, one line.
- [ ] **Step 4:** With `updates_all`, the menu says "Updates everything that isn't held. Holding packages for long can break others here". Commit: `Update with pacman`.
- [ ] **Step 5: zypper.** First settle the open question in a Leap container with a package downgraded: does `list-updates` show locked ones? If not, compare `zypper --xmlout search -s` for the locked names. Write the answer into the spec.
- [ ] **Step 6:** Failing tests with that output, then implement: `zypper --non-interactive update NAMES`, or `dup` on Tumbleweed; `addlock`, `removelock`; history from `/var/log/zypp/history`, and if users can't read it, the log of the update.
- [ ] **Step 7:** `test-distros.sh` passes for `arch`, `leap` and `tumbleweed`. Commit: `Update with zypper`.

### Task 7: Automatic updates of our own

**Files:** Create `system/deskd-updates.service`, `system/deskd-updates.timer`. Delete `system/automatic-updates.conf`, `system/dnf-automatic.conf`. Modify the helper, `scripts/install-updates.sh`, `packages.rs`, `report.rs`, `menu.rs`, `systemd/update-notify.path`, README.

**Interfaces:** The helper's `automatic` argument updates all that isn't held, then Flatpaks. It writes `/var/lib/deskd-updates/system.log` and `flatpak.log`, each the program's output and a last line `exit status: N`, readable by all, put in place in one step.

- [ ] **Step 1: Failing tests** in `report.rs`: a failed system update is critical and leads to its log; one that changed something says "System updated" and leads to the changes; one that changed nothing says nothing; each is told once.
- [ ] **Step 2:** Implement, with one `describe` for both. The timer runs daily, `Persistent=true`, with a random delay of an hour. The menu's switch enables `deskd-updates.timer`; with pacman there is no switch.
- [ ] **Step 3:** If `apt-daily-upgrade.timer` is on and `unattended-upgrade` exists, the menu says "Debian's own automatic updates are on too". Display test with stand-ins.
- [ ] **Step 4:** `install-updates.sh` moves from `dnf5-automatic`: if its timer is on, switch on ours, then that one off. Remove `/etc/systemd/system/dnf5-automatic.service.d/automatic-updates.conf` only if it is the file deskd installed. `/etc/dnf/automatic.conf` stays. Test in a Fedora container with a stand-in `systemctl`.
- [ ] **Step 5:** `test-distros.sh` also runs `automatic`, with one package held, on all but Arch. Commit: `Bring automatic updates of our own`.

### Task 8: The whole

- [ ] **Step 1:** Full tests, headless tests and clippy with `-D warnings` pass.
- [ ] **Step 2:** `cargo build` in a container of each distribution, with exactly the README's packages, one at a time so that the computer stays usable. Correct the table.
- [ ] **Step 3:** One review of the branch by a fresh reviewer; fix what matters, test first.
- [ ] **Step 4:** Report. Installing on the desktop, `install-updates.sh` and merging are Jake's to decide.
