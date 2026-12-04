//! English and Afrikaans UI strings for the Fedora app (the Mac app uses
//! Localizable.strings with the same keys). Language follows LANG/LC_ALL or
//! the `language` setting ("en" / "af").

use std::sync::RwLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Lang {
    En,
    Af,
}

static LANG: RwLock<Lang> = RwLock::new(Lang::En);

pub fn detect_from_env() -> Lang {
    for var in ["LC_ALL", "LC_MESSAGES", "LANG", "LANGUAGE"] {
        if let Ok(v) = std::env::var(var) {
            if v.starts_with("af") {
                return Lang::Af;
            }
            if !v.is_empty() {
                return Lang::En;
            }
        }
    }
    Lang::En
}

pub fn set_lang(l: Lang) {
    *LANG.write().unwrap() = l;
}

pub fn lang() -> Lang {
    *LANG.read().unwrap()
}

/// (key, English, Afrikaans)
pub const STRINGS: &[(&str, &str, &str)] = &[
    ("app.name", "DroidDeck", "DroidDeck"),
    // Fedora app strings (WP10, F25), 2026-12-04.
    ("app.tagline", "Your phone, connected.", "Jou foon, gekoppel."),
    ("nav.workspace", "Workspace", "Werkruimte"),
    ("nav.phone", "Phone", "Foon"),
    ("nav.tools", "Tools", "Gereedskap"),
    ("nav.preferences", "Preferences", "Voorkeure"),
    ("label.phone_picker", "Choose the phone", "Kies die foon"),
    ("action.add", "Add", "Voeg by"),
    ("action.back", "Back", "Terug"),
    ("action.forward", "Forward", "Vorentoe"),
    ("action.up", "Up", "Op"),
    ("action.connect", "Connect", "Koppel"),
    ("action.continue", "Continue", "Gaan voort"),
    ("action.pair_again", "Pair again", "Koppel weer"),
    ("action.reconnect", "Reconnect now", "Herkoppel nou"),
    ("action.save_copy", "Save a copy", "Stoor 'n kopie"),
    ("action.screenshot", "Screenshot", "Skermskoot"),
    ("action.stop", "Stop", "Stop"),
    ("action.turn_on", "Turn on", "Skakel aan"),
    ("action.unpair", "Unpair", "Ontkoppel"),
    ("label.activity_log", "Activity log", "Aktiwiteitslog"),
    ("label.app", "app", "toep"),
    ("label.cert", "cert", "sert."),
    ("label.connected_via", "Connected via", "Gekoppel via"),
    ("label.desktop_cert", "Desktop certificate", "Rekenaarsertifikaat"),
    ("label.files", "files", "lêers"),
    ("label.free", "free", "vry"),
    ("label.free_of", "free of", "vry van"),
    ("label.history", "History", "Geskiedenis"),
    ("label.image", "image", "prent"),
    ("label.items", "items", "items"),
    ("label.link_error", "Link problem", "Skakelprobleem"),
    ("label.link_wifi", "Link (Wi-Fi)", "Skakel (Wi-Fi)"),
    ("label.queue", "Queue", "Tou"),
    ("label.serial", "Serial", "Reeksnommer"),
    ("label.storage", "Storage", "Berging"),
    ("label.system", "System", "Stelsel"),
    ("label.this_computer", "This computer", "Hierdie rekenaar"),
    ("label.will_install", "Install", "Installeer"),
    ("label.will_send", "Send", "Stuur"),
    ("label.wireless_adb", "Wireless adb", "Draadlose adb"),
    ("state.queued", "Queued", "In die tou"),
    ("state.done", "Done", "Klaar"),
    ("state.failed", "Failed", "Misluk"),
    ("state.cancelled", "Cancelled", "Gekanselleer"),
    ("msg.bg_title", "DroidDeck is still running", "DroidDeck loop steeds"),
    ("msg.bg_body", "Clipboard sync and the phone link keep working in the background. Quit from the menu (Ctrl+Q).", "Knipbordsinkronisering en die foonskakel werk in die agtergrond voort. Sluit af in die kieslys (Ctrl+Q)."),
    ("msg.clip_no_text", "The clipboard has no text", "Die knipbord het geen teks nie"),
    ("msg.confirm_open", "Send to your phone?", "Na jou foon stuur?"),
    ("msg.editing", "editing; saves go back to the phone", "word geredigeer; stoor gaan terug na die foon"),
    ("msg.installing", "Installing", "Installeer tans"),
    ("msg.mounted_at", "Mounted at", "Gekoppel by"),
    ("msg.open_failed", "Couldn't open the file manager", "Kon nie die lêerbestuurder oopmaak nie"),
    ("msg.received", "Received", "Ontvang"),
    ("msg.received_from", "Received from", "Ontvang van"),
    ("msg.reconnecting", "Reconnecting…", "Herkoppel tans…"),
    ("msg.restart_language", "Restart DroidDeck to apply the language", "Herbegin DroidDeck om die taal toe te pas"),
    ("msg.saved", "Saved", "Gestoor"),
    ("msg.start_failed", "DroidDeck couldn't start", "DroidDeck kon nie begin nie"),
    ("msg.text_only", "DroidDeck syncs text only", "DroidDeck sinkroniseer net teks"),
    ("msg.transfer_failed", "Transfer failed", "Oordrag het misluk"),
    ("msg.uninstalled", "Uninstalled", "Verwyder"),
    ("msg.unpair_body", "The phone can't connect to this computer any more until you pair again.", "Die foon kan nie meer aan hierdie rekenaar koppel voordat julle weer gekoppel word nie."),
    ("devices.hero_title", "Bring your devices together", "Bring jou toestelle saam"),
    ("devices.hero_body", "Move files, share your clipboard, and bring your phone screen to your desktop.", "Skuif lêers, deel jou knipbord en bring jou foon se skerm na jou rekenaar."),
    ("devices.heading", "Your devices", "Jou toestelle"),
    ("devices.empty_title", "Connect your phone", "Koppel jou foon"),
    ("devices.empty_body", "Connect your Android phone with a USB cable, unlock it, and approve the connection prompt. To go wireless, open your device details after connecting over USB and pair the companion app.", "Koppel jou Android-foon met 'n USB-kabel, ontsluit dit en keur die verbindingsvraag goed. Om draadloos te werk, maak ná die USB-verbinding jou toestel se besonderhede oop en koppel die DroidDeck-toep."),
    ("clip.hint_on", "Background sync is on (DroidDeck GNOME extension).", "Agtergrondsinkronisering is aan (DroidDeck GNOME-uitbreiding)."),
    ("clip.hint_off", "GNOME on Wayland only lets the focused app use the clipboard. Turn on the DroidDeck clipboard extension (Settings) to sync in the background; until then it syncs when DroidDeck's window gets focus.", "GNOME op Wayland laat net die toep in fokus die knipbord gebruik. Skakel die DroidDeck-knipborduitbreiding aan (Instellings) om in die agtergrond te sinkroniseer; tot dan sinkroniseer dit wanneer DroidDeck se venster fokus kry."),
    ("photos.info", "Import copies to this computer and skips files already there. Nothing is deleted from the phone.", "Invoer kopieer na hierdie rekenaar en slaan lêers oor wat reeds hier is. Niks word van die foon geskrap nie."),
    ("photos.on_computer", "Already on this computer", "Reeds op hierdie rekenaar"),
    ("photos.on_computer_count", "on this computer", "op hierdie rekenaar"),
    ("photos.all_imported", "Everything here is already on this computer", "Alles hier is reeds op hierdie rekenaar"),
    ("photos.importing", "Importing", "Voer tans in"),
    ("photos.cant_show", "Can't show this format (HEIC needs a gdk-pixbuf loader). Use “Save a copy”.", "Kan nie hierdie formaat wys nie (HEIC het 'n gdk-pixbuf-laaier nodig). Gebruik “Stoor 'n kopie”."),
    ("photos.copy_failed", "Couldn't copy this from the phone", "Kon nie dit van die foon kopieer nie"),
    ("apps.uninstall_body", "removed for the phone's main user only, together with its data.", "word net vir die foon se hoofgebruiker verwyder, saam met sy data."),
    ("contacts.export", "Export .vcf", "Voer .vcf uit"),
    ("contacts.exported", "Contacts exported", "Kontakte uitgevoer"),
    ("contacts.copy_number", "Copy number", "Kopieer nommer"),
    ("contacts.count", "contacts", "kontakte"),
    ("contacts.loading", "Loading contacts", "Laai kontakte"),
    ("contacts.need_link", "Contacts come over the companion link: pair the phone and allow Contacts in the DroidDeck app", "Kontakte kom oor die foonskakel: koppel die foon en laat Kontakte toe in die DroidDeck-toep"),
    ("speed.intro", "Upload then download of random data, plus 7 round trips for latency. 1 MB/s = 8 Mbit/s.", "Oplaai en dan aflaai van lukrake data, plus 7 heen-en-weer-rondtes vir vertraging. 1 MB/s = 8 Mbit/s."),
    ("speed.label_hint", "Label (cable or network name)", "Etiket (kabel- of netwerknaam)"),
    ("speed.run", "Run speed test", "Toets spoed"),
    ("speed.no_route", "No connection to test yet: press Refresh", "Nog geen verbinding om te toets nie: druk Verfris"),
    ("sync.phone_to_computer", "Phone → computer (import)", "Foon → rekenaar (invoer)"),
    ("sync.computer_to_phone", "Computer → phone", "Rekenaar → foon"),
    ("sync.two_way", "Two-way", "Tweerigting"),
    ("sync.auto", "Auto", "Outomaties"),
    ("sync.auto_every", "auto every 5 min", "outomaties elke 5 min"),
    ("sync.computer_folder", "Computer folder", "Rekenaarvouer"),
    ("sync.bad_local", "Choose an existing folder on this computer", "Kies 'n bestaande vouer op hierdie rekenaar"),
    ("sync.bad_remote", "The phone folder must start with /", "Die foonvouer moet met / begin"),
    ("sync.copy_to_phone", "Copy to phone", "Kopieer na foon"),
    ("sync.copy_to_computer", "Copy to computer", "Kopieer na rekenaar"),
    ("sync.delete_on_phone", "Delete on phone", "Skrap op foon"),
    ("sync.delete_on_computer", "Delete on computer", "Skrap op rekenaar"),
    ("sync.conflict", "Conflict (keep both)", "Konflik (hou albei)"),
    ("sync.in_sync", "Already in sync", "Reeds gesinkroniseer"),
    ("sync.syncing", "Syncing", "Sinkroniseer tans"),
    ("sync.done", "Sync done", "Sinkronisering klaar"),
    ("settings.general", "General", "Algemeen"),
    ("settings.ext_title", "Background clipboard sync (GNOME extension)", "Knipbordsinkronisering in die agtergrond (GNOME-uitbreiding)"),
    ("settings.ext_on", "On", "Aan"),
    ("settings.ext_off", "Off. Turn it on, then log out and back in once if GNOME doesn't see it yet.", "Af. Skakel dit aan en meld een keer af en weer aan as GNOME dit nog nie sien nie."),
    ("settings.ext_turned_on", "Clipboard extension turned on", "Knipborduitbreiding aangeskakel"),
    ("settings.ext_relogin", "log out and back in once, then try again", "meld een keer af en weer aan en probeer dan weer"),
    ("settings.login", "Start DroidDeck at login", "Begin DroidDeck by aanmelding"),
    ("settings.login_sub", "Runs in the background; open the window from Activities", "Loop in die agtergrond; maak die venster oop vanuit Aktiwiteite"),
    ("settings.wifi_desc", "Phone: Developer options › Wireless debugging › Pair device with pairing code", "Foon: Ontwikkelaaropsies › Draadlose ontfouting › Koppel toestel met koppelkode"),
    ("settings.fallback", "Switch to Wi-Fi automatically when USB is unplugged", "Skakel outomaties na Wi-Fi wanneer USB uitgeprop word"),
    ("settings.fallback_sub", "While on USB, adb over Wi-Fi (port 5555) is turned on; lasts until the phone restarts", "Terwyl op USB word adb oor Wi-Fi (poort 5555) aangeskakel; dit hou tot die foon herbegin"),
    ("settings.pair_code", "Pairing code (for Pair)", "Koppelkode (vir Koppel)"),
    ("settings.no_wireless", "No wireless phones found", "Geen draadlose fone gevind nie"),
    ("settings.mtp", "MTP devices", "MTP-toestelle"),
    ("settings.mtp_found", "libmtp found", "libmtp gevind"),
    ("settings.mtp_missing", "libmtp not installed (sudo dnf install libmtp)", "libmtp nie geïnstalleer nie (sudo dnf install libmtp)"),
    ("settings.mtp_scan", "Scan USB for MTP devices", "Soek op USB na MTP-toestelle"),
    ("settings.mtp_devices", "MTP devices found", "MTP-toestelle gevind"),
    ("settings.diagnostics", "Diagnostics", "Diagnostiek"),
    ("about.comments", "Your Android phone on this computer: files, clipboard, photos, apps, contacts, mirroring and webcam. Everything stays on your network.", "Jou Android-foon op hierdie rekenaar: lêers, knipbord, foto's, toeps, kontakte, spieëling en webkamera. Alles bly op jou netwerk."),
    ("about.license", "Personal use. Bundles Android SDK Platform-Tools and scrcpy-server (Apache 2.0); MTP via libmtp (LGPL 2.1, loaded dynamically).", "Persoonlike gebruik. Bevat Android SDK Platform-Tools en scrcpy-server (Apache 2.0); MTP via libmtp (LGPL 2.1, dinamies gelaai)."),
    ("mirror.hint", "adb: scrcpy-server · Wi-Fi only: approve screen capture on the phone", "adb: scrcpy-server · Net Wi-Fi: keur skermopname op die foon goed"),
    ("mirror.fast", "Fast", "Vinnig"),
    ("mirror.balanced", "Balanced", "Gebalanseerd"),
    ("mirror.sharp", "Sharp", "Skerp"),
    ("mirror.quality_tip", "Fast suits Wi-Fi and Tailscale; Sharp suits USB", "Vinnig pas Wi-Fi en Tailscale; Skerp pas USB"),
    ("mirror.connected_to", "Connected to", "Gekoppel aan"),
    ("mirror.stopped", "Stopped", "Gestop"),
    ("mirror.gst_init_failed", "GStreamer isn't available", "GStreamer is nie beskikbaar nie"),
    ("mirror.gst_missing", "install gstreamer1-plugins-bad-free, gstreamer1-plugin-openh264 and gstreamer1-plugin-gtk4", "installeer gstreamer1-plugins-bad-free, gstreamer1-plugin-openh264 en gstreamer1-plugin-gtk4"),
    ("webcam.back", "Back camera", "Agterkamera"),
    ("webcam.front", "Front camera", "Voorkamera"),
    ("webcam.start", "Start webcam", "Begin webkamera"),
    ("webcam.rotate_tip", "Rotate 90° (also rotates the webcam output)", "Draai 90° (draai ook die webkamera-uitset)"),
    ("webcam.photo_tip", "Take photo (Pictures/DroidDeck)", "Neem foto (Pictures/DroidDeck)"),
    ("webcam.record_tip", "Record video (Videos/DroidDeck)", "Neem video op (Videos/DroidDeck)"),
    ("webcam.no_loopback", "No v4l2loopback device found. One-time setup:", "Geen v4l2loopback-toestel gevind nie. Eenmalige opstelling:"),
    ("webcam.no_loopback_after", "(docs/INSTALL.md shows how to load it at every boot.) It is found when this page is opened again.", "(docs/INSTALL.md wys hoe om dit by elke selflaai te laai.) Dit word gevind wanneer hierdie bladsy weer oopgemaak word."),
    ("webcam.preview_only", "Without a loopback device you can still preview, take photos and record.", "Sonder 'n loopback-toestel kan jy steeds voorskou, foto's neem en opneem."),
    ("webcam.note", "Video apps see the phone as a camera named after the loopback device. Needs adb (USB or wireless debugging) and Android 12 or newer. Sound stays on the computer's microphone.", "Video-toeps sien die foon as 'n kamera met die loopback-toestel se naam. Het adb (USB of draadlose ontfouting) en Android 12 of nuwer nodig. Klank bly op die rekenaar se mikrofoon."),
    ("webcam.no_frame", "No frame yet", "Nog geen beeld nie"),
    ("webcam.photo_failed", "Photo failed", "Foto het misluk"),
    ("webcam.recording", "Recording", "Neem tans op"),
    ("webcam.record_failed", "Recording failed", "Opname het misluk"),
    ("tab.devices", "Devices", "Toestelle"),
    ("tab.files", "Files", "Lêers"),
    ("tab.clipboard", "Clipboard", "Knipbord"),
    ("tab.photos", "Photos", "Foto's"),
    ("tab.apps", "Apps", "Programme"),
    ("tab.transfers", "Transfers", "Oordragte"),
    ("tab.sync", "Folder sync", "Vouer-sinkronisering"),
    ("tab.contacts", "Contacts", "Kontakte"),
    ("tab.settings", "Settings", "Instellings"),
    ("tab.webcam", "Webcam", "Webkamera"),
    ("tab.speed_test", "Speed Test", "Spoedtoets"),
    ("col.name", "Name", "Naam"),
    ("col.model", "Model", "Model"),
    ("col.android", "Android", "Android"),
    ("col.battery", "Battery", "Battery"),
    ("col.connection", "Connection", "Verbinding"),
    ("col.state", "State", "Toestand"),
    ("col.size", "Size", "Grootte"),
    ("col.modified", "Modified", "Gewysig"),
    ("col.kind", "Kind", "Soort"),
    ("col.folder", "Folder", "Vouer"),
    ("label.filter", "Filter this folder", "Filtreer hierdie vouer"),
    ("action.search_phone", "Search phone", "Deursoek foon"),
    ("label.thorough", "Thorough (slow)", "Deeglik (stadig)"),
    ("label.show_hidden", "Show hidden files", "Wys versteekte lêers"),
    ("label.folders_first", "Folders first", "Vouers eerste"),
    ("action.show_in_folder", "Show in folder", "Wys in vouer"),
    ("label.search_results", "Search results", "Soekresultate"),
    ("label.sort_by", "Sort by", "Sorteer volgens"),
    ("label.descending", "Descending", "Dalend"),
    ("action.select", "Select", "Kies"),
    ("action.select_all", "Select all", "Kies alles"),
    ("label.selected", "selected", "gekies"),
    ("msg.conflict", "Some items are already there", "Party items is reeds daar"),
    ("action.replace", "Replace", "Vervang"),
    ("action.keep_both", "Keep both", "Hou albei"),
    ("action.skip", "Skip", "Slaan oor"),
    ("label.download_folder", "Copy to computer saves in", "Kopieer na rekenaar stoor in"),
    ("label.ask_every_time", "Ask every time", "Vra elke keer"),
    ("action.choose_folder", "Choose folder…", "Kies vouer…"),
    ("label.left", "left", "oor"),
    ("label.skipped", "skipped", "oorgeslaan"),
    ("label.search_log", "Search log", "Deursoek log"),
    ("action.clear_log", "Clear log", "Maak log skoon"),
    ("action.show_in_folder_local", "Show in folder", "Wys in vouer"),
    ("action.cut", "Cut", "Knip"),
    ("action.paste", "Paste", "Plak"),
    ("action.paste_into", "Paste into folder", "Plak in vouer"),
    ("action.import_new", "Import new", "Voer nuwes in"),
    ("action.move_to", "Move to…", "Skuif na…"),
    ("action.copy_to", "Copy to…", "Kopieer na…"),
    ("hint.unauthorized", "Accept the USB debugging prompt on the phone", "Aanvaar die USB-ontfoutingsversoek op die foon"),
    ("hint.no_devices", "Plug in your phone with USB debugging on", "Prop jou foon in met USB-ontfouting aan"),
    ("action.open", "Open", "Maak oop"),
    ("action.quit", "Quit", "Sluit af"),
    ("action.open_droiddeck", "Open DroidDeck", "Maak DroidDeck oop"),
    ("action.send_file", "Send file to phone…", "Stuur lêer na foon…"),
    ("action.clip_push", "Push clipboard to phone", "Stuur knipbord na foon"),
    ("action.clip_pull", "Pull clipboard from phone", "Haal knipbord van foon"),
    ("action.open_files", "Open phone in file manager", "Maak foon in lêerbestuurder oop"),
    ("action.install_apk", "Install APK…", "Installeer APK…"),
    ("action.mirror", "Mirror screen", "Spieël skerm"),
    ("action.pair", "Pair companion app…", "Koppel metgesel-toep…"),
    ("action.refresh", "Refresh", "Verfris"),
    ("action.new_folder", "New folder", "Nuwe vouer"),
    ("action.rename", "Rename", "Hernoem"),
    ("action.duplicate", "Duplicate", "Dupliseer"),
    ("action.delete", "Delete", "Skrap"),
    ("action.download", "Copy to computer…", "Kopieer na rekenaar…"),
    ("action.upload", "Copy from computer…", "Kopieer van rekenaar…"),
    ("action.edit", "Edit in place", "Wysig in plek"),
    ("action.import", "Import selected", "Voer gekose in"),
    ("action.import_all", "Import all", "Voer alles in"),
    ("action.cancel", "Cancel", "Kanselleer"),
    ("action.retry", "Retry", "Probeer weer"),
    ("action.pin", "Pin", "Speld vas"),
    ("action.unpin", "Unpin", "Maak los"),
    ("action.resend", "Send to phone", "Stuur na foon"),
    ("action.copy", "Copy", "Kopieer"),
    ("action.clear", "Clear", "Maak skoon"),
    ("action.export", "Export…", "Voer uit…"),
    ("action.uninstall", "Uninstall", "Deïnstalleer"),
    ("action.backup", "Back up APK", "Rugsteun APK"),
    ("action.plan", "Preview sync", "Voorskou sinkronisering"),
    ("action.apply", "Apply", "Pas toe"),
    ("action.diagnostics", "Export diagnostics…", "Voer diagnose uit…"),
    ("label.search", "Search", "Soek"),
    ("label.about", "About", "Meer oor"),
    ("label.about_app", "About DroidDeck", "Meer oor DroidDeck"),
    ("label.version", "Version", "Weergawe"),
    ("label.battery", "Battery", "Battery"),
    ("label.charging", "charging", "laai"),
    ("label.link", "Companion link", "Metgesel-skakel"),
    ("label.connected", "connected", "gekoppel"),
    ("label.disconnected", "not connected", "nie gekoppel nie"),
    ("label.language", "Language", "Taal"),
    ("label.clip_auto", "Sync clipboard automatically", "Sinkroniseer knipbord outomaties"),
    ("label.volume", "Volume", "Volume"),
    ("label.review_deletes", "Deletions need your approval", "Skrappings het jou goedkeuring nodig"),
    ("label.drop_apk", "Drop an APK here to install or update it", "Sleep 'n APK hierheen om dit te installeer of op te dateer"),
    ("label.scan_qr", "Scan this code with the DroidDeck app on your phone", "Skandeer hierdie kode met die DroidDeck-toep op jou foon"),
    ("msg.installed", "Installed", "Geïnstalleer"),
    ("msg.copied", "Copied", "Gekopieer"),
    ("msg.sent", "Sent to phone", "Na foon gestuur"),
    ("msg.paired", "Paired", "Gekoppel"),
    ("msg.confirm_delete", "Delete permanently from the phone?", "Permanent van die foon skrap?"),
];

pub fn tr(key: &str) -> String {
    let l = lang();
    STRINGS
        .iter()
        .find(|(k, _, _)| *k == key)
        .map(|(_, en, af)| if l == Lang::Af { af.to_string() } else { en.to_string() })
        .unwrap_or_else(|| key.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_unique_and_translated() {
        let mut keys: Vec<&str> = STRINGS.iter().map(|s| s.0).collect();
        keys.sort();
        let n = keys.len();
        keys.dedup();
        assert_eq!(n, keys.len(), "duplicate i18n key");
        assert!(STRINGS.iter().all(|(_, en, af)| !en.is_empty() && !af.is_empty()));
    }

    #[test]
    fn switch_language() {
        set_lang(Lang::Af);
        assert_eq!(tr("tab.files"), "Lêers");
        set_lang(Lang::En);
        assert_eq!(tr("tab.files"), "Files");
        assert_eq!(tr("missing.key"), "missing.key");
    }
}
