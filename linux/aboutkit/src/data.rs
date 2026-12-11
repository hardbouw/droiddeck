//! The embedded data bundle (made by AboutKit/tools/aboutkit.py): about.json and its files.

use std::collections::HashMap;
use std::sync::OnceLock;

use serde_json::Value;

mod embedded {
    include!(concat!(env!("OUT_DIR"), "/bundle.rs"));
}

/// A file from the bundle, by its path in it (e.g. "images/payshap_logo.png").
pub(crate) fn file(path: &str) -> Option<&'static [u8]> {
    if path.is_empty() {
        return None;
    }
    embedded::FILES.iter().find(|(p, _)| *p == path).map(|(_, b)| *b)
}

#[derive(Default, Debug)]
pub(crate) struct Texts {
    pub welcome: String,
    pub welcome_business: String,
    pub made_with_ai: String,
    pub open_source: String,
    pub open_source_business: String,
    pub bug_line: String,
    pub licence_footnote: String,
    pub sponsors_empty: String,
    pub contact_line: String,
    pub paid_intro: String,
    pub donate_intro: String,
}

#[derive(Default, Debug)]
pub(crate) struct Sponsor {
    pub tier: String,
    pub name: String,
    pub line: String,
    pub url: String,
    pub icon: String,
}

#[derive(Default, Debug)]
pub(crate) struct Shared {
    pub name: String,
    pub email: String,
    pub website: String,
    pub whatsapp: String,
    pub payshap_id: String,
    pub open_source_url: String,
    pub sponsor_url: String,
    pub custom_app_url: String,
    pub text: Texts,
    pub sponsors: Vec<Sponsor>,
}

#[derive(Default, Debug)]
pub(crate) struct Release {
    pub version: String,
    pub date: String,
    pub credit: String,
    pub items: Vec<String>,
}

#[derive(Default, Debug)]
pub(crate) struct Library {
    pub name: String,
    pub by: String,
    pub version: String,
}

#[derive(Default, Debug, Clone)]
pub(crate) struct LicenceLink {
    pub label: String,
    pub title: String,
    /// A licence text in the bundle ("licences/x.txt"), shown in a dialog.
    pub text: String,
    /// A web page, used when there's no text.
    pub url: String,
}

#[derive(Default, Debug)]
pub(crate) struct LicenceGroup {
    pub intro: String,
    pub libraries: Vec<Library>,
    pub links: Vec<LicenceLink>,
}

#[derive(Default, Debug)]
pub(crate) struct Page {
    pub name: String,
    pub glyph: String,
    pub support_line: String,
    pub business: bool,
    pub price_label: String,
    pub copyright_year: String,
    pub changelog: Vec<Release>,
    pub licences_summary: String,
    pub licences: Vec<LicenceGroup>,
}

#[derive(Default, Debug, Clone)]
pub(crate) struct App {
    #[allow(dead_code)]
    pub slug: String,
    pub name: String,
    pub line: String,
    pub platforms: String,
    pub about: String,
    pub paid: bool,
    pub url: String,
    pub glyph: String,
    pub color: String,
    pub icon: String,
}

#[derive(Default, Debug)]
pub(crate) struct Data {
    /// False when no bundle was built in.
    pub present: bool,
    pub shared: Shared,
    pub page: Page,
    pub apps: Vec<App>,
    pub images: HashMap<String, String>,
}

impl Data {
    pub fn free_apps(&self) -> Vec<App> {
        self.apps.iter().filter(|a| !a.paid).cloned().collect()
    }
    pub fn paid_apps(&self) -> Vec<App> {
        self.apps.iter().filter(|a| a.paid).cloned().collect()
    }
    /// A shared picture by name, e.g. "section_free" or "payshap_logo".
    pub fn image(&self, name: &str) -> Option<&'static [u8]> {
        let path = self.images.get(name).cloned().unwrap_or_else(|| format!("images/{name}.png"));
        file(&path)
    }
}

fn s(v: &Value, key: &str) -> String {
    match v.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn arr<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key).and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[])
}

fn parse(v: &Value) -> Data {
    let sh = &v["shared"];
    let t = &sh["text"];
    let shared = Shared {
        name: s(sh, "name"),
        email: s(sh, "email"),
        website: s(sh, "website"),
        whatsapp: s(sh, "whatsapp"),
        payshap_id: s(sh, "payshapId"),
        open_source_url: s(sh, "openSourceUrl"),
        sponsor_url: s(sh, "sponsorUrl"),
        custom_app_url: s(sh, "customAppUrl"),
        text: Texts {
            welcome: s(t, "welcome"),
            welcome_business: s(t, "welcomeBusiness"),
            made_with_ai: s(t, "madeWithAi"),
            open_source: s(t, "openSource"),
            open_source_business: s(t, "openSourceBusiness"),
            bug_line: s(t, "bugLine"),
            licence_footnote: s(t, "licenceFootnote"),
            sponsors_empty: s(t, "sponsorsEmpty"),
            contact_line: s(t, "contactLine"),
            paid_intro: s(t, "paidIntro"),
            donate_intro: s(t, "donateIntro"),
        },
        sponsors: arr(sh, "sponsors")
            .iter()
            .map(|x| Sponsor { tier: s(x, "tier"), name: s(x, "name"), line: s(x, "line"), url: s(x, "url"), icon: s(x, "icon") })
            .collect(),
    };

    let p = &v["page"];
    let lic = &p["licences"];
    let page = Page {
        name: s(p, "name"),
        glyph: s(p, "glyph"),
        support_line: s(p, "supportLine"),
        business: p.get("business").and_then(Value::as_bool).unwrap_or(false),
        price_label: p.get("priceLabel").and_then(Value::as_str).unwrap_or("free").to_string(),
        copyright_year: p.get("copyrightYear").map(|_| s(p, "copyrightYear")).unwrap_or_else(|| "2026".into()),
        changelog: arr(p, "changelog")
            .iter()
            .map(|r| Release {
                version: s(r, "version"),
                date: s(r, "date"),
                credit: s(r, "credit"),
                items: arr(r, "items").iter().filter_map(|i| i.as_str().map(str::to_string)).collect(),
            })
            .collect(),
        licences_summary: lic.get("summary").and_then(Value::as_str).unwrap_or("Open-source libraries in this app").to_string(),
        licences: arr(lic, "groups")
            .iter()
            .map(|g| LicenceGroup {
                intro: s(g, "intro"),
                libraries: arr(g, "libraries")
                    .iter()
                    .map(|l| Library { name: s(l, "name"), by: s(l, "by"), version: s(l, "version") })
                    .collect(),
                links: arr(g, "links")
                    .iter()
                    .map(|l| {
                        let label = s(l, "label");
                        let title = s(l, "title");
                        LicenceLink { title: if title.is_empty() { label.clone() } else { title }, label, text: s(l, "text"), url: s(l, "url") }
                    })
                    .collect(),
            })
            .collect(),
    };

    let apps = arr(v, "apps")
        .iter()
        .map(|a| App {
            slug: s(a, "slug"),
            name: s(a, "name"),
            line: s(a, "line"),
            platforms: s(a, "platforms"),
            about: s(a, "about"),
            paid: a.get("paid").and_then(Value::as_bool).unwrap_or(false),
            url: s(a, "url"),
            glyph: s(a, "glyph"),
            color: s(a, "color"),
            icon: s(a, "icon"),
        })
        .collect();

    let images = v
        .get("images")
        .and_then(Value::as_object)
        .map(|m| m.iter().filter_map(|(k, v)| v.as_str().map(|p| (k.clone(), p.to_string()))).collect())
        .unwrap_or_default();

    Data { present: true, shared, page, apps, images }
}

/// The bundle's about.json, parsed once.
pub(crate) fn data() -> &'static Data {
    static DATA: OnceLock<Data> = OnceLock::new();
    DATA.get_or_init(|| {
        let Some(bytes) = file("about.json") else { return Data::default() };
        match serde_json::from_slice::<Value>(bytes) {
            Ok(v) => parse(&v),
            Err(e) => {
                eprintln!("aboutkit: the bundled about.json can't be read: {e}");
                Data::default()
            }
        }
    })
}

/// A bundled text file (a licence), as UTF-8.
pub(crate) fn text(path: &str) -> Option<String> {
    file(path).map(|b| String::from_utf8_lossy(b).into_owned())
}
