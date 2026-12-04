import AppKit
import Carbon.HIToolbox

/// Global push/pull clipboard hotkeys (Carbon RegisterEventHotKey: no
/// Accessibility permission needed).
///   ⌃⌥⌘C  push desktop clipboard to the phone
///   ⌃⌥⌘V  pull the phone clipboard to the desktop
///   ⌃⌥⌘S  send file to phone
final class HotKeys {
    static let shared = HotKeys()
    private var refs: [EventHotKeyRef?] = []
    private weak var model: AppModel?
    private var handlerInstalled = false
    /// Shortcuts macOS refused (another app holds them), shown in the UI (M23).
    private(set) var failed: [String] = []

    /// Register the hotkeys; returns the ones that could not be registered.
    @MainActor @discardableResult func register(model: AppModel) -> [String] {
        self.model = model
        failed = []
        if !handlerInstalled {
            var spec = EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed))
            let status = InstallEventHandler(GetApplicationEventTarget(), { _, event, _ -> OSStatus in
                var hk = EventHotKeyID()
                GetEventParameter(event, EventParamName(kEventParamDirectObject), EventParamType(typeEventHotKeyID), nil, MemoryLayout<EventHotKeyID>.size, nil, &hk)
                DispatchQueue.main.async { HotKeys.shared.fire(hk.id) }
                return noErr
            }, 1, &spec, nil, nil)
            handlerInstalled = status == noErr
            if status != noErr {
                failed = ["⌃⌥⌘C", "⌃⌥⌘V", "⌃⌥⌘S"]
                return failed
            }
        }
        let mods = UInt32(cmdKey | optionKey | controlKey)
        for (id, key, name) in [(UInt32(1), kVK_ANSI_C, "⌃⌥⌘C"), (2, kVK_ANSI_V, "⌃⌥⌘V"), (3, kVK_ANSI_S, "⌃⌥⌘S")] {
            var ref: EventHotKeyRef?
            let hkid = EventHotKeyID(signature: OSType(0x4444_4B59), id: id) // "DDKY"
            let status = RegisterEventHotKey(UInt32(key), mods, hkid, GetApplicationEventTarget(), 0, &ref)
            if status == noErr && ref != nil { refs.append(ref) } else { failed.append(name) }
        }
        return failed
    }

    @MainActor func fire(_ id: UInt32) {
        guard let model else { return }
        switch id {
        case 1: model.pushClipboard()
        case 2: model.pullClipboard()
        case 3: model.sendFilesToPhone()
        default: break
        }
    }
}
