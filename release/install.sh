#!/bin/sh
# Install the latest Skeinboard on macOS or Linux:
#
#   curl -fsSL https://github.com/AgentEnder/skeinboard/releases/latest/download/install.sh | sh
#
# SKBD_VERSION=0.1.0 picks a release, and SKBD_INSTALL_DIR the folder the app goes in.
set -eu

fail() {
  echo "skeinboard: $*" >&2
  exit 1
}

# Everything runs from here, so a download cut short runs nothing.
main() {
  case "$(uname -s)" in
    Darwin) system=apple-darwin ;;
    Linux) system=unknown-linux-gnu ;;
    *) fail "there is no build for $(uname -s)" ;;
  esac
  case "$(uname -m)" in
    arm64 | aarch64) cpu=aarch64 ;;
    x86_64 | amd64) cpu=x86_64 ;;
    *) fail "there is no build for $(uname -m)" ;;
  esac
  archive="skeinboard-$cpu-$system.tar.gz"

  releases=https://github.com/AgentEnder/skeinboard/releases
  if [ -n "${SKBD_RELEASE_URL:-}" ]; then
    from=$SKBD_RELEASE_URL
  elif [ -n "${SKBD_VERSION:-}" ]; then
    from="$releases/download/v${SKBD_VERSION#v}"
  else
    from="$releases/latest/download"
  fi

  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp"' EXIT
  echo "downloading $archive"
  curl -fsSL "$from/$archive" -o "$tmp/$archive" || fail "could not download $from/$archive"
  curl -fsSL "$from/SHA256SUMS" -o "$tmp/SHA256SUMS" || fail "could not download $from/SHA256SUMS"
  want=$(awk -v name="$archive" '$2 == name { print $1 }' "$tmp/SHA256SUMS")
  [ -n "$want" ] && [ "$want" = "$(sum_of "$tmp/$archive")" ] || fail "$archive does not match its checksum"
  tar -xzf "$tmp/$archive" -C "$tmp"

  if [ "$system" = apple-darwin ]; then
    apps=/Applications
    [ -w "$apps" ] || apps="$HOME/Applications"
    name=Skeinboard.app
    programs=Contents/MacOS
  else
    apps="${XDG_DATA_HOME:-$HOME/.local/share}"
    name=Skeinboard
    programs=.
  fi
  apps="${SKBD_INSTALL_DIR:-$apps}"
  mkdir -p "$apps"
  app="$(cd "$apps" && pwd)/$name"
  # The copy goes beside the old one first, so the old one is whole until the new one is.
  rm -rf "$app.new"
  cp -R "$tmp/$name" "$app.new"
  rm -rf "$app"
  mv "$app.new" "$app"
  echo "installed $app"

  bin="$HOME/.local/bin"
  mkdir -p "$bin"
  ln -sfn "$app/$programs/skbd" "$bin/skbd"
  echo "linked $bin/skbd"

  [ "$system" = apple-darwin ] || on_linux
  case ":$PATH:" in
    *":$bin:"*) ;;
    *) echo "add $bin to your PATH to run skbd from anywhere" ;;
  esac
}

sum_of() {
  if command -v sha256sum > /dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d ' ' -f 1
}

# The desktop's menu entry names the folder the app is in now.
on_linux() {
  menu="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
  mkdir -p "$menu"
  sed -e "s|^Exec=.*|Exec=\"$app/skeinboard\"|" -e "s|^Icon=.*|Icon=$app/icon.svg|" \
    "$app/dev.skeinboard.app.desktop" > "$menu/dev.skeinboard.app.desktop"
  missing=$(ldd "$app/skeinboard" | awk '/not found/ { print "  " $1 }' | sort -u)
  [ -z "$missing" ] || printf 'the board needs these libraries, which your package manager has:\n%s\n' "$missing"
}

main
