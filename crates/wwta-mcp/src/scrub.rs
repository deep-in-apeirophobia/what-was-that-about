//! Keeps file paths out of what agents read. Results never carry the library's paths; error
//! texts and job messages come from the app's own errors, which can name a file (the
//! library folder, the user's home), so they pass through [`paths`] first.

use std::sync::OnceLock;

use regex::Regex;

/// `s` with absolute paths (Windows, UNC and POSIX) replaced by `<path>`, the query string of
/// every link redacted, and `token=`, `session=`, `key=`, `signature=`, `sig=`, `checksum=`
/// and `x-amz-…=` values redacted.
pub fn paths(s: &str) -> String {
    static RES: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    let res = RES.get_or_init(|| {
        // the last segment of a path: up to its extension (file names may hold spaces),
        // or else up to the next space
        let last_win = r#"(?:[^\\\r\n'"<>|:]*?\.[A-Za-z0-9]{1,5}\b|[^\s'"<>|:\\]*)"#;
        let last_posix = r#"(?:[^/\r\n'"<>]*?\.[A-Za-z0-9]{1,5}\b|[^\s'"<>/]*)"#;
        vec![
            // folders may hold spaces ("What Was That About", a user's full name)
            (
                Regex::new(&format!(r#"(?i)\b[A-Z]:\\(?:[^\\\r\n'"<>|:]*\\)*{last_win}"#))
                    .unwrap(),
                "<path>",
            ),
            // \\?\C:\… and network shares \\server\share\…
            (
                Regex::new(&format!(
                    r#"\\\\[^\\\s'"<>|]+\\(?:[^\\\r\n'"<>|:]*\\)*{last_win}"#
                ))
                .unwrap(),
                "<path>",
            ),
            (
                Regex::new(&format!(
                    r#"(?:/home/|/Users/|/root/|/tmp/|/var/|/mnt/|/media/|/run/|/private/|/Volumes/|/opt/|/srv/)(?:[^/\r\n'"<>]*/)*{last_posix}"#
                ))
                .unwrap(),
                "<path>",
            ),
            // a link's query can carry a session or a signed-URL credential
            (
                Regex::new(r#"(?i)(https?://[^\s?#'"<>]+)\?[^\s'"<>]*"#).unwrap(),
                "$1?<redacted>",
            ),
            (
                Regex::new(r#"(?i)\b(session|token|key|signature|sig|checksum|x-amz-[a-z-]+)=[^&\s'"]+"#)
                    .unwrap(),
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
            "can't open <path>: missing"
        );
        assert_eq!(
            paths(r"no such file C:\Users\Sam\AppData\Local\x\a.wav"),
            "no such file <path>"
        );
        assert_eq!(
            paths("GET https://c.example/p1/?session=abc123 failed"),
            "GET https://c.example/p1/?<redacted> failed"
        );
        assert_eq!(paths("decoding failed"), "decoding failed");
        assert_eq!(
            paths(r"can't read D:\Lectures\Sam Smith interview.mp3: gone"),
            "can't read <path>: gone"
        );
        assert_eq!(
            paths(r"no such file \\nas\share\Sam Smith\week 1.mp4"),
            "no such file <path>"
        );
        assert_eq!(
            paths("HTTP 403 for https://s3.example/v.mp4?X-Amz-Signature=abc&x=1 (forbidden)"),
            "HTTP 403 for https://s3.example/v.mp4?<redacted> (forbidden)"
        );
        assert_eq!(paths("bad sig=abcdef here"), "bad sig=<redacted> here");
        assert_eq!(
            paths(
                r"can't read C:\Users\Sam Smith\AppData\Local\What Was That About\library\r1\a.wav"
            ),
            "can't read <path>"
        );
        assert_eq!(
            paths("no file /Users/Sam Smith/Music/talk 1.mp3 here"),
            "no file <path> here"
        );
    }
}
