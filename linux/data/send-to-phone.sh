#!/bin/sh
# Nautilus script: right-click › Scripts › Send to phone (DroidDeck)
# Installed to ~/.local/share/nautilus/scripts/ by linux/install.sh
# One path per line; no globbing, so names with * ? [ stay as they are (F23).
set -f
IFS='
'
exec droiddeck --send $NAUTILUS_SCRIPT_SELECTED_FILE_PATHS
