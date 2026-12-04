//! Pure: which requests are blocked, and what counts as the same site. No WebView2 here.

use adblock::lists::{FilterSet, ParseOptions};
use adblock::request::Request;
use adblock::Engine;
use url::{Host, Url};

/// What a request is for. Filter rules can be limited to some of these.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Subdocument,
    Script,
    Stylesheet,
    Image,
    Media,
    Font,
    Xhr,
    Ping,
    Websocket,
    Other,
}

impl Kind {
    /// The name the filter engine knows this kind by.
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Subdocument => "sub_frame",
            Kind::Script => "script",
            Kind::Stylesheet => "stylesheet",
            Kind::Image => "image",
            Kind::Media => "media",
            Kind::Font => "font",
            Kind::Xhr => "xhr",
            Kind::Ping => "ping",
            Kind::Websocket => "websocket",
            Kind::Other => "other",
        }
    }
}

/// The registrable domain of a URL ("example.co.uk" for "https://a.b.example.co.uk/x"), or the
/// host itself for IP addresses and names without a public suffix. `None` for anything that is
/// not a URL with a host.
pub fn site_of(url: &str) -> Option<String> {
    let parsed = Url::parse(url).ok()?;
    match parsed.host()? {
        Host::Domain(domain) => {
            let domain = domain.trim_end_matches('.').to_ascii_lowercase();
            Some(psl::domain_str(&domain).unwrap_or(&domain).to_string())
        }
        Host::Ipv4(ip) => Some(ip.to_string()),
        Host::Ipv6(ip) => Some(ip.to_string()),
    }
}

/// True only when both are URLs of the same site.
pub fn same_site(a: &str, b: &str) -> bool {
    match (site_of(a), site_of(b)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

pub fn strip_fragment(url: &str) -> &str {
    url.split('#').next().unwrap_or(url)
}

pub struct Blocker {
    engine: Engine,
}

impl Blocker {
    /// Parses filter lists in Adblock Plus syntax. Slow for real lists: call off the main thread.
    pub fn from_lists(lists: &[&str]) -> Self {
        let mut set = FilterSet::new(false);
        for list in lists {
            set.add_filter_list(list.to_string(), ParseOptions::default());
        }
        Self { engine: Engine::new_with_filter_set(set) }
    }

    /// The engine as bytes, to hand to another thread.
    pub fn serialize(&self) -> Vec<u8> {
        self.engine.serialize()
    }

    pub fn from_serialized(bytes: &[u8]) -> Option<Self> {
        let mut engine = Engine::default();
        engine.deserialize(bytes).ok()?;
        Some(Self { engine })
    }

    /// Whether a request for `url`, made by the page at `page_url`, is blocked.
    pub fn should_block(&self, url: &str, page_url: &str, kind: Kind) -> bool {
        match Request::new(url, page_url, kind.as_str(), "GET") {
            Ok(request) => self.engine.check_network_request(&request).should_block(),
            Err(_) => false,
        }
    }

    /// Whether the lists block everything another site could ask `host` for. This is the
    /// question the proxy asks, which sees a host name and nothing else. Rules for one path or
    /// one kind of file do not count; rules for the whole host do, also when they are limited
    /// to other sites or to WebSockets.
    pub fn blocks_host(&self, host: &str) -> bool {
        self.should_block(&format!("https://{host}/"), "https://another-site.invalid/", Kind::Websocket)
    }

    /// What the lists hide on the page at `url`: its own rules and the generic ones that do not
    /// depend on the page's class names or ids.
    pub fn cosmetic(&self, url: &str) -> Cosmetic {
        let resources = self.engine.url_cosmetic_resources(url);
        Cosmetic {
            selectors: resources.hide_selectors.into_iter().collect(),
            exceptions: resources.exceptions,
            generic: !resources.generichide,
        }
    }

    /// The generic rules that hide elements with these class names or ids.
    pub fn class_id_selectors(&self, cosmetic: &Cosmetic, classes: &[String], ids: &[String]) -> Vec<String> {
        if !cosmetic.generic {
            return Vec::new();
        }
        self.engine.hidden_class_id_selectors(classes, ids, &cosmetic.exceptions)
    }
}

/// Element hiding for one page.
#[derive(Clone, Debug, Default)]
pub struct Cosmetic {
    pub selectors: Vec<String>,
    exceptions: std::collections::HashSet<String>,
    /// The page has not opted out of generic rules (`#@#` / `$generichide`).
    generic: bool,
}

/// A style sheet that hides `selectors`. One rule each: a selector the engine does not
/// understand then drops only its own rule.
pub fn hiding_css(selectors: &[String]) -> String {
    selectors
        .iter()
        .filter(|s| !s.contains('{') && !s.contains('}') && !s.contains("</"))
        .map(|s| format!("{s}{{display:none!important}}"))
        .collect::<Vec<_>>()
        .join("
")
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "https://news.example.org/story";

    #[test]
    fn element_hiding_rules_are_found_for_a_page() {
        let blocker = Blocker::from_lists(&[
            "news.example.org##.sponsored-box
##.ad-banner
###top-ad
example.net#@#.ad-banner
##div[data-ad-slot]",
        ]);
        let page = blocker.cosmetic(PAGE);
        assert!(page.selectors.contains(&".sponsored-box".to_string()), "{:?}", page.selectors);
        assert!(page.selectors.contains(&"div[data-ad-slot]".to_string()), "{:?}", page.selectors);
        let generic = blocker.class_id_selectors(&page, &["ad-banner".into(), "story".into()], &["top-ad".into()]);
        assert!(generic.contains(&".ad-banner".to_string()) && generic.contains(&"#top-ad".to_string()), "{generic:?}");
        assert!(!generic.iter().any(|s| s.contains("story")));
        let other = blocker.cosmetic("https://example.net/");
        assert!(!other.selectors.contains(&".sponsored-box".to_string()), "another site's rule");
        assert!(!blocker.class_id_selectors(&other, &["ad-banner".into()], &[]).contains(&".ad-banner".to_string()), "an exception");
    }

    #[test]
    fn hiding_css_keeps_each_rule_apart_and_refuses_breakouts() {
        let css = hiding_css(&[".a".into(), "#b".into(), "x}body{color:red".into(), "</style><script>".into()]);
        assert_eq!(css, ".a{display:none!important}
#b{display:none!important}");
    }

    #[test]
    fn sites_are_registrable_domains() {
        assert_eq!(site_of("https://a.b.example.co.uk/x?y#z").unwrap(), "example.co.uk");
        assert_eq!(site_of("http://Example.COM").unwrap(), "example.com");
        assert_eq!(site_of("https://example.com.:8443/").unwrap(), "example.com");
        assert_eq!(site_of("http://127.0.0.1:8080/").unwrap(), "127.0.0.1");
        assert_eq!(site_of("http://localhost:3000/").unwrap(), "localhost");
        assert_eq!(site_of("http://ads.localhost:3000/").unwrap(), "ads.localhost");
        assert_eq!(site_of("about:blank"), None);
        assert_eq!(site_of("not a url"), None);
        assert_eq!(site_of(""), None);
    }

    #[test]
    fn same_site_ignores_subdomains_scheme_and_port() {
        assert!(same_site("https://www.example.com/a", "http://cdn.example.com:81/b"));
        assert!(!same_site("https://example.com/", "https://example.org/"));
        assert!(!same_site("http://site-a.localhost:1/", "http://site-b.localhost:1/"));
        assert!(!same_site("http://127.0.0.1:1/", "http://localhost:1/"));
        assert!(!same_site("about:blank", "about:blank"));
    }

    #[test]
    fn fragments_are_stripped() {
        assert_eq!(strip_fragment("https://example.com/a#b"), "https://example.com/a");
        assert_eq!(strip_fragment("https://example.com/a"), "https://example.com/a");
    }

    #[test]
    fn a_listed_host_is_blocked_for_every_kind_and_others_are_not() {
        let blocker = Blocker::from_lists(&["||ads.example.com^"]);
        for kind in [Kind::Script, Kind::Image, Kind::Subdocument, Kind::Xhr, Kind::Other] {
            assert!(blocker.should_block("https://ads.example.com/x.js", PAGE, kind), "{kind:?}");
        }
        assert!(!blocker.should_block("https://cdn.example.com/x.js", PAGE, Kind::Script));
    }

    #[test]
    fn exceptions_win() {
        let blocker = Blocker::from_lists(&["||ads.example.com^\n@@||ads.example.com/ok.js"]);
        assert!(blocker.should_block("https://ads.example.com/bad.js", PAGE, Kind::Script));
        assert!(!blocker.should_block("https://ads.example.com/ok.js", PAGE, Kind::Script));
    }

    #[test]
    fn third_party_rules_spare_the_site_itself() {
        let blocker = Blocker::from_lists(&["||tracker.example^$third-party"]);
        assert!(blocker.should_block("https://tracker.example/p.gif", PAGE, Kind::Image));
        assert!(!blocker.should_block("https://tracker.example/p.gif", "https://tracker.example/", Kind::Image));
    }

    /// Pins the names in `Kind::as_str` to what the engine understands: a rule limited to one
    /// kind must block that kind and must not block another.
    #[test]
    fn every_kind_name_is_understood_by_the_engine() {
        let cases = [
            ("subdocument", Kind::Subdocument, Kind::Script),
            ("script", Kind::Script, Kind::Image),
            ("stylesheet", Kind::Stylesheet, Kind::Script),
            ("image", Kind::Image, Kind::Script),
            ("media", Kind::Media, Kind::Script),
            ("font", Kind::Font, Kind::Script),
            ("xmlhttprequest", Kind::Xhr, Kind::Script),
            ("ping", Kind::Ping, Kind::Script),
            ("websocket", Kind::Websocket, Kind::Script),
            ("other", Kind::Other, Kind::Script),
        ];
        for (option, kind, different) in cases {
            let rule = format!("||t.example^${option}");
            let blocker = Blocker::from_lists(&[rule.as_str()]);
            assert!(blocker.should_block("https://t.example/x", PAGE, kind), "${option} should block {kind:?}");
            assert!(!blocker.should_block("https://t.example/x", PAGE, different), "${option} blocked {different:?}");
        }
    }

    #[test]
    fn a_serialised_engine_decides_the_same() {
        let bytes = Blocker::from_lists(&["||ads.example.com^"]).serialize();
        let blocker = Blocker::from_serialized(&bytes).expect("deserialises");
        assert!(blocker.should_block("https://ads.example.com/x.js", PAGE, Kind::Script));
        assert!(!blocker.should_block("https://example.com/x.js", PAGE, Kind::Script));
        assert!(Blocker::from_serialized(b"not an engine").is_none());
    }

    #[test]
    fn unparseable_requests_are_not_blocked() {
        let blocker = Blocker::from_lists(&["||ads.example.com^"]);
        assert!(!blocker.should_block("", PAGE, Kind::Script));
        assert!(!blocker.should_block("data:text/plain,x", PAGE, Kind::Script));
    }

    #[test]
    fn a_host_is_refused_only_by_rules_for_the_whole_host() {
        let blocker = Blocker::from_lists(&[
            "||ads.example.com^\n||other-sites.example^$third-party\n||sockets.example^$websocket\n\
             ||scripts.example^$script\n||paths.example/banner/\n||excused.example^\n@@||excused.example^",
        ]);
        for host in ["ads.example.com", "sub.ads.example.com", "other-sites.example", "sockets.example"] {
            assert!(blocker.blocks_host(host), "{host}");
        }
        for host in ["scripts.example", "paths.example", "excused.example", "example.org", "notads.example.com"] {
            assert!(!blocker.blocks_host(host), "{host}");
        }
    }
}
