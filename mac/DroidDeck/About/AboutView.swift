import AppKit
import SwiftUI

// The About page shared by all of Hardus's apps: the SwiftUI (macOS) copy of AboutScreen.kt.
// The content comes from a data bundle (AboutBundle); the structure, order and wording are the
// same as on Android. Change the layout here and in AboutScreen.kt together.

/// About / support / contact. Top: the message and "I love this app". Middle: support, sponsors,
/// other apps, contact. Bottom, always visible: "Need help with a custom app?".
///
/// - Parameters:
///   - bundle: the page's content, usually `.embedded` (written by `aboutkit.py sync`).
///   - version: this app's version, e.g. from `Bundle.main.infoDictionary?["CFBundleShortVersionString"]`.
///   - theme: the app's background, text and accent colours. Nil uses the system's colours in the
///     current light or dark appearance and the app's accent colour.
///   - initialSection: opens one folding section at the start: "free", "changelog" or "licences".
public struct AboutView: View {
    let bundle: AboutBundle
    let version: String
    let theme: AboutTheme?
    let initialSection: String?
    let scrolls: Bool

    @Environment(\.colorScheme) private var colorScheme
    @State private var toast: String?
    @State private var toastCount = 0

    public init(bundle: AboutBundle = .embedded, version: String, theme: AboutTheme? = nil, initialSection: String? = nil) {
        self.init(bundle: bundle, version: version, theme: theme, initialSection: initialSection, scrolls: true)
    }

    /// For the preview's full-length pictures: the page without its scroll view.
    @_spi(AboutPreview)
    public init(bundle: AboutBundle, version: String, theme: AboutTheme?, initialSection: String?, scrolls: Bool) {
        self.bundle = bundle
        self.version = version
        self.theme = theme
        self.initialSection = initialSection
        self.scrolls = scrolls
    }

    public var body: some View {
        let dark = colorScheme == .dark
        let palette = theme.map { AboutPalette(theme: $0, dark: dark) } ?? AboutPalette.system(dark: dark)
        let env = AboutEnv(bundle: bundle, version: version, palette: palette, message: show)
        AboutPage(initialSection: initialSection, scrolls: scrolls)
            .overlay(alignment: .bottom) {
                if let toast {
                    AboutToast(text: toast).padding(.bottom, 64).transition(.opacity).allowsHitTesting(false)
                }
            }
            .animation(.easeInOut(duration: 0.2), value: toast)
            .background(palette.background.color)
            .environment(\.aboutEnv, env)
    }

    private func show(_ text: String) {
        toastCount += 1
        let count = toastCount
        toast = text
        Task { @MainActor in
            try? await Task.sleep(nanoseconds: 1_600_000_000)
            if toastCount == count { toast = nil }
        }
    }
}

/// The page itself, inside AboutView's colours and actions.
private struct AboutPage: View {
    @Environment(\.aboutEnv) private var env
    let scrolls: Bool
    /// Accordion: every section starts collapsed, and opening one closes the others.
    @State private var openSection: String?

    init(initialSection: String?, scrolls: Bool) {
        self.scrolls = scrolls
        _openSection = State(initialValue: initialSection)
    }

    var body: some View {
        VStack(spacing: 0) {
            if scrolls {
                ScrollView(.vertical) { sections }
            } else {
                sections
            }
            AboutCustomAppBar {
                env.open(env.shared.customAppUrl.isEmpty ? env.contactURL("I need a custom app") : env.shared.customAppUrl)
            }
        }
    }

    private var sections: some View {
        let b = env.bundle
        let page = env.page
        return VStack(spacing: 12) {
            AboutWelcome()
            if !env.business {
                // Short sections stay open; only the long ones fold up.
                AboutPlainSection(title: "Support my work", band: aboutRandNotes.map { $0.rgb.color }) { AboutSupport() }
                AboutPlainSection(title: "Sponsors") { AboutSponsors() }
                fold("free", "My free apps", "\(b.freeApps.count) apps · click one to read more", icon: "section_free", badge: "FREE") {
                    AboutAppGrid(apps: b.freeApps, askTile: true)
                }
            }
            if !b.paidApps.isEmpty {
                AboutPlainSection(title: "Apps for your business", icon: "section_paid", summary: "Paid apps for companies") { AboutPaidApps() }
            }
            AboutPlainSection(title: "Get in touch") { AboutContact() }
            AboutPlainSection(title: "How these apps are made") { AboutMadeByAI() }
            if !page.changelog.isEmpty {
                fold("changelog", "Changelog", "Version \(page.changelog[0].version) · what's new", icon: "section_changelog") { AboutChangelog() }
            }
            fold("licences", "Licences", page.licencesSummary, icon: "section_licences") { AboutLicences() }
        }
        .padding(.horizontal, 12)
        .padding(.top, 12)
        .padding(.bottom, 20)
        .frame(maxWidth: 640)
        .frame(maxWidth: .infinity)
    }

    private func fold<Body: View>(_ id: String, _ title: String, _ summary: String, icon: String, badge: String? = nil,
                                  @ViewBuilder body: () -> Body) -> some View {
        AboutAccordionSection(title: title, summary: summary, icon: icon, badge: badge, expanded: openSection == id, onToggle: {
            withAnimation(.easeInOut(duration: 0.25)) { openSection = openSection == id ? nil : id }
        }, content: body)
    }
}

// MARK: - Section frames

/// A section header picture, 44 pt, with an optional word on its lower part.
private struct AboutSectionIcon: View {
    @Environment(\.aboutEnv) private var env
    let name: String
    var badge: String?

    var body: some View {
        ZStack(alignment: .top) {
            if let image = env.bundle.image(named: name) {
                Image(nsImage: image).resizable().interpolation(.high).frame(width: 44, height: 44)
            } else {
                Color.clear.frame(width: 44, height: 44)
            }
            if let badge {
                Text(badge).font(.system(size: 8, weight: .black)).tracking(0.6).foregroundColor(.black)
                    .padding(.top, 28.5)
            }
        }
        .frame(width: 44, height: 44)
    }
}

/// The header of a section with a picture: picture, title, one-line summary.
private struct AboutSectionHeader<Trailing: View>: View {
    @Environment(\.aboutEnv) private var env
    let title: String
    let summary: String
    let icon: String
    var badge: String?
    @ViewBuilder var trailing: Trailing

    var body: some View {
        HStack(spacing: 0) {
            AboutSectionIcon(name: icon, badge: badge)
            Spacer().frame(width: 14)
            VStack(alignment: .leading, spacing: 2) {
                Text(title).font(.system(size: 16, weight: .semibold)).foregroundColor(env.palette.text.color)
                if !summary.isEmpty {
                    Text(summary).font(.system(size: 12)).foregroundColor(env.palette.muted.color).lineLimit(1).truncationMode(.tail)
                }
            }
            Spacer(minLength: 8)
            trailing
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 14)
        .frame(minHeight: 72)
        .contentShape(Rectangle())
    }
}

/// An always-open card, for the short sections: a small heading, or with [icon] the same header
/// as the folding sections (picture, title, summary) without the chevron.
private struct AboutPlainSection<Content: View>: View {
    let title: String
    var icon: String?
    var summary = ""
    /// A thin strip of these colours along the top of the card.
    var band: [Color] = []
    @ViewBuilder var content: Content

    var body: some View {
        AboutCard {
            if !band.isEmpty {
                HStack(spacing: 0) { ForEach(band.indices, id: \.self) { band[$0] } }.frame(height: 4)
            }
            if let icon {
                AboutSectionHeader(title: title, summary: summary, icon: icon) { EmptyView() }
                AboutDivider().padding(.horizontal, 18)
                Spacer().frame(height: 14)
            } else {
                AboutEyebrow(text: title).padding(.horizontal, 18).padding(.top, 18)
                Spacer().frame(height: 10)
            }
            content
                .padding(.horizontal, 18)
                .padding(.bottom, 18)
        }
    }
}

/// A card that shows only its header (picture, title, one-line summary, chevron) until clicked.
private struct AboutAccordionSection<Content: View>: View {
    @Environment(\.aboutEnv) private var env
    let title: String
    let summary: String
    let icon: String
    var badge: String?
    let expanded: Bool
    let onToggle: () -> Void
    @ViewBuilder var content: Content

    var body: some View {
        AboutCard {
            AboutSectionHeader(title: title, summary: summary, icon: icon, badge: badge) {
                Image(systemName: "chevron.down")
                    .font(.system(size: 15, weight: .medium))
                    .foregroundColor(expanded ? env.palette.accent.color : env.palette.muted.color)
                    .rotationEffect(.degrees(expanded ? 180 : 0))
            }
            .aboutClickable(onToggle)
            if expanded {
                VStack(alignment: .leading, spacing: 0) {
                    AboutDivider().padding(.horizontal, 18)
                    Spacer().frame(height: 14)
                    content
                        .padding(.horizontal, 18)
                        .padding(.bottom, 18)
                }
                .transition(.opacity)
            }
        }
    }
}

// MARK: - Sections

private struct AboutWelcome: View {
    @Environment(\.aboutEnv) private var env
    @AppStorage("AboutKit.loved") private var loved = false

    var body: some View {
        let p = env.palette
        let page = env.page
        let versionLine = (["Version \(env.version)".trimmingCharacters(in: .whitespaces)]
            + (env.business || page.priceLabel.isEmpty ? [] : [page.priceLabel])).joined(separator: " · ")
        AboutCard {
            VStack(alignment: .leading, spacing: 0) {
                HStack(spacing: 10) {
                    Text(page.glyph).font(.system(size: 22)).foregroundColor(p.accent.color)
                    VStack(alignment: .leading, spacing: 1) {
                        Text(page.name).font(.system(size: 18, weight: .semibold)).foregroundColor(p.text.color)
                        Text(versionLine).font(aboutMono(10)).foregroundColor(p.muted.color)
                    }
                }
                Spacer().frame(height: 12)
                AboutText(text: env.business ? env.shared.welcomeBusiness : env.shared.welcome, size: 14, lineHeight: 20, color: p.textSoft.color)
                Spacer().frame(height: 14)
                HStack(spacing: 8) {
                    // A star, not a heart: the page has enough hearts.
                    Text(loved ? "★" : "☆").font(.system(size: 20, weight: .bold))
                    Text(loved ? "Thanks, good to know!" : "I love this app").font(.system(size: 14, weight: .semibold))
                }
                .foregroundColor(p.loveText.color)
                .frame(maxWidth: .infinity)
                .padding(.vertical, 12)
                .aboutBox(p.love.opacity(loved ? p.loveFill * 2 : p.loveFill), border: p.love.opacity(p.isLight ? 0.6 : 0.45), radius: 10)
                .aboutClickable {
                    loved = true
                    env.message("Thanks, good to know!")
                }
            }
            .padding(18)
        }
    }
}

private struct AboutSupport: View {
    @Environment(\.aboutEnv) private var env
    @State private var open = false

    var body: some View {
        HStack(alignment: .top, spacing: 14) {
            AboutText(text: env.page.supportLine, size: 13, lineHeight: 19, color: env.palette.muted.color)
                .frame(maxWidth: .infinity, alignment: .leading)
            // The "Donate" logo: a hand of rand notes fanned out.
            VStack(spacing: 6) {
                AboutRandNotesFan(shadow: env.palette.noteShadow).frame(width: 84, height: 58)
                Text("DONATE").font(aboutMono(10, weight: .bold)).tracking(1.2).foregroundColor(env.palette.gold.color)
            }
            .padding(.horizontal, 4)
            .padding(.vertical, 6)
            .aboutClickable { open = true }
            .help("Donate")
        }
        .sheet(isPresented: $open) {
            AboutDonateSheet(onClose: { open = false }).environment(\.aboutEnv, env)
        }
    }
}

/// How to donate: the PayShap ID (click to copy) and a button to ask for bank details by e-mail.
struct AboutDonateSheet: View {
    @Environment(\.aboutEnv) private var env
    let onClose: () -> Void
    @State private var copied = false

    var body: some View {
        let p = env.palette
        AboutSheet {
            VStack(spacing: 0) {
                Text("Donate").font(.system(size: 24)).foregroundColor(p.text.color).padding(.bottom, 16)
                AboutRandNotesFan(shadow: p.noteShadow).frame(width: 150, height: 100)
                Spacer().frame(height: 14)
                AboutText(text: env.shared.donateIntro, size: 14, lineHeight: 20, color: p.textSoft.color, alignment: .center)
                Spacer().frame(height: 16)
                if let logo = env.bundle.image(named: "payshap_logo") {
                    Image(nsImage: logo).resizable().interpolation(.high).aspectRatio(contentMode: .fit).frame(width: 200)
                        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                        .accessibilityLabel("PayShap")
                }
                Spacer().frame(height: 12)
                Text("ShapID").font(aboutMono(10)).tracking(1.2).foregroundColor(p.muted.color)
                Spacer().frame(height: 4)
                HStack(spacing: 10) {
                    Text(env.shared.payshapId).font(aboutMono(16, weight: .semibold)).foregroundColor(p.text.color).textSelection(.enabled)
                    Text(copied ? "Copied" : "Copy").font(.system(size: 12)).foregroundColor(p.accent.color)
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 10)
                .aboutBox(p.control.color, border: p.controlBorder.color, radius: 10)
                .aboutClickable {
                    env.copy(env.shared.payshapId)
                    env.message("ShapID copied")
                    copied = true
                }
                Spacer().frame(height: 18)
                AboutActionButton(text: "Request bank details", glyph: "✉") {
                    onClose()
                    env.open(env.mailURL("Bank details for a donation"))
                }
            }
        } buttons: {
            AboutSheetButton(text: "Close", muted: true, isCancel: true, action: onClose)
        }
    }
}

private struct AboutSponsors: View {
    @Environment(\.aboutEnv) private var env

    var body: some View {
        let p = env.palette
        let sponsors = env.shared.sponsors.enumerated().sorted { ($0.element.tier.order, $0.offset) < ($1.element.tier.order, $1.offset) }.map(\.element)
        VStack(alignment: .leading, spacing: 0) {
            if sponsors.isEmpty {
                AboutText(text: env.shared.sponsorsEmpty, size: 13, lineHeight: 19, color: p.muted.color)
            }
            ForEach(sponsors.indices, id: \.self) { i in
                let s = sponsors[i]
                let tier = p.tier(s.tier.rgb).color
                HStack(spacing: 10) {
                    AboutBundleImage(path: s.icon, size: 36)
                        .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                        .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).strokeBorder(tier, lineWidth: 2))
                    VStack(alignment: .leading, spacing: 1) {
                        Text(s.name).font(.system(size: 14)).foregroundColor(p.text.color).lineLimit(1)
                        Text(s.line).font(.system(size: 12)).foregroundColor(p.muted.color).lineLimit(1)
                    }
                    Spacer(minLength: 8)
                    Text(s.tier.label).font(aboutMono(10)).foregroundColor(tier)
                }
                .padding(.vertical, 6)
                .aboutClickable { env.open(s.url) }
            }
            Spacer().frame(height: 10)
            AboutChip(text: "Become a sponsor →") {
                env.open(env.shared.sponsorUrl.isEmpty ? env.contactURL("I'd like to sponsor your apps") : env.shared.sponsorUrl)
            }
        }
    }
}

private struct AboutPaidApps: View {
    @Environment(\.aboutEnv) private var env

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            AboutText(text: env.shared.paidIntro, size: 12, lineHeight: 17, color: env.palette.muted.color)
            AboutAppGrid(apps: env.bundle.paidApps, askTile: false)
        }
    }
}

/// Small icons, four to a row; a click opens the app's popup.
private struct AboutAppGrid: View {
    @Environment(\.aboutEnv) private var env
    let apps: [AboutAppInfo]
    let askTile: Bool
    @State private var open: AboutAppInfo?

    var body: some View {
        LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 6, alignment: .top), count: 4), spacing: 12) {
            ForEach(apps) { app in
                AboutAppTile(name: app.name) { open = app } icon: { AboutAppIcon(app: app, size: 40) }
            }
            if askTile {
                AboutAppTile(name: "I need an app for…") { env.open(env.contactURL("I need an app for…")) } icon: { AboutAskIcon() }
            }
        }
        .sheet(item: $open) { app in
            AboutAppSheet(app: app, paid: !askTile, onClose: { open = nil }).environment(\.aboutEnv, env)
        }
    }
}

private struct AboutAppTile<Icon: View>: View {
    @Environment(\.aboutEnv) private var env
    let name: String
    let action: () -> Void
    @ViewBuilder var icon: Icon

    var body: some View {
        VStack(spacing: 5) {
            icon
            Text(name)
                .font(.system(size: 10))
                .foregroundColor(env.palette.textSoft.color)
                .multilineTextAlignment(.center)
                .lineLimit(2)
                .fixedSize(horizontal: false, vertical: true)
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 4)
        .aboutClickable(action)
    }
}

/// The small popup when an app's icon is clicked: what it is, what it does, where it runs.
struct AboutAppSheet: View {
    @Environment(\.aboutEnv) private var env
    let app: AboutAppInfo
    let paid: Bool
    let onClose: () -> Void

    var body: some View {
        let p = env.palette
        let isThisApp = app.name == env.page.name
        let tag = [app.platforms.isEmpty ? nil : app.platforms, paid ? "Paid, for businesses" : (isThisApp ? nil : "Free")]
            .compactMap { $0 }.joined(separator: " · ")
        AboutSheet {
            VStack(spacing: 0) {
                AboutAppIcon(app: app, size: 56).padding(.bottom, 16)
                Text(app.name).font(.system(size: 22)).foregroundColor(p.text.color).multilineTextAlignment(.center)
                Text(app.line).font(.system(size: 13)).foregroundColor(p.accent.color).multilineTextAlignment(.center).padding(.top, 2)
                VStack(alignment: .leading, spacing: 12) {
                    AboutText(text: app.about.isEmpty ? app.line : app.about, size: 14, lineHeight: 20, color: p.textSoft.color)
                    if !tag.isEmpty {
                        Text(tag).font(aboutMono(11)).foregroundColor(p.muted.color)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.top, 16)
            }
        } buttons: {
            AboutSheetButton(text: "Close", muted: true, isCancel: true, action: onClose)
            if !isThisApp {
                if !app.url.isEmpty {
                    AboutSheetButton(text: "Open") { onClose(); env.open(app.url) }
                } else {
                    AboutSheetButton(text: paid ? "Ask about it" : "Ask for it") {
                        onClose()
                        env.open(env.contactURL(paid ? "I'd like to know more about \(app.name)" : "I'd like to try \(app.name)"))
                    }
                }
            }
        }
    }
}

private struct AboutContact: View {
    @Environment(\.aboutEnv) private var env

    var body: some View {
        let p = env.palette
        let s = env.shared
        let appName = env.page.name
        VStack(alignment: .leading, spacing: 0) {
            Text(s.name).font(.system(size: 15, weight: .semibold)).foregroundColor(p.text.color)
            if !s.email.isEmpty {
                Text(s.email).font(aboutMono(12)).foregroundColor(p.accent.color).textSelection(.enabled)
            }
            Spacer().frame(height: 8)
            AboutText(text: s.contactLine, size: 13, lineHeight: 19, color: p.muted.color)
            Spacer().frame(height: 12)
            HStack(spacing: 6) {
                if !s.whatsapp.isEmpty {
                    AboutChip(text: "WhatsApp") { env.open("https://wa.me/\(s.whatsapp)?text=" + aboutEncode("Hi! About \(appName): ")) }
                }
                if !s.email.isEmpty {
                    AboutChip(text: "E-mail") { env.open(env.mailURL(appName)) }
                }
                AboutChip(text: "Website") { env.open(s.website) }
            }
        }
    }
}

/// How the apps are made: with AI, but always by a person. Also open source and how to report a bug.
private struct AboutMadeByAI: View {
    @Environment(\.aboutEnv) private var env

    var body: some View {
        let p = env.palette
        let s = env.shared
        // Claude's terracotta. A neutral spark, not Anthropic's logo.
        let claude = AboutRGB(hex: 0xD97757)
        let openSource = env.business ? s.openSourceBusiness : s.openSource
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 14) {
                Text("✳").font(.system(size: 26)).foregroundColor(claude.color)
                    .frame(width: 46, height: 46)
                    .aboutBox(claude.opacity(0.15), border: claude.opacity(0.6), radius: 12)
                VStack(alignment: .leading, spacing: 1) {
                    Text("Built with Claude, by a person").font(.system(size: 15, weight: .semibold)).foregroundColor(p.text.color)
                    AboutText(text: "Designed, checked and tested by \(s.name)", size: 12, lineHeight: 17, color: p.muted.color)
                }
            }
            Spacer().frame(height: 12)
            AboutText(text: s.madeWithAi, size: 13, lineHeight: 19, color: p.textSoft.color)
            Spacer().frame(height: 14)
            if !openSource.isEmpty {
                AboutPoint(glyph: "{ }", title: "Open source", text: openSource)
                Spacer().frame(height: 10)
            }
            AboutPoint(glyph: "⚑", title: "Found a bug?", text: s.bugLine)
            Spacer().frame(height: 12)
            HStack(spacing: 6) {
                AboutChip(text: "Report a bug →", highlight: true) { env.open(env.contactURL("Bug in \(env.page.name): ")) }
                if !s.openSourceUrl.isEmpty {
                    AboutChip(text: "See the code") { env.open(s.openSourceUrl) }
                }
            }
        }
    }
}

/// A short point with a small accent glyph: a bold lead-in, then one sentence.
private struct AboutPoint: View {
    @Environment(\.aboutEnv) private var env
    let glyph: String
    let title: String
    let text: String

    var body: some View {
        HStack(alignment: .top, spacing: 0) {
            Text(glyph).font(.system(size: 13, weight: .bold)).foregroundColor(env.palette.accent.color).frame(width: 26, alignment: .leading)
            VStack(alignment: .leading, spacing: 0) {
                Text(title).font(.system(size: 13, weight: .semibold)).foregroundColor(env.palette.text.color)
                AboutText(text: text, size: 13, lineHeight: 18, color: env.palette.muted.color)
            }
        }
    }
}

private struct AboutChangelog: View {
    @Environment(\.aboutEnv) private var env
    @State private var height: CGFloat = 0

    var body: some View {
        // Scrolls inside the card once the list outgrows it.
        ScrollView(.vertical) {
            list.background(GeometryReader { g in Color.clear.preference(key: AboutHeightKey.self, value: g.size.height) })
        }
        .frame(height: height == 0 ? nil : min(height, 340))
        .onPreferenceChange(AboutHeightKey.self) { height = $0 }
    }

    private var list: some View {
        let p = env.palette
        let changelog = env.page.changelog
        return VStack(alignment: .leading, spacing: 0) {
            ForEach(changelog.indices, id: \.self) { index in
                let release = changelog[index]
                if index > 0 {
                    AboutDivider().padding(.vertical, 12)
                }
                HStack(spacing: 10) {
                    Text("v\(release.version)")
                        .font(aboutMono(12, weight: .semibold))
                        .foregroundColor(p.accent.color)
                        .padding(.horizontal, 8)
                        .padding(.vertical, 3)
                        .aboutBox(p.accent.opacity(0.12), border: p.accent.opacity(0.4), radius: 6)
                    VStack(alignment: .leading, spacing: 1) {
                        Text(release.credit).font(.system(size: 15, weight: .semibold)).foregroundColor(p.text.color)
                        Text(release.date).font(aboutMono(10)).foregroundColor(p.dim.color)
                    }
                }
                Spacer().frame(height: 8)
                ForEach(release.items.indices, id: \.self) { i in
                    HStack(alignment: .top, spacing: 0) {
                        Text("•").font(.system(size: 13)).foregroundColor(p.accent.color).frame(width: 14, alignment: .leading)
                        AboutText(text: release.items[i], size: 13, lineHeight: 18, color: p.textSoft.color)
                    }
                    .padding(.leading, 4)
                    .padding(.top, 3)
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

private struct AboutHeightKey: PreferenceKey {
    static var defaultValue: CGFloat { 0 }
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) { value = max(value, nextValue()) }
}

private struct AboutLicences: View {
    @Environment(\.aboutEnv) private var env
    @State private var showing: AboutLicenceLink?

    var body: some View {
        let p = env.palette
        let page = env.page
        let heading = "\(page.name) \(env.version) © \(page.copyrightYear) \(env.shared.name)." + (env.business ? "" : " Free to use.")
        VStack(alignment: .leading, spacing: 0) {
            if page.licenceGroups.isEmpty {
                AboutText(text: heading, size: 12, lineHeight: 17, color: p.muted.color)
            }
            ForEach(page.licenceGroups.indices, id: \.self) { index in
                let group = page.licenceGroups[index]
                if index > 0 { Spacer().frame(height: 14) }
                AboutText(text: index == 0 ? "\(heading) \(group.intro)" : group.intro, size: 12, lineHeight: 17, color: p.muted.color)
                Spacer().frame(height: 10)
                ForEach(group.libraries.indices, id: \.self) { i in
                    AboutLibraryRow(library: group.libraries[i])
                }
                ForEach(group.links.indices, id: \.self) { i in
                    let link = group.links[i]
                    Spacer().frame(height: i == 0 ? 10 : 6)
                    AboutChip(text: link.label) {
                        if !link.text.isEmpty { showing = link } else { env.open(link.url) }
                    }
                }
            }
            if !env.shared.licenceFootnote.isEmpty {
                Spacer().frame(height: 10)
                AboutText(text: env.shared.licenceFootnote, size: 11, lineHeight: 15, color: p.dim.color)
            }
        }
        .sheet(item: $showing) { link in
            AboutLicenceSheet(link: link, onClose: { showing = nil }).environment(\.aboutEnv, env)
        }
    }
}

private struct AboutLibraryRow: View {
    @Environment(\.aboutEnv) private var env
    let library: AboutLibrary

    var body: some View {
        HStack(alignment: .top, spacing: 8) {
            VStack(alignment: .leading, spacing: 0) {
                AboutText(text: library.name, size: 13, lineHeight: 17, color: env.palette.textSoft.color)
                Text(library.by).font(.system(size: 11)).foregroundColor(env.palette.dim.color)
            }
            Spacer(minLength: 0)
            if !library.version.isEmpty {
                Text(library.version).font(aboutMono(10)).foregroundColor(env.palette.muted.color)
            }
        }
        .padding(.vertical, 4)
    }
}

/// A licence's full text, from the bundle.
struct AboutLicenceSheet: View {
    @Environment(\.aboutEnv) private var env
    let link: AboutLicenceLink
    let onClose: () -> Void

    var body: some View {
        let p = env.palette
        AboutSheet(width: 560) {
            VStack(alignment: .leading, spacing: 16) {
                Text(link.title).font(.system(size: 24)).foregroundColor(p.text.color)
                ScrollView(.vertical) {
                    Text(env.bundle.text(link.text) ?? (link.url.isEmpty ? link.text : link.url))
                        .font(aboutMono(10))
                        .foregroundColor(p.textSoft.color)
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                .frame(height: 460)
            }
        } buttons: {
            AboutSheetButton(text: "Close", isCancel: true, action: onClose)
        }
    }
}

/// The last line of the page, pinned to the bottom so it's always in view.
private struct AboutCustomAppBar: View {
    @Environment(\.aboutEnv) private var env
    let action: () -> Void

    var body: some View {
        let p = env.palette
        HStack {
            Text("Need help with a custom app?").font(.system(size: 13)).foregroundColor(p.textSoft.color)
            Spacer()
            Text("Click here →").font(.system(size: 13, weight: .semibold)).foregroundColor(p.accent.color)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 12)
        .background(p.panel.color)
        .overlay(alignment: .top) { Rectangle().fill(p.panelBorder.color).frame(height: 1) }
        .aboutClickable(action)
    }
}

/// For the preview's pictures: one of the page's popups on its own, as it shows in its sheet.
@_spi(AboutPreview)
public struct AboutSheetPreview: View {
    let bundle: AboutBundle
    let version: String
    let theme: AboutTheme
    let dark: Bool
    /// "donate", "licence" or an app's slug.
    let sheet: String

    public init(bundle: AboutBundle, version: String, theme: AboutTheme, dark: Bool, sheet: String) {
        self.bundle = bundle
        self.version = version
        self.theme = theme
        self.dark = dark
        self.sheet = sheet
    }

    public var body: some View {
        let env = AboutEnv(bundle: bundle, version: version, palette: AboutPalette(theme: theme, dark: dark), message: { _ in })
        Group {
            if sheet == "donate" {
                AboutDonateSheet(onClose: {})
            } else if sheet == "licence", let link = bundle.page.licenceGroups.flatMap(\.links).first(where: { !$0.text.isEmpty }) {
                AboutLicenceSheet(link: link, onClose: {})
            } else if let app = bundle.apps.first(where: { $0.slug == sheet }) {
                AboutAppSheet(app: app, paid: app.paid, onClose: {})
            }
        }
        .environment(\.aboutEnv, env)
    }
}
