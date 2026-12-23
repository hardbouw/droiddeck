# Windows

One .exe with everything in it (.NET, the core, Google's adb and scrcpy-server), for 64-bit Windows.
Nothing to install: put it anywhere and open it. It isn't signed, so Windows may show "Windows protected
your PC" the first time: choose **More info**, then **Run anyway**. When you pair the phone app, Windows
asks about the firewall: allow private networks.

It keeps its data in `%LOCALAPPDATA%\DroidDeck`. Built with `windows/build.sh`.
