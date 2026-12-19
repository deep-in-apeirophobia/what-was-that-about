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
            // folders may hold spaces ("What Was That About", a user's full name): take
            // everything up to the last backslash, then the file name
            (
                Regex::new(r#"(?i)\b[A-Z]:\\(?:[^\\\r\n'"<>|:]*\\)*[^\s'"<>|:\\]*"#).unwrap(),
                "<path>",
            ),
            (
                Regex::new(r#"\\\\\?\\[^\s'"<>|]+"#).unwrap(),
                "<path>",
            ),
            (
                Regex::new(
                    r#"(?:/home/|/Users/|/root/|/tmp/|/var/|/mnt/|/media/|/run/|/private/|/Volumes/|/opt/|/srv/)(?:[^/\r\n'"<>]*/)*[^\s'"<>/]*"#,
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
        assert_eq!(
            paths(
                r"can't read C:\Users\Sam Smith\AppData\Local\What Was That About\library\r1\a.wav"
            ),
            "can't read <path>"
        );
        assert_eq!(
            paths("no file /Users/Sam Smith/Music/talk 1.mp3 here"),
            "no file <path> 1.mp3 here"
        );
    }
}
