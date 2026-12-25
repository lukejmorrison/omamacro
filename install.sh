#!/bin/bash

# Build omamacro and put it in place. Nothing here starts it for the first
# time or turns it on at login.
#
#   ./install.sh            the omamacro command and its service file
#   ./install.sh --plugin   also link the Omarchy plugin and put it on the bar

set -euo pipefail
cd "$(dirname "$(realpath "$0")")"

cargo build --release
install -Dm755 target/release/omamacro "$HOME/.local/bin/omamacro"
install -Dm644 contrib/omamacro.service "$HOME/.config/systemd/user/omamacro.service"
systemctl --user daemon-reload
# Move a copy that already runs as a service to the new build.
systemctl --user try-restart omamacro.service
echo "Installed omamacro. Try it with: omamacro run"

if [[ ${1:-} == "--plugin" ]]; then
  omarchy plugin validate "$PWD/plugin"
  ln -sfn "$PWD/plugin" "$HOME/.config/omarchy/plugins/wizwam.omamacro"
  # The shell takes a moment to notice a new plugin folder.
  for _ in {1..20}; do
    omarchy plugin list | grep -q '^wizwam\.omamacro ' && break
    sleep 0.5
  done
  omarchy bar put wizwam.omamacro --section right
  echo "The Omamacro icon is on the bar."
fi
