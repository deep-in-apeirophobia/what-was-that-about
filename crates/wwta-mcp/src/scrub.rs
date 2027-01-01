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
        // The last segment of a path: up to its last extension (file names may hold spaces,
        // dots and apostrophes, "2026.12.20 Prof's intro.mp4"), or else words joined by
        // spaces ("Sam Smith", "Lecture (1).001") up to a `:`. Apostrophes are part of
        // names (O'Brien) everywhere. An extension holds a letter, so a date's ".20" isn't one.
        // Where the end is unclear this takes more of the sentence, never less of the path.
        let ext = r"\.[0-9]{0,4}[A-Za-z][A-Za-z0-9]{0,4}\b";
        let last_win = format!(
            r#"(?:[^\\\r\n"<>|:]*{ext}|[^\s"<>|:\\]+(?: +[^\s"<>|:\\]+)*|)"#
        );
        // a `:` may be part of a POSIX name ("12:30.wav", "Lecture: Sam.wav")
        let c = r#"[^/\s"<>]"#;
        let last_posix =
            format!(r#"(?:{c}+(?: +{c}+)*{ext}|[^\s"<>/:]+(?: +[^\s"<>/:]+)*|)"#);
        // a folder name may hold spaces, several in a row too, but " to /" between two paths doesn't make one
        let dir = r#"[^/\s"<>]+(?: +[^/\s"<>]+)*/"#;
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
            // C:/… (not a scheme: those have more than one letter)
            (
                Regex::new(&format!(r"(?i)\b[A-Z]:/(?:{dir})*{last_posix}")).unwrap(),
                "<path>",
            ),
            // a POSIX path doesn't follow a letter, digit or `.%~-_`, so a link's own path
            // (after its host) isn't taken for one, while `file:///home/…`, backticks and
            // brackets are
            (
                Regex::new(&format!(
                    r#"(^|[^\w.%~-])(?:/home/|/Users/|/root/|/tmp/|/var/|/mnt/|/media/|/run/|/private/|/Volumes/|/opt/|/srv/)(?:{dir})*{last_posix}"#
                ))
                .unwrap(),
                "${1}<path>",
            ),
            // any other root (/data/…, /nix/…), where a path can start: after a space, quote,
            // bracket or `=`, or in a file:// link. With at least one folder or an extension,
            // so "/mcp" stays.
            (
                Regex::new(&format!(
                    r#"(^|[\s'"`(\[=,;]|file://)/(?:(?:{dir})+{last_posix}|{c}+{ext})"#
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
        // dots inside the name
        for name in [
            "2026.12.20 John Smith.mp4",
            "Dr.Smith notes.mp4",
            "2026.12.20 John Smith",
            "v1.2 Dr. Sam (final).wav",
            "Lecture (John Smith).001",
            "Lecture (John Smith)",
        ] {
            assert_eq!(
                paths(&format!(r"opening C:\Users\Sam\{name}: access denied")),
                "opening <path>: access denied"
            );
            assert_eq!(
                paths(&format!("opening /home/sam/{name}: access denied")),
                "opening <path>: access denied"
            );
        }
        for name in ["Lecture 12:30 Sam.mp4", "Lecture: John Smith.wav"] {
            assert_eq!(
                paths(&format!("opening /home/sam/{name}: gone")),
                "opening <path>: gone"
            );
        }
        // several spaces in a row, in a folder and in the name
        for p in [
            "/home/Sam  Smith/lecture.wav",
            "/home/sam/week   1/Sam  Smith.wav",
            "/home/sam/Sam  Smith",
            "/data/Sam  Smith/talk  1.mp4",
            "D:/Sam  Smith/talk  1",
            r"C:\Users\Sam  Smith\talk  1",
        ] {
            assert_eq!(paths(&format!("opening {p}: gone")), "opening <path>: gone");
        }
        assert_eq!(
            paths("can't rename /tmp/a  b.part  to  /home/sam/a.wav: denied"),
            "can't rename <path>  to  <path>: denied"
        );
        // after an extension the rest of the message stays
        assert_eq!(
            paths("can't open /home/sam/a.wav (os error 2)"),
            "can't open <path> (os error 2)"
        );
        // any root folder, and drives with forward slashes
        for p in [
            "/data/sam/private.mp4",
            "/data/Sam Smith/talk 1.mp4",
            "/nas/x/2026.12.20 John Smith.mp4",
            "/private.mp4",
            "D:/Lectures/Sam Smith.mp4",
        ] {
            assert_eq!(
                paths(&format!("can't open {p}: gone")),
                "can't open <path>: gone"
            );
            assert_eq!(paths(&format!("can't open '{p}'")), "can't open '<path>'");
        }
        assert_eq!(
            paths("file:///data/sam/a.mp4 failed"),
            "file://<path> failed"
        );
        // links, fractions and single names stay
        for s in [
            "HTTP 404 for https://lms.example/data/course/v.mp4 (gone)",
            "see http://127.0.0.1:47821/mcp",
            "audio/wav and 3/4 of 12/20/2026",
            "POST /mcp failed",
            "wwta://recording/r1/transcript",
        ] {
            assert_eq!(paths(s), s);
        }
    }
}
