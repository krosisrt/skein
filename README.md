# Skein

A desktop SSH client for macOS and Linux. Skein runs your system's `ssh` in a terminal, so
`~/.ssh/config`, your keys and your agent work as they do in a shell, and adds what a shell
lacks:

- A host list read from `~/.ssh/config` (and hosts kept in Skein only), with groups, colours
  and per-host settings; Quick connect for anything else.
- Tabs and split panes, several windows, and broadcast input to many tabs at once.
- Regex highlighting and triggers, macros (a bar of them, recorded or written), aliases, and a
  macro list.
- Files: browse, upload and download over SFTP, FTP and FTPS, beside a terminal or on their own.
- Tunnels on a host's own connection, and a log of every session's output.
- Passwords kept in the system's keychain only.

## Install

Download from the [latest release](https://github.com/krosisrt/skein/releases/latest). Each file
has its SHA-256 beside it (`SHA256SUMS` for the `.deb` and the AppImage). Skein needs OpenSSH 8.4
or later (`ssh -V`); macOS and current distributions have it.

**macOS 13 or later on Apple silicon**: open `Skein_<version>_aarch64.dmg` and drag Skein to
Applications. It is signed with a Developer ID and notarised by Apple, so it opens without a
warning. The `.manifest.json` beside it records the build, the signature and the notarisation.
The command line is `/Applications/Skein.app/Contents/MacOS/skein`. Skein then keeps itself up
to date: it looks for a new version once a day and installs it when you say so (Skein › Check
for Updates…; Settings › General › Updates turns the daily check off).

**Debian 12 or later, Ubuntu 24.04 or later** (x86_64): `sudo apt install ./Skein_<version>_amd64.deb`.
It brings WebKitGTK and `openssh-client`, and installs the command `skein` in `/usr/bin`.

**Other Linux desktops** (x86_64, glibc 2.36 or later): `Skein_<version>_amd64.AppImage`.
`chmod +x` it and run it. It carries WebKitGTK and its libraries; it takes from the system what
every desktop has (fonts, GL, X11 or Wayland) and the system's `ssh`.

Stored passwords use the Secret Service (GNOME Keyring, KWallet) on Linux and the Keychain on
macOS. Settings are in `~/.config/skein` (Linux) or `~/Library/Application Support/skein`
(macOS); logs are in the `logs` folder beside them on macOS and in `~/.local/share/skein/logs`
on Linux.

## macOS: privacy prompts

macOS treats what runs inside Skein's tabs as Skein's own doing, as it does for Terminal:

- **Local Network.** The first ssh to a host on your LAN asks "Allow Skein to find devices on
  local networks?". Until you allow it, such connections fail at once with "No route to host".
  Allow it, or change it later in System Settings › Privacy & Security › Local Network.
- **Documents, Desktop, Downloads.** If your shell's startup files (or a prompt theme) read a
  file in one of these folders, macOS asks when the first local tab opens. The shell waits,
  with no prompt drawn, until you answer.

Releases are signed with a Developer ID, so an answer you give here is kept across updates.

## Build from source

Rust (stable) and Node.js 20 or later. On Linux, WebKitGTK 4.1 and its development files:

```sh
sudo apt install build-essential pkg-config libwebkit2gtk-4.1-dev libgtk-3-dev \
  libsoup-3.0-dev libjavascriptcoregtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev \
  libxdo-dev libssl-dev
```

Then:

```sh
cd ui && npm ci && cd ..
./dev.sh                                  # a development build that reloads as you edit
ui/node_modules/.bin/tauri build          # a release build in target/release/bundle/
cargo test                                # the core's tests; the UI's: cd ui && npm test
```

## Licence

No licence has been chosen yet: all rights are reserved.
