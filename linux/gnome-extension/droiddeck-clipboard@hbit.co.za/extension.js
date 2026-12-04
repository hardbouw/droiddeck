// DroidDeck clipboard relay for GNOME Shell (Wayland).
//
// GNOME on Wayland only lets the focused app read or set the clipboard, so
// DroidDeck can't sync in the background on its own. This extension runs in
// the shell, which may:
//   desktop → phone: on each clipboard owner change it reads the text and
//     activates DroidDeck's "desktop-clip" action over D-Bus (org.gtk.Actions).
//   phone → desktop: DroidDeck emits za.co.hbit.droiddeck.Clipboard.PhoneClip(s)
//     on the session bus; the extension puts that text on the clipboard.
// Text only. Password-manager copies and copied files are skipped. Nothing
// leaves the computer here; DroidDeck does the rest over its own link.

import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';
import St from 'gi://St';
import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';

const APP_ID = 'za.co.hbit.droiddeck';
const APP_PATH = '/za/co/hbit/droiddeck';
const IFACE = 'za.co.hbit.droiddeck.Clipboard';
// Password managers (KeePassXC and others) and file copies in Nautilus.
const SKIP_MIMES = ['x-kde-passwordManagerHint', 'text/uri-list', 'x-special/gnome-copied-files'];

export default class DroidDeckClipboard extends Extension {
    enable() {
        this._fromPhone = null;
        this._selection = global.display.get_selection();
        this._ownerId = this._selection.connect('owner-changed', (_sel, type, source) => {
            if (type !== Meta.SelectionType.SELECTION_CLIPBOARD || !source)
                return;
            const mimes = source.get_mimetypes();
            if (mimes.some(m => SKIP_MIMES.includes(m)))
                return;
            St.Clipboard.get_default().get_text(St.ClipboardType.CLIPBOARD, (_cb, text) => {
                if (!text)
                    return;
                if (text === this._fromPhone) {
                    // Our own write of a phone clip.
                    this._fromPhone = null;
                    return;
                }
                this._fromPhone = null;
                this._activate('desktop-clip', text);
            });
        });
        this._signalId = Gio.DBus.session.signal_subscribe(
            APP_ID, IFACE, 'PhoneClip', APP_PATH, null, Gio.DBusSignalFlags.NONE,
            (_conn, _sender, _path, _iface, _signal, params) => {
                const [text] = params.deepUnpack();
                if (!text)
                    return;
                this._fromPhone = text;
                St.Clipboard.get_default().set_text(St.ClipboardType.CLIPBOARD, text);
            });
        // Tell DroidDeck the relay is on whenever it starts (or is already running).
        this._watchId = Gio.bus_watch_name(Gio.BusType.SESSION, APP_ID, Gio.BusNameWatcherFlags.NONE,
            () => this._activate('clip-relay', 'on'), null);
    }

    disable() {
        if (this._ownerId) {
            this._selection.disconnect(this._ownerId);
            this._ownerId = 0;
        }
        if (this._signalId) {
            Gio.DBus.session.signal_unsubscribe(this._signalId);
            this._signalId = 0;
        }
        if (this._watchId) {
            Gio.bus_unwatch_name(this._watchId);
            this._watchId = 0;
        }
        this._activate('clip-relay', 'off');
        this._selection = null;
        this._fromPhone = null;
    }

    _activate(action, text) {
        // NO_AUTO_START: copies while DroidDeck isn't running are simply not synced.
        Gio.DBus.session.call(
            APP_ID, APP_PATH, 'org.gtk.Actions', 'Activate',
            new GLib.Variant('(sava{sv})', [action, [new GLib.Variant('s', text)], {}]),
            null, Gio.DBusCallFlags.NO_AUTO_START, 3000, null,
            (conn, res) => {
                try {
                    conn.call_finish(res);
                } catch (_e) {
                    // DroidDeck isn't running.
                }
            });
    }
}
