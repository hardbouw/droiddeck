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
    ("action.select_none", "Select none", "Kies niks"),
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
    ("action.install_apk_folder", "Install split APK folder…", "Installeer verdeelde APK-gids…"),
    ("label.apk_or_folder", "Choose an APK, or a folder of split APKs saved by Backup", "Kies 'n APK, of 'n gids met verdeelde APK's wat Rugsteun gestoor het"),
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
