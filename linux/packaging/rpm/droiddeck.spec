# DroidDeck for Fedora (x86_64). Built by scripts/build-rpm.sh from a staged install tree
# (dd_stage), the same files linux/install.sh puts in ~/.local, under /usr:
#   /usr/bin/droiddeck
#   /usr/share/applications/za.co.hbit.droiddeck.desktop
#   /usr/share/icons/hicolor/256x256/apps/za.co.hbit.droiddeck.png
#   /usr/share/droiddeck/platform-tools/   Google's adb (Apache 2.0)
#   /usr/share/droiddeck/scrcpy-server     scrcpy-server v5.0.1 (Apache 2.0)
#   /usr/share/droiddeck/send-to-phone.sh  the Nautilus script; each user copies it once (see %description)
%global debug_package %{nil}
%global _build_id_links none
# The binary is stripped by build-rpm.sh; the bundled platform-tools stay as Google ships them.
%global __os_install_post %{nil}
# platform-tools carries its own libc++ etc.: never offer or demand those as system libraries.
%global __provides_exclude_from ^%{_datadir}/droiddeck/.*$
%global __requires_exclude_from ^%{_datadir}/droiddeck/.*$

Name:           droiddeck
Version:        %{dd_version}
Release:        %{dd_release}%{?dist}
Summary:        Your Android phone on this computer: files, clipboard, photos, mirroring
License:        LicenseRef-Proprietary AND Apache-2.0
URL:            https://github.com/hardbouw/droiddeck
ExclusiveArch:  x86_64
# GTK 4, libadwaita and GStreamer come from the binary's own library requirements (rpm finds them).
# Loaded at run time, not linked: FUSE mount, MTP, and the H.264 parser, decoder and GTK 4 sink
# for mirroring (F22). h264parse is in plugins-bad-free; stock Fedora's libav has no H.264
# decoder, so openh264 comes first.
Recommends:     fuse3
Recommends:     libmtp
Recommends:     gstreamer1-plugin-gtk4
Recommends:     gstreamer1-plugins-bad-free
Recommends:     (gstreamer1-plugin-openh264 or gstreamer1-plugin-libav)
Recommends:     gstreamer1-plugins-good
Suggests:       v4l2loopback

%description
DroidDeck connects an Android phone over USB or the local network: files in Nautilus,
clipboard sync, photos, contacts, screen mirroring and the phone as a webcam.

It bundles Android SDK Platform-Tools (adb) and scrcpy-server in /usr/share/droiddeck.

Nautilus right-click › Scripts › "Send to phone (DroidDeck)" is per user; add it once with:
  install -Dm755 /usr/share/droiddeck/send-to-phone.sh ~/.local/share/nautilus/scripts/"Send to phone (DroidDeck)"

%install
cp -a %{dd_stage}/. %{buildroot}/

%files
%{_bindir}/droiddeck
%{_datadir}/applications/za.co.hbit.droiddeck.desktop
%{_datadir}/icons/hicolor/256x256/apps/za.co.hbit.droiddeck.png
%{_datadir}/droiddeck/
%{_datadir}/gnome-shell/extensions/droiddeck-clipboard@hbit.co.za/
%license %{_datadir}/licenses/droiddeck/

%changelog
* %{dd_date} DroidDeck - %{dd_version}-%{dd_release}
- DroidDeck for Fedora %{dd_version}
