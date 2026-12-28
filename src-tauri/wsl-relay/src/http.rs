//! Just enough HTTP for the relay: an error Docker clients print, and a GET for `check`.

use std::io::{self, Read, Write};

use crate::json;

/// The most of a response `get` reads; `/version` is about 1 KB.
const MAX_RESPONSE: usize = 1 << 20;

/// An error in the shape the Docker daemon answers with, so `docker` prints
/// "Error response from daemon: <message>" rather than a broken connection.
pub fn error_response(message: &str) -> Vec<u8> {
    let body = format!("{{\"message\":{}}}", json::string(message));
    format!("HTTP/1.1 502 Bad Gateway\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes()
}

#[derive(Debug, PartialEq)]
pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

/// Sends `GET path` on a fresh connection and reads the answer to its end.
pub fn get<S: Read + Write>(conn: &mut S, path: &str) -> io::Result<Response> {
    write!(conn, "GET {path} HTTP/1.1\r\nHost: docker\r\nUser-Agent: quayside-wsl-relay\r\nConnection: close\r\n\r\n")?;
    conn.flush()?;
    let mut raw = Vec::new();
    conn.take(MAX_RESPONSE as u64 + 1).read_to_end(&mut raw)?;
    if raw.len() > MAX_RESPONSE {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "the answer is too big"));
    }
    parse(&raw)
}

fn bad(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("the answer isn't HTTP: {what}"))
}

/// Parses a whole response read until the server closed the connection.
pub fn parse(raw: &[u8]) -> io::Result<Response> {
    let end = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(|| bad("no end of headers"))?;
    let head = std::str::from_utf8(&raw[..end]).map_err(|_| bad("headers aren't text"))?;
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap_or_default();
    let status =
        status_line.split(' ').nth(1).and_then(|s| s.parse::<u16>().ok()).filter(|_| status_line.starts_with("HTTP/1.")).ok_or_else(|| bad("no status"))?;
    let header =
        |name: &str| lines.clone().find_map(|l| l.split_once(':').filter(|(k, _)| k.trim().eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_string()));
    let rest = &raw[end + 4..];
    let body = if header("transfer-encoding").is_some_and(|v| v.eq_ignore_ascii_case("chunked")) {
        dechunk(rest)?
    } else if let Some(len) = header("content-length").and_then(|v| v.parse::<usize>().ok()) {
        rest.get(..len).ok_or_else(|| bad("the body is cut short"))?.to_vec()
    } else {
        rest.to_vec()
    };
    Ok(Response { status, body })
}

fn dechunk(mut rest: &[u8]) -> io::Result<Vec<u8>> {
    let mut body = Vec::new();
    loop {
        let line_end = rest.windows(2).position(|w| w == b"\r\n").ok_or_else(|| bad("a chunk has no size"))?;
        let size_text = std::str::from_utf8(&rest[..line_end]).map_err(|_| bad("a chunk size isn't text"))?;
        let size = usize::from_str_radix(size_text.split(';').next().unwrap_or_default().trim(), 16).map_err(|_| bad("a chunk size isn't a number"))?;
        rest = &rest[line_end + 2..];
        if size == 0 {
            return Ok(body);
        }
        body.extend_from_slice(rest.get(..size).ok_or_else(|| bad("a chunk is cut short"))?);
        rest = rest.get(size + 2..).ok_or_else(|| bad("a chunk is cut short"))?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_read_like_the_daemons() {
        let raw = error_response("Quayside isn't running. \"Open\" it.");
        let response = parse(&raw).unwrap();
        assert_eq!(response.status, 502);
        assert_eq!(String::from_utf8(response.body).unwrap(), r#"{"message":"Quayside isn't running. \"Open\" it."}"#);
    }

    #[test]
    fn reads_length_chunked_and_closed_bodies() {
        let fixed = parse(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nApi-Version: 1.47\r\n\r\nOKextra").unwrap();
        assert_eq!(fixed, Response { status: 200, body: b"OK".to_vec() });
        let chunked = parse(b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n4\r\n{\"a\"\r\n3;x=y\r\n:1}\r\n0\r\n\r\n").unwrap();
        assert_eq!(chunked.body, b"{\"a\":1}");
        let closed = parse(b"HTTP/1.0 404 Not Found\r\n\r\nnope").unwrap();
        assert_eq!(closed, Response { status: 404, body: b"nope".to_vec() });
        assert!(parse(b"SSH-2.0-OpenSSH\r\n\r\n").is_err());
        assert!(parse(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nshort").is_err());
    }

    #[test]
    fn get_asks_once_and_reads_to_the_end() {
        struct Fake {
            sent: Vec<u8>,
            answer: io::Cursor<Vec<u8>>,
        }
        impl Read for Fake {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                self.answer.read(buf)
            }
        }
        impl Write for Fake {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                self.sent.extend_from_slice(buf);
                Ok(buf.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let mut fake = Fake { sent: Vec::new(), answer: io::Cursor::new(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nOK".to_vec()) };
        assert_eq!(get(&mut fake, "/_ping").unwrap().body, b"OK");
        let sent = String::from_utf8(fake.sent).unwrap();
        assert!(sent.starts_with("GET /_ping HTTP/1.1\r\n") && sent.contains("Connection: close") && sent.ends_with("\r\n\r\n"), "{sent}");
    }
}
