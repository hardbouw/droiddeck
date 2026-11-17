#!/bin/sh
# Nautilus script: right-click › Scripts › Send to phone (DroidDeck)
# Installed to ~/.local/share/nautilus/scripts/ by linux/install.sh
IFS='
'
exec droiddeck --send $NAUTILUS_SCRIPT_SELECTED_FILE_PATHS
