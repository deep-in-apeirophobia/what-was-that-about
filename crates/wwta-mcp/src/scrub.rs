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
        // The last segment of a path: up to its extension (file names may hold spaces and
        // apostrophes, "Prof's intro.mp4"), or else words joined by single spaces ("Sam
        // Smith") up to a `:` or `(`. Apostrophes are part of names (O'Brien) everywhere.
        let last_win =
            r#"(?:[^\\\r\n"<>|:]*?\.[A-Za-z0-9]{1,5}\b|[^\s"<>|:(\\]+(?: [^\s"<>|:(\\]+)*|)"#;
        let last_posix =
            r#"(?:[^/\s"<>]+(?: [^/\s"<>]+)*?\.[A-Za-z0-9]{1,5}\b|[^\s"<>/:(]+(?: [^\s"<>/:(]+)*|)"#;
        vec![
            // a link's query can carry a session or a signed-URL credential (first, before
            // the path rules can take the link's path apart)
            (
                Regex::new(r#"(?i)(\b[a-z][a-z0-9+.-]*://[^\s?#'"<>]+)\?[^\s'"<>]*"#).unwrap(),
                "$1?<redacted>",
            ),
            // folders may hold spaces ("What Was That About", a user's full name)
            (
                Regex::new(&format!(r#"(?i)\b[A-Z]:\\(?:[^\\\r\n"<>|:]*\\)*{last_win}"#))
                    .unwrap(),
                "<path>",
            ),
            // \\?\C:\… and network shares \\server\share\…
            (
                Regex::new(&format!(
                    r#"\\\\[^\\\s"<>|]+\\(?:[^\\\r\n"<>|:]*\\)*{last_win}"#
                ))
                .unwrap(),
                "<path>",
            ),
            // a POSIX path doesn't follow a letter, digit or `.%~-_`, so a link's own path
            // (after its host) isn't taken for one, while `file:///home/…`, backticks and
            // brackets are; a folder name may hold single spaces, but " to /" between two
            // paths doesn't make one
            (
                Regex::new(&format!(
                    r#"(^|[^\w.%~-])(?:/home/|/Users/|/root/|/tmp/|/var/|/mnt/|/media/|/run/|/private/|/Volumes/|/opt/|/srv/)(?:[^/\s"<>]+(?: [^/\s"<>]+)*/)*{last_posix}"#
                ))
                .unwrap(),
                "${1}<path>",
            ),
            // no `\b`: `wstoken=`, `sesskey=` and `MoodleSession=` must match too
            (
                Regex::new(r#"(?i)(session|token|key|signature|sig|checksum|x-amz-[a-z-]+)=[^&\s'"]+"#)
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
            paths("file:///home/sam/Lecture.mp4 failed"),
            "file://<path> failed"
        );
        assert_eq!(paths("can't open `/home/sam/a.wav`"), "can't open `<path>`");
        assert_eq!(paths("can't open [/home/sam/a.wav]"), "can't open [<path>]");
        assert_eq!(
            paths(
                r"can't read C:\Users\Sean O'Brien\AppData\Roaming\com.wwta\library\r1\a.wav: gone"
            ),
            "can't read <path>: gone"
        );
        assert_eq!(
            paths(r"can't read C:\Users\Sam\Music\Prof's intro.mp4: gone"),
            "can't read <path>: gone"
        );
        assert_eq!(
            paths("can't read /Users/Sean O'Brien/Library/x/a.wav: gone"),
            "can't read <path>: gone"
        );
        assert_eq!(
            paths("can't read /home/sam/library/r1/Prof's intro.mp4: gone"),
            "can't read <path>: gone"
        );
        assert_eq!(
            paths("no such directory /Users/Sam Smith"),
            "no such directory <path>"
        );
        assert_eq!(
            paths(r"no such folder C:\Users\Sam Smith"),
            "no such folder <path>"
        );
        assert_eq!(
            paths("can't open 'C:\\x\\a.wav' now"),
            "can't open '<path>' now"
        );
        assert_eq!(
            paths("https://lms.example/media/v.mp4?wstoken=abc failed"),
            "https://lms.example/media/v.mp4?<redacted> failed"
        );
        assert_eq!(
            paths("cookie MoodleSession=abc123 rejected, wstoken=x1 sesskey=y2"),
            "cookie MoodleSession=<redacted> rejected, wstoken=<redacted> sesskey=<redacted>"
        );
        assert_eq!(
            paths("failed: /home/sam/x/a.wav and /home/sam/y/b.wav"),
            "failed: <path> and <path>"
        );
        assert_eq!(
            paths("can't rename /tmp/x.part to /home/sam/a.wav: denied"),
            "can't rename <path> to <path>: denied"
        );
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
