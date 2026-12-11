import AppKit
import Foundation

// The page's content: the data bundle made by AboutKit/tools/aboutkit.py (about.json, icons/,
// images/, licences/). In an app it is embedded in the code (AboutBundleData.swift, written by
// embed.py when aboutkit.py syncs); the package and its preview load it from a folder.

/// Everything the About page shows, from a data bundle.
public final class AboutBundle: @unchecked Sendable {  // immutable, apart from the locked image cache
    let shared: AboutSharedInfo
    let page: AboutPageInfo
    let apps: [AboutAppInfo]
    /// The bundle's files by their path in the bundle ("images/payshap_logo.png").
    private let files: [String: Data]
    private let imageNames: [String: String]
    private var imageCache: [String: NSImage] = [:]
    private let cacheLock = NSLock()

    /// Reads a bundle folder (the one `aboutkit.py bundle <dir>` writes).
    public convenience init(folder: URL) throws {
        var files: [String: Data] = [:]
        let base = folder.standardizedFileURL.resolvingSymlinksInPath()
        let basePath = base.path.hasSuffix("/") ? base.path : base.path + "/"
        if let walker = FileManager.default.enumerator(at: base, includingPropertiesForKeys: [.isRegularFileKey]) {
            for case let url as URL in walker {
                guard (try? url.resourceValues(forKeys: [.isRegularFileKey]))?.isRegularFile == true else { continue }
                let path = url.standardizedFileURL.resolvingSymlinksInPath().path
                guard path.hasPrefix(basePath) else { continue }
                files[String(path.dropFirst(basePath.count))] = try Data(contentsOf: url)
            }
        }
        try self.init(files: files)
    }

    /// A bundle from its files, keyed by their path in the bundle; "about.json" is required.
    public init(files: [String: Data]) throws {
        guard let json = files["about.json"] else { throw AboutBundleError.missingFile("about.json") }
        guard let root = try JSONSerialization.jsonObject(with: json) as? [String: Any] else {
            throw AboutBundleError.badFormat("about.json is not an object")
        }
        self.files = files
        shared = AboutSharedInfo(root.dict("shared"))
        page = AboutPageInfo(root.dict("page"))
        apps = root.list("apps").map(AboutAppInfo.init)
        imageNames = (root["images"] as? [String: String]) ?? [:]
    }

    /// The bundle embedded in the app by embed.py (AboutBundleData.swift). Without one (in the
    /// package itself) it is an empty page; load a folder with `init(folder:)` instead.
    public static let embedded: AboutBundle = {
        var files: [String: Data] = [:]
        for (path, base64) in aboutEmbeddedBundleFiles {
            files[path] = Data(base64Encoded: base64, options: .ignoreUnknownCharacters)
        }
        if files["about.json"] == nil { files["about.json"] = Data("{}".utf8) }
        do { return try AboutBundle(files: files) } catch {
            NSLog("AboutKit: the embedded bundle can't be read (\(error)); run aboutkit.py sync again")
            return try! AboutBundle(files: ["about.json": Data("{}".utf8)])
        }
    }()

    func data(_ path: String) -> Data? { path.isEmpty ? nil : files[path] }

    func text(_ path: String) -> String? { data(path).flatMap { String(data: $0, encoding: .utf8) } }

    /// A picture from the bundle by its path ("icons/codedeck.png").
    func image(path: String) -> NSImage? {
        if path.isEmpty { return nil }
        cacheLock.lock()
        defer { cacheLock.unlock() }
        if let cached = imageCache[path] { return cached }
        guard let data = data(path), let image = NSImage(data: data) else { return nil }
        imageCache[path] = image
        return image
    }

    /// One of the shared pictures by its name in `images` ("section_free", "payshap_logo").
    func image(named name: String) -> NSImage? { imageNames[name].flatMap { image(path: $0) } }

    var freeApps: [AboutAppInfo] { apps.filter { !$0.paid } }
    var paidApps: [AboutAppInfo] { apps.filter { $0.paid } }
}

public enum AboutBundleError: Error {
    case missingFile(String)
    case badFormat(String)
}

// MARK: - The content, read leniently: anything missing gets a sensible default.

struct AboutSharedInfo {
    var name, email, website, whatsapp, payshapId, openSourceUrl, sponsorUrl, customAppUrl: String
    var welcome, welcomeBusiness, madeWithAi, openSource, openSourceBusiness, bugLine: String
    var licenceFootnote, sponsorsEmpty, contactLine, paidIntro, donateIntro: String
    var sponsors: [AboutSponsorInfo]

    init(_ d: [String: Any]) {
        name = d.str("name")
        email = d.str("email")
        website = d.str("website")
        whatsapp = d.str("whatsapp")
        payshapId = d.str("payshapId")
        openSourceUrl = d.str("openSourceUrl")
        sponsorUrl = d.str("sponsorUrl")
        customAppUrl = d.str("customAppUrl")
        let t = d.dict("text")
        welcome = t.str("welcome")
        welcomeBusiness = t.str("welcomeBusiness")
        madeWithAi = t.str("madeWithAi")
        openSource = t.str("openSource")
        openSourceBusiness = t.str("openSourceBusiness")
        bugLine = t.str("bugLine")
        licenceFootnote = t.str("licenceFootnote")
        sponsorsEmpty = t.str("sponsorsEmpty")
        contactLine = t.str("contactLine")
        paidIntro = t.str("paidIntro")
        donateIntro = t.str("donateIntro")
        sponsors = d.list("sponsors").map(AboutSponsorInfo.init)
    }
}

struct AboutSponsorInfo {
    var tier: AboutTier
    var name, line, url, icon: String

    init(_ d: [String: Any]) {
        tier = AboutTier(rawValue: d.str("tier").lowercased()) ?? .bronze
        name = d.str("name")
        line = d.str("line")
        url = d.str("url")
        icon = d.str("icon")
    }
}

enum AboutTier: String, CaseIterable {
    case diamond, platinum, gold, silver, bronze

    var label: String { rawValue.capitalized }
    var rgb: AboutRGB {
        switch self {
        case .diamond: return AboutRGB(hex: 0xB9F2FF)
        case .platinum: return AboutRGB(hex: 0xE5E4E2)
        case .gold: return AboutRGB(hex: 0xFFD36B)
        case .silver: return AboutRGB(hex: 0xC9CED6)
        case .bronze: return AboutRGB(hex: 0xD9A066)
        }
    }
    var order: Int { Self.allCases.firstIndex(of: self) ?? 0 }
}

struct AboutPageInfo {
    var name, glyph, supportLine, priceLabel, copyrightYear: String
    var business: Bool
    var changelog: [AboutRelease]
    var licencesSummary: String
    var licenceGroups: [AboutLicenceGroup]

    init(_ d: [String: Any]) {
        name = d.str("name", "This app")
        glyph = d.str("glyph", "◆")
        supportLine = d.str("supportLine")
        business = (d["business"] as? Bool) ?? false
        priceLabel = d.str("priceLabel", business ? "" : "free")
        copyrightYear = d.str("copyrightYear", "2026")
        changelog = d.list("changelog").map(AboutRelease.init)
        let licences = d.dict("licences")
        licencesSummary = licences.str("summary", "Open-source libraries in this app")
        licenceGroups = licences.list("groups").map(AboutLicenceGroup.init)
    }
}

struct AboutRelease: Identifiable {
    var id: String { version + date }
    var version, date, credit: String
    var items: [String]

    init(_ d: [String: Any]) {
        version = d.str("version")
        date = d.str("date")
        credit = d.str("credit")
        items = (d["items"] as? [String]) ?? []
    }
}

struct AboutLicenceGroup {
    var intro: String
    var libraries: [AboutLibrary]
    var links: [AboutLicenceLink]

    init(_ d: [String: Any]) {
        intro = d.str("intro")
        libraries = d.list("libraries").map(AboutLibrary.init)
        links = d.list("links").map(AboutLicenceLink.init)
    }
}

struct AboutLibrary {
    var name, by, version: String

    init(_ d: [String: Any]) {
        name = d.str("name")
        by = d.str("by")
        version = d.str("version")
    }
}

struct AboutLicenceLink: Identifiable {
    var id: String { label }
    var label, title, text, url: String

    init(_ d: [String: Any]) {
        label = d.str("label")
        title = d.str("title", label)
        text = d.str("text")
        url = d.str("url")
    }
}

struct AboutAppInfo: Identifiable {
    var id: String { slug }
    var slug, name, line, platforms, about, url, glyph, color, icon: String
    var paid: Bool

    init(_ d: [String: Any]) {
        name = d.str("name")
        slug = d.str("slug", name.lowercased().filter { $0.isLetter || $0.isNumber })
        line = d.str("line")
        platforms = d.str("platforms")
        about = d.str("about")
        url = d.str("url")
        glyph = d.str("glyph")
        color = d.str("color")
        icon = d.str("icon")
        paid = (d["paid"] as? Bool) ?? false
    }
}

private extension Dictionary where Key == String, Value == Any {
    func str(_ key: String, _ fallback: String = "") -> String {
        guard let value = self[key] as? String else { return fallback }
        return value
    }
    func dict(_ key: String) -> [String: Any] { (self[key] as? [String: Any]) ?? [:] }
    func list(_ key: String) -> [[String: Any]] { (self[key] as? [[String: Any]]) ?? [] }
}
