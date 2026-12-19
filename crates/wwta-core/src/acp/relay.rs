//! The stdio side of the tool bridge. An agent starts MCP servers as child processes that
//! speak over stdin/stdout; the one we name is the app itself, run as
//! `<app> --wwta-tool-relay <port>` with the token in `WWTA_RELAY_TOKEN`. It connects to the
//! bridge on 127.0.0.1:<port>, sends the token as the first line, then only copies bytes both
//! ways until either side closes. Chunk A2 fills this in.

/// The command-line flag that makes the app run [`run_relay`] and nothing else.
pub const RELAY_FLAG: &str = "--wwta-tool-relay";
/// Environment variable carrying the bridge's one-time token.
pub const TOKEN_ENV: &str = "WWTA_RELAY_TOKEN";

/// Blocking: stdin → socket, socket → stdout, until EOF on either.
pub fn run_relay(port: u16, token: &str) -> std::io::Result<()> {
    let _ = (port, token);
    Err(std::io::Error::other("not implemented"))
}

/// For `main`: when the arguments after the program are [`RELAY_FLAG`] `<port>`, run the
/// relay and return its exit code; otherwise None.
pub fn relay_main(mut args: impl Iterator<Item = String>) -> Option<i32> {
    if args.next().as_deref() != Some(RELAY_FLAG) {
        return None;
    }
    let Some(port) = args.next().and_then(|p| p.parse::<u16>().ok()) else {
        eprintln!("usage: {RELAY_FLAG} <port>");
        return Some(2);
    };
    let token = std::env::var(TOKEN_ENV).unwrap_or_default();
    Some(match run_relay(port, &token) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("tool relay: {e}");
            1
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_flag_starts_the_relay() {
        let args = |a: &[&str]| {
            a.iter()
                .map(|s| s.to_string())
                .collect::<Vec<_>>()
                .into_iter()
        };
        assert_eq!(relay_main(args(&[])), None);
        assert_eq!(relay_main(args(&["--probe-gpus"])), None);
        assert_eq!(relay_main(args(&[RELAY_FLAG, "x"])), Some(2));
    }
}
