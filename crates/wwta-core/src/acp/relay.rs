//! The stdio side of the tool bridge. An agent starts MCP servers as child processes that
//! speak over stdin/stdout; the one we name is the app itself, run as
//! `<app> --wwta-tool-relay <port>` with the token in `WWTA_RELAY_TOKEN`. It connects to the
//! bridge on 127.0.0.1:<port>, sends the token as the first line, then only copies bytes both
//! ways until either side closes. It never looks at what it copies.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream};

/// The command-line flag that makes the app run [`run_relay`] and nothing else.
pub const RELAY_FLAG: &str = "--wwta-tool-relay";
/// Environment variable carrying the bridge's one-time token.
pub const TOKEN_ENV: &str = "WWTA_RELAY_TOKEN";

/// Blocking: stdin → socket, socket → stdout, until EOF on either.
pub fn run_relay(port: u16, token: &str) -> std::io::Result<()> {
    if token.is_empty() || token.contains(['\n', '\r']) {
        return Err(std::io::Error::other(format!("{TOKEN_ENV} is not set")));
    }
    relay(port, token, std::io::stdin(), std::io::stdout())
}

/// [`run_relay`] over any streams. Returns when the bridge closes the connection, or after
/// `input` ends and the bridge has answered everything.
fn relay<I, O>(port: u16, token: &str, mut input: I, mut output: O) -> std::io::Result<()>
where
    I: Read + Send + 'static,
    O: Write,
{
    let mut socket = TcpStream::connect(("127.0.0.1", port))?;
    socket.set_nodelay(true)?;
    socket.write_all(format!("{token}\n").as_bytes())?;
    let mut upstream = socket.try_clone()?;
    // A plain thread: it may stay blocked reading stdin after the bridge has closed, and the
    // process exits without waiting for it.
    std::thread::spawn(move || {
        let mut buf = [0u8; 16 * 1024];
        loop {
            match input.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if upstream.write_all(&buf[..n]).is_err() {
                        break;
                    }
                }
            }
        }
        let _ = upstream.shutdown(Shutdown::Write);
    });
    let mut buf = [0u8; 16 * 1024];
    loop {
        let n = match socket.read(&mut buf) {
            Ok(0) => return Ok(()),
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            // the bridge going away mid-run is a normal end for us
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => return Ok(()),
            Err(e) => return Err(e),
        };
        output.write_all(&buf[..n])?;
        output.flush()?;
    }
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
    use std::io::{BufRead, BufReader, Cursor};
    use std::net::TcpListener;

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

    #[test]
    fn refuses_to_run_without_a_token() {
        assert!(run_relay(1, "").is_err());
        assert!(run_relay(1, "a\nb").is_err());
    }

    #[test]
    fn sends_the_token_then_pipes_both_ways() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let bridge = std::thread::spawn(move || {
            let (s, _) = listener.accept().unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut lines = vec![];
            for _ in 0..3 {
                let mut l = String::new();
                r.read_line(&mut l).unwrap();
                lines.push(l);
            }
            let mut w = s;
            w.write_all(b"{\"reply\":1}\n").unwrap();
            // wait for the relay to close its side after stdin ended
            let mut rest = String::new();
            r.read_to_string(&mut rest).unwrap();
            (lines, rest)
        });
        let input = Cursor::new(b"{\"a\":1}\n{\"b\":2}\n".to_vec());
        let mut out = Vec::new();
        relay(port, "tok", input, &mut out).unwrap();
        let (lines, rest) = bridge.join().unwrap();
        assert_eq!(lines, ["tok\n", "{\"a\":1}\n", "{\"b\":2}\n"]);
        assert_eq!(rest, "");
        assert_eq!(out, b"{\"reply\":1}\n");
    }

    #[test]
    fn fails_when_nothing_listens() {
        let port = {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        let out = Vec::new();
        assert!(relay(port, "tok", Cursor::new(vec![]), out).is_err());
    }
}
