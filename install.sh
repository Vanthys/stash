#!/bin/sh
# Installs Stash on Linux, or updates it:
#
#   curl -fsSL https://vanthys.github.io/stash/install.sh | sh
#
# On Arch and distros based on it, adds the Stash pacman repository and
# installs the package, with sudo. Elsewhere, installs the newest release to
# ~/.local/opt/stash, without root.
set -eu

site=https://vanthys.github.io/stash
releases=https://github.com/Vanthys/stash/releases
pacman_key=8CB7CA634F6B5FB640932CB90A9DA6B672B3FC15
app_id=com.vanthys.stash
tmp=

say() { printf '%s\n' "$*"; }
fail() { say "$*" >&2; exit 1; }
fetch() { curl -fsSL "$1" -o "$2" || fail "Could not download $1"; }
has() { command -v "$1" >/dev/null 2>&1; }

as_root() {
  if [ "$(id -u)" = 0 ]; then "$@"
  elif has sudo; then sudo "$@"
  else fail "This needs sudo, or run it as root."
  fi
}

# SteamOS is based on Arch, but its system can't be written to.
is_arch() {
  has pacman && [ -r /etc/os-release ] || return 1
  # shellcheck disable=SC1091
  ids=$(. /etc/os-release && echo " ${ID:-} ${ID_LIKE:-} ")
  case $ids in *" steamos "*) return 1 ;; *" arch "*) return 0 ;; *) return 1 ;; esac
}

install_arch() {
  tmp=$(mktemp -d)
  say "Adding the Stash repository to pacman."
  fetch "$releases/download/pacman/stash.asc" "$tmp/stash.asc"
  as_root pacman-key --add "$tmp/stash.asc"
  as_root pacman-key --lsign-key "$pacman_key"
  if ! pacman-conf --repo-list | grep -qx stash; then
    printf '\n[stash]\nSigLevel = Required\nServer = %s\n' "$releases/download/pacman" \
      | as_root tee -a /etc/pacman.conf >/dev/null
  fi
  say "Updating the system and installing Stash."
  # The script itself may be on stdin, so pacman asks on the terminal.
  if (: </dev/tty) 2>/dev/null; then
    as_root pacman -Syu --needed stash-notes-bin </dev/tty
  else
    as_root pacman -Syu --needed --noconfirm stash-notes-bin
  fi
  say "Stash is installed. Updates come with the rest of your system."
}

# The first value of a key in the manifest's Linux entry.
entry() {
  tr -d '\n' <"$tmp/manifest" | sed 's/.*"linux-x64" *: *{//' \
    | grep -o "\"$1\" *: *\"[^\"]*\"" | head -n 1 | sed 's/.*"\([^"]*\)"$/\1/'
}

# Stops if the new version can't run here, before it replaces a working one.
check_libraries() {
  missing=$(for f in "$1/stash" "$1"/lib/*.so; do
    LD_LIBRARY_PATH="$1/lib" ldd "$f" 2>&1 || true
  done | grep 'not found' | grep -v libjvm | sort -u || true)
  [ -n "$missing" ] || return 0
  case $missing in *GLIBC*) fail "This system is too old for Stash. It needs glibc 2.39, as in Ubuntu 24.04 or Debian 13." ;; esac
  say "Stash needs libraries that are missing here:" >&2
  say "$missing" | awk '{ print "  " $1 }' | sort -u >&2
  if has apt-get; then say "Try: sudo apt install libmpv2 libgtk-3-0t64 libsecret-1-0" >&2
  elif has dnf; then say "Try: sudo dnf install mpv-libs gtk3 libsecret" >&2
  elif has zypper; then say "Try: sudo zypper install libmpv2 libgtk-3-0 libsecret-1-0" >&2
  fi
  fail "Then run this again."
}

# The app keeps both up to date from its first start on.
add_to_menu() {
  data=${XDG_DATA_HOME:-$HOME/.local/share}
  icon=$data/icons/hicolor/512x512/apps/$app_id.png
  if [ ! -e "$icon" ]; then
    mkdir -p "${icon%/*}"
    cp "$1/data/flutter_assets/assets/icon/app/green.png" "$icon"
  fi
  menu=$data/applications/$app_id.desktop
  if [ -e "$menu" ] && ! grep -q '^X-Stash-Managed=true' "$menu"; then return; fi
  mkdir -p "${menu%/*}"
  cat >"$menu" <<END
[Desktop Entry]
Type=Application
Name=Stash
Comment=End-to-end encrypted personal sync for notes, links and files
Exec="$1/stash"
Icon=$app_id
StartupWMClass=$app_id
Terminal=false
Categories=Utility;
X-Stash-Managed=true
END
}

install_home() {
  dir=$HOME/.local/opt/stash
  link=$HOME/.local/bin/stash
  if [ -e "$dir" ] && [ ! -d "$dir/data/flutter_assets" ]; then
    fail "$dir exists and isn't Stash. Move it away first."
  fi
  mkdir -p "$HOME/.local/opt" "$HOME/.local/bin"
  # Next to the app, so moving it into place is a rename.
  tmp=$(mktemp -d "$HOME/.local/opt/.stash-XXXXXX")

  fetch "$site/stable/latest.json" "$tmp/latest.json"
  tr -d '\n' <"$tmp/latest.json" | sed 's/.*"manifest" *: *"\([^"]*\)".*/\1/' | base64 -d >"$tmp/manifest"
  url=$(entry url)
  case $url in "$releases/download/"*) ;; *) fail "There is no Linux release yet." ;; esac
  say "Downloading Stash $(entry version)."
  fetch "$url" "$tmp/stash.tar.gz"
  echo "$(entry sha256)  $tmp/stash.tar.gz" | sha256sum -c - >/dev/null 2>&1 \
    || fail "The download is damaged. Try again."
  tar xzf "$tmp/stash.tar.gz" -C "$tmp" --no-same-owner
  check_libraries "$tmp/stash"

  if [ -e "$dir" ]; then mv "$dir" "$tmp/old"; fi
  if ! mv "$tmp/stash" "$dir"; then
    if [ -e "$tmp/old" ]; then mv "$tmp/old" "$dir"; fi
    fail "Could not write to $dir."
  fi
  add_to_menu "$dir"
  say "Stash is installed in $dir and in your app menu. If it was open, restart it."
  if [ -e "$link" ] && [ "$(readlink "$link")" != "$dir/stash" ]; then
    say "$link is another program, so the command stash still starts that."
  else
    ln -sfn "$dir/stash" "$link"
  fi
  if [ -e "$dir/stash-update-helper" ]; then say "It installs its own updates."
  else say "To update, run this again."
  fi
}

# In a function, so a download that breaks off runs nothing.
main() {
  [ "$(uname -s)" = Linux ] || fail "This script is for Linux. See $site"
  [ "$(uname -m)" = x86_64 ] || fail "There are only builds for x86_64, not $(uname -m)."
  has curl || fail "This needs curl."
  trap 'if [ -n "$tmp" ]; then rm -rf "$tmp"; fi' EXIT
  trap 'exit 1' HUP INT TERM
  if is_arch; then install_arch; else install_home; fi
}

main
