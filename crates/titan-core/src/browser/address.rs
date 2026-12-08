//! What the browser pane's address field makes of what was typed, the way a
//! browser's own bar does: a URL as it is, a host (with or without a port)
//! as a site, a path as a file, anything else as a search. Ported from
//! `BrowserAddress.swift`.

use url::Url;

pub fn url_from(typed: &str) -> Option<Url> {
    let text = typed.trim();
    if text.is_empty() {
        return None;
    }
    // A path on this machine.
    if text.starts_with('/') || text.starts_with("~/") {
        let path = match text.strip_prefix("~/") {
            Some(rest) => std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(rest),
            None => text.into(),
        };
        return Url::from_file_path(path).ok();
    }
    // Already a URL: http, file, about and the rest.
    if let Ok(url) = Url::parse(text)
        && ["http", "https", "file", "about", "data"].contains(&url.scheme()) {
            return Some(url);
        }
    if !text.contains(' ')
        && let Some(host) = host_of(text) {
            // A dev server speaks plain http; anywhere else gets https.
            let local = host == "localhost" || host.ends_with(".localhost") || host.ends_with(".local") || is_ipv4(&host);
            return Url::parse(&format!("{}{text}", if local { "http://" } else { "https://" })).ok();
        }
    let mut search = Url::parse("https://duckduckgo.com/").unwrap();
    search.query_pairs_mut().append_pair("q", text);
    Some(search)
}

/// The host of `localhost:3000/x` or `example.com/a`, when it looks like
/// one: localhost, an IP address, or a name with a dot in it.
fn host_of(text: &str) -> Option<String> {
    let end = text.find(['/', '?', '#']).unwrap_or(text.len());
    let authority = &text[..end];
    let (host, port) = match authority.split_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (authority, None),
    };
    if let Some(port) = port
        && (port.is_empty() || !port.chars().all(|c| c.is_ascii_digit())) {
            return None;
        }
    let host = host.to_lowercase();
    if host.is_empty() || !host.chars().all(|c| c.is_alphanumeric() || c == '.' || c == '-') {
        return None;
    }
    if host == "localhost" || is_ipv4(&host) {
        return Some(host);
    }
    let labels: Vec<&str> = host.split('.').collect();
    let top = labels.last()?;
    if labels.len() < 2 || labels.iter().any(|l| l.is_empty()) || top.len() < 2 || !top.chars().all(char::is_alphabetic) {
        return None;
    }
    Some(host)
}

fn is_ipv4(host: &str) -> bool {
    let parts: Vec<&str> = host.split('.').collect();
    parts.len() == 4 && parts.iter().all(|p| p.parse::<u8>().is_ok())
}

/// The URL as the address field shows it: in full, but nothing for a blank
/// page, and a file under home with `~`.
pub fn display(url: Option<&str>) -> String {
    let Some(url) = url.filter(|u| !u.is_empty() && *u != "about:blank") else { return String::new() };
    if let Ok(parsed) = Url::parse(url)
        && parsed.scheme() == "file"
            && let Ok(path) = parsed.to_file_path() {
                let path = path.to_string_lossy().into_owned();
                let home = std::env::var("HOME").unwrap_or_default();
                if !home.is_empty() && path.starts_with(&home) {
                    return format!("~{}", &path[home.len()..]);
                }
                return path;
            }
    url.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn go(s: &str) -> String {
        url_from(s).map(|u| u.to_string()).unwrap_or_default()
    }

    #[test]
    fn typed_addresses() {
        assert_eq!(go("localhost:3000"), "http://localhost:3000/");
        assert_eq!(go("localhost:3000/x?y#z"), "http://localhost:3000/x?y#z");
        assert_eq!(go("127.0.0.1:8080"), "http://127.0.0.1:8080/");
        assert_eq!(go("example.com/a"), "https://example.com/a");
        assert_eq!(go("https://example.com"), "https://example.com/");
        assert_eq!(go("about:blank"), "about:blank");
        assert_eq!(go("/tmp/x.html"), "file:///tmp/x.html");
        assert_eq!(go("rust lang"), "https://duckduckgo.com/?q=rust+lang");
        assert_eq!(go("foo"), "https://duckduckgo.com/?q=foo");
        assert_eq!(go("example.c0m"), "https://duckduckgo.com/?q=example.c0m");
        assert_eq!(go("host:abc"), "https://duckduckgo.com/?q=host%3Aabc");
        assert_eq!(go("  "), "");
    }

    #[test]
    fn shown() {
        assert_eq!(display(Some("about:blank")), "");
        assert_eq!(display(None), "");
        assert_eq!(display(Some("https://a.b/")), "https://a.b/");
    }
}
