//! Keeps file paths out of what agents read. Results never carry the library's paths; error
//! texts and job messages come from the app's own errors, which can name a file (the
//! library folder, the user's home), so they pass through [`paths`] first.

use std::sync::OnceLock;

use regex::Regex;

/// `s` with absolute paths replaced by `<path>` and `token=`/`session=`/`key=` values
/// redacted (the same patterns crash reports use).
pub fn paths(s: &str) -> String {
    static RES: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    let res = RES.get_or_init(|| {
        vec![
            (
                Regex::new(r#"(?i)\b[A-Z]:\\[^\s'"<>|]+"#).unwrap(),
                "<path>",
            ),
            (
                Regex::new(r#"\\\\\?\\[^\s'"<>|]+"#).unwrap(),
                "<path>",
            ),
            (
                Regex::new(
                    r#"(?:/home/|/Users/|/root/|/tmp/|/var/|/mnt/|/media/|/run/|/private/|/Volumes/|/opt/|/srv/)[^\s'"<>]*"#,
                )
                .unwrap(),
                "<path>",
            ),
            (
                Regex::new(r#"(?i)(session|token|key)=[^&\s'"]+"#).unwrap(),
                "$1=<redacted>",
            ),
        ]
    });
    let mut out = s.to_string();
    for (re, rep) in res {
        out = re.replace_all(&out, *rep).into_owned();
    }
    out
}

pub fn opt(s: Option<String>) -> Option<String> {
    s.map(|s| paths(&s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_paths_and_tokens() {
        assert_eq!(
            paths("can't open /home/sam/.local/share/x/library/r1/a.mp4: missing"),
            "can't open <path> missing"
        );
        assert_eq!(
            paths(r"no such file C:\Users\Sam\AppData\Local\x\a.wav"),
            "no such file <path>"
        );
        assert_eq!(
            paths("GET https://c.example/p1/?session=abc123 failed"),
            "GET https://c.example/p1/?session=<redacted> failed"
        );
        assert_eq!(paths("decoding failed"), "decoding failed");
    }
}
