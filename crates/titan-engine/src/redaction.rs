//! Secrets taken out of text that leaves a transcript (Swift's
//! `SecretRedaction`). A safety net, not a promise: it knows common shapes,
//! so it misses unusual ones, and it would rather hide a line of code like
//! `token: string` than show a real token.

use std::sync::OnceLock;

use regex::Regex;

pub const MARK: &str = "[redacted]";

fn rules() -> &'static [(Regex, String)] {
    static RULES: OnceLock<Vec<(Regex, String)>> = OnceLock::new();
    RULES.get_or_init(|| {
        [
            // A key in a block, to its end; to the end of the text if cut off.
            (r"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----.*?(-----END [A-Z0-9 ]*PRIVATE KEY-----|\z)", MARK.to_string()),
            // Tokens that say what they are by their shape.
            (
                r"\b(sk-ant-[A-Za-z0-9_-]{8,}|sk-[A-Za-z0-9_-]{20,}|gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|glpat-[A-Za-z0-9_-]{16,}|xox[abprs]-[A-Za-z0-9-]{10,}|(?:AKIA|ASIA)[0-9A-Z]{16}|AIza[0-9A-Za-z_-]{30,}|npm_[A-Za-z0-9]{30,}|pypi-[A-Za-z0-9_-]{30,}|eyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]*)",
                MARK.to_string(),
            ),
            // Headers.
            (
                r#"(?i)\b(authorization\\?["']?\s*[:=]\s*\\?["']?(?:bearer\s+|basic\s+|token\s+)?)[^\s"'\\,;]+"#,
                format!("${{1}}{MARK}"),
            ),
            (r"(?i)\b(bearer\s+)[A-Za-z0-9._~+/=-]{8,}", format!("${{1}}{MARK}")),
            // user:password@ in a URL.
            (r"(?i)\b([a-z][a-z0-9+.-]*://[^\s/:@]+:)[^\s/@]+(@)", format!("${{1}}{MARK}${{2}}")),
            // name = value, where the name says it is secret: .env, JSON, YAML, flags.
            (
                r#"(?i)\b([a-z0-9_.-]*(?:password|passwd|pwd|secret|token|api[_-]?key|access[_-]?key|private[_-]?key|credential)[a-z0-9_-]*\\?["']?\s*[=:]\s*)("[^"\n]*"|'[^'\n]*'|\\"[^"\n]*\\"|[^\s"',;]+)"#,
                format!("${{1}}{MARK}"),
            ),
        ]
        .into_iter()
        .map(|(pattern, template)| (Regex::new(pattern).expect("redaction rule"), template))
        .collect()
    })
}

pub fn redact(text: &str) -> String {
    let mut out = text.to_string();
    for (rule, template) in rules() {
        out = rule.replace_all(&out, template.as_str()).into_owned();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hides_common_secrets() {
        assert_eq!(redact("key sk-ant-abcdefgh12345 here"), "key [redacted] here");
        assert_eq!(redact("Authorization: Bearer abc.def.ghi"), "Authorization: Bearer [redacted]");
        assert_eq!(redact("https://me:hunter2@example.com/x"), "https://me:[redacted]@example.com/x");
        assert_eq!(redact("API_KEY=12345"), "API_KEY=[redacted]");
        assert_eq!(redact("\"password\": \"swordfish\""), "\"password\": [redacted]");
        assert_eq!(redact("-----BEGIN RSA PRIVATE KEY-----\nabc"), "[redacted]");
        assert_eq!(redact("nothing to see"), "nothing to see");
    }
}
