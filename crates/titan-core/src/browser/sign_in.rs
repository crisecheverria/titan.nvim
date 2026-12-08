//! Pages where people sign in, which Titan's browser never shows: they open
//! in the person's own browser instead, so neither Titan nor an agent
//! driving a pane ever holds a password or a signed-in session. A local
//! server (a dev server's own login) is the exception: it is the app being
//! built, with its own test accounts. Ported from `SignInPages.swift`.

use url::Url;

/// Hosts that exist to sign people in, wherever on them.
const PROVIDERS: &[&str] = &[
    "accounts.google.com", "login.microsoftonline.com", "login.microsoft.com", "login.live.com",
    "login.windows.net", "appleid.apple.com", "idmsa.apple.com", "account.apple.com",
    "id.atlassian.com", "auth.atlassian.com", "signin.aws.amazon.com", "login.salesforce.com",
    "auth.openai.com", "login.yahoo.com", "id.heroku.com", "login.gitlab.com", "sso.godaddy.com",
    "auth0.com", "login.okta.com", "accounts.firefox.com", "login.mailchimp.com", "login.xero.com",
    "auth.services.adobe.com", "login.zoom.us", "account.proton.me", "id.vercel.com",
];

/// Domains whose subdomains are identity providers (tenant.okta.com).
const PROVIDER_DOMAINS: &[&str] = &[
    "okta.com", "oktapreview.com", "auth0.com", "onelogin.com", "pingidentity.com", "pingone.com",
    "duosecurity.com", "b2clogin.com", "awsapps.com", "jumpcloud.com", "fusionauth.io", "clerk.accounts.dev",
];

/// A path segment that says the page signs in: /login, /users/sign_in.
const SEGMENTS: &[&str] = &[
    "login", "log-in", "log_in", "signin", "sign-in", "sign_in", "logon",
    "sso", "saml", "saml2", "oauth", "oauth2", "authorize", "auth0", "openid", "openid-connect",
];

pub fn is_sign_in(url: &Url) -> bool {
    if !matches!(url.scheme(), "http" | "https") {
        return false;
    }
    let Some(host) = url.host_str().map(str::to_lowercase) else { return false };
    if is_local(&host) {
        return false;
    }
    if PROVIDERS.contains(&host.as_str()) || PROVIDER_DOMAINS.iter().any(|d| host.ends_with(&format!(".{d}"))) {
        return true;
    }
    let segments: Vec<String> =
        url.path_segments().map(|s| s.filter(|s| !s.is_empty()).map(|s| s.to_lowercase()).collect()).unwrap_or_default();
    // GitHub signs in under /login and /session on its own host.
    if host == "github.com" && segments.first().is_some_and(|s| ["login", "session", "sessions"].contains(&s.as_str())) {
        return true;
    }
    if segments.iter().any(|s| SEGMENTS.contains(&s.as_str())) {
        return true;
    }
    // An OAuth request, whatever the path calls it.
    let names: Vec<String> = url.query_pairs().map(|(k, _)| k.to_lowercase()).collect();
    let has = |n: &str| names.iter().any(|k| k == n);
    has("client_id") && (has("redirect_uri") || has("response_type"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Allow,
    /// Not shown; the pane offers a button to open it in the person's browser.
    Offer,
    /// In a frame (a "sign in with" button): not shown, and nothing offered.
    Block,
}

/// What a pane does with a navigation. `signs_in`: a person's pane with
/// `browser-sign-in` on. Nothing here opens another program: only the
/// person's click on the pane's own button does, as a page or an agent
/// could otherwise send any URL to the browser they are signed in to.
pub fn action(url: &Url, main_frame: bool, signs_in: bool) -> Action {
    if signs_in || !is_sign_in(url) {
        Action::Allow
    } else if main_frame {
        Action::Offer
    } else {
        Action::Block
    }
}

/// This machine or the local network: where a dev server runs.
pub fn is_local(host: &str) -> bool {
    let host = host.to_lowercase();
    let host = host.trim_matches(|c| c == '[' || c == ']');
    if ["localhost", "127.0.0.1", "::1", "0.0.0.0"].contains(&host) {
        return true;
    }
    if host.ends_with(".localhost") || host.ends_with(".local") || host.ends_with(".test") {
        return true;
    }
    if host.starts_with("127.") || host.starts_with("10.") || host.starts_with("192.168.") {
        return true;
    }
    if let Some(rest) = host.strip_prefix("172.")
        && let Some(second) = rest.split('.').next().and_then(|s| s.parse::<u8>().ok()) {
            return (16..=31).contains(&second);
        }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sign_in(s: &str) -> bool {
        is_sign_in(&Url::parse(s).unwrap())
    }

    #[test]
    fn providers_paths_and_oauth() {
        assert!(sign_in("https://accounts.google.com/v3/signin/identifier"));
        assert!(sign_in("https://acme.okta.com/app/x"));
        assert!(sign_in("https://github.com/login"));
        assert!(sign_in("https://github.com/session"));
        assert!(!sign_in("https://github.com/example/titan"));
        assert!(sign_in("https://example.com/users/sign_in"));
        assert!(sign_in("https://example.com/oauth2/authorize?x=1"));
        assert!(sign_in("https://example.com/x?client_id=a&redirect_uri=b"));
        assert!(!sign_in("https://example.com/x?client_id=a"));
        assert!(!sign_in("https://example.com/blog/login-tips-are-not-a-segment"));
        assert!(!sign_in("file:///tmp/login"));
    }

    #[test]
    fn local_is_exempt() {
        assert!(!sign_in("http://localhost:3000/login"));
        assert!(!sign_in("http://app.test/login"));
        assert!(!sign_in("http://192.168.1.4/login"));
        assert!(!sign_in("http://172.20.0.1/login"));
        assert!(sign_in("http://172.40.0.1/login"));
        assert!(!sign_in("http://[::1]:8080/login"));
        assert!(is_local("[::1]"));
    }

    #[test]
    fn frames_are_blocked_without_an_offer() {
        let url = Url::parse("https://accounts.google.com/gsi/button").unwrap();
        assert_eq!(action(&url, true, false), Action::Offer);
        assert_eq!(action(&url, false, false), Action::Block);
        assert_eq!(action(&url, true, true), Action::Allow);
    }
}
