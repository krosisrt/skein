//! The recording: asciicast v2 (https://docs.asciinema.org/manual/asciicast/v2/), output events
//! and resizes only, never input (D7). Replays in skein or with `asciinema play`.

use serde::Serialize;
use std::io::{self, Write};

/// asciicast v2 header (the file's first line).
#[derive(Serialize)]
pub struct CastHeader<'a> {
    pub version: u8,
    pub width: u16,
    pub height: u16,
    /// Unix seconds at the start.
    pub timestamp: i64,
    pub title: &'a str,
    pub env: CastEnv,
}

#[derive(Serialize)]
pub struct CastEnv {
    #[serde(rename = "TERM")]
    pub term: &'static str,
}

/// Writes events; output bytes are decoded as UTF-8 across chunk boundaries (an event must be
/// a JSON string), invalid bytes becoming U+FFFD.
pub struct CastWriter<W: Write> {
    out: W,
    pending: Vec<u8>,
}

impl<W: Write> CastWriter<W> {
    pub fn new(mut out: W, header: &CastHeader) -> io::Result<Self> {
        serde_json::to_writer(&mut out, header)?;
        out.write_all(b"\n")?;
        Ok(Self { out, pending: Vec::new() })
    }

    /// An output event at `t` seconds since the start.
    pub fn output(&mut self, t: f64, bytes: &[u8]) -> io::Result<()> {
        self.pending.extend_from_slice(bytes);
        let text = decode_utf8_prefix(&mut self.pending);
        if text.is_empty() {
            return Ok(());
        }
        self.event(t, "o", &text)
    }

    /// A resize event.
    pub fn resize(&mut self, t: f64, cols: u16, rows: u16) -> io::Result<()> {
        self.event(t, "r", &format!("{cols}x{rows}"))
    }

    fn event(&mut self, t: f64, kind: &str, data: &str) -> io::Result<()> {
        // Microsecond precision, as asciinema writes it.
        let t = (t * 1e6).round() / 1e6;
        serde_json::to_writer(&mut self.out, &(t, kind, data))?;
        self.out.write_all(b"\n")
    }

    pub fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

/// Takes the longest decodable prefix of `buf` as a String, leaving an incomplete trailing
/// sequence (at most 3 bytes) in `buf`. Invalid bytes become U+FFFD.
pub fn decode_utf8_prefix(buf: &mut Vec<u8>) -> String {
    let mut out = String::with_capacity(buf.len());
    let mut rest: &[u8] = buf;
    loop {
        match std::str::from_utf8(rest) {
            Ok(s) => {
                out.push_str(s);
                rest = &[];
                break;
            }
            Err(e) => {
                let (good, bad) = rest.split_at(e.valid_up_to());
                // Safe: from_utf8 said this prefix is valid.
                out.push_str(std::str::from_utf8(good).unwrap_or_default());
                match e.error_len() {
                    Some(n) => {
                        out.push('\u{FFFD}');
                        rest = &bad[n..];
                    }
                    None => {
                        rest = bad; // incomplete at the end: keep for the next chunk
                        break;
                    }
                }
            }
        }
    }
    let keep = rest.to_vec();
    *buf = keep;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header() -> CastHeader<'static> {
        CastHeader { version: 2, width: 80, height: 24, timestamp: 1_700_000_000, title: "t", env: CastEnv { term: "xterm-256color" } }
    }

    #[test]
    fn header_and_events_are_json_lines() {
        let mut buf = Vec::new();
        {
            let mut w = CastWriter::new(&mut buf, &header()).unwrap();
            w.output(0.5, b"hi\r\n").unwrap();
            w.resize(1.0, 100, 30).unwrap();
        }
        let text = String::from_utf8(buf).unwrap();
        let lines: Vec<serde_json::Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lines[0]["version"], 2);
        assert_eq!(lines[0]["width"], 80);
        assert_eq!(lines[0]["env"]["TERM"], "xterm-256color");
        assert_eq!(lines[1], serde_json::json!([0.5, "o", "hi\r\n"]));
        assert_eq!(lines[2], serde_json::json!([1.0, "r", "100x30"]));
    }

    #[test]
    fn utf8_split_is_carried_to_the_next_event() {
        let mut buf = Vec::new();
        {
            let mut w = CastWriter::new(&mut buf, &header()).unwrap();
            let s = "✓".as_bytes(); // 3 bytes
            w.output(0.1, &s[..1]).unwrap(); // nothing decodable yet: no event
            w.output(0.2, &s[1..]).unwrap();
        }
        let text = String::from_utf8(buf).unwrap();
        let events: Vec<&str> = text.lines().skip(1).collect();
        assert_eq!(events, [r#"[0.2,"o","✓"]"#]);
    }

    #[test]
    fn invalid_bytes_become_replacement_chars() {
        let mut b = vec![b'a', 0xff, b'b'];
        assert_eq!(decode_utf8_prefix(&mut b), "a\u{FFFD}b");
        assert!(b.is_empty());
    }
}
