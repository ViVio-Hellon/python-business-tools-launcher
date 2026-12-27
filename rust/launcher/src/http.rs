//! この端末 (127.0.0.1) のツールにだけ話す、小さな HTTP の呼び出し。
//!
//! **プロキシを通さない** (連携契約 v1 §4)。標準ライブラリの TCP で直接つなぐので、
//! 環境変数のプロキシ設定にも左右されない。127.0.0.1 と localhost 以外へはつながない。

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalUrl {
    pub host: String,
    pub port: u16,
    pub path: String,
}

/// `http://127.0.0.1:<ポート>/…` か `http://localhost:<ポート>/…` だけを受け付ける
pub fn parse_local(url: &str) -> Option<LocalUrl> {
    let rest = url.strip_prefix("http://")?;
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (host, port) = authority.rsplit_once(':')?;
    if host != "127.0.0.1" && host != "localhost" {
        return None;
    }
    let port: u16 = port.parse().ok()?;
    if port == 0 {
        return None;
    }
    Some(LocalUrl { host: host.into(), port, path: path.into() })
}

pub fn get(url: &str, timeout: Duration) -> std::io::Result<Response> {
    request("GET", url, None, &[], timeout)
}

pub fn post_json(url: &str, body: &str, headers: &[(&str, &str)], timeout: Duration) -> std::io::Result<Response> {
    request("POST", url, Some(body), headers, timeout)
}

fn request(method: &str, url: &str, body: Option<&str>, headers: &[(&str, &str)], timeout: Duration) -> std::io::Result<Response> {
    let u = parse_local(url).ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "この端末の URL ではありません"))?;
    let addr: SocketAddr = format!("127.0.0.1:{}", u.port).parse().unwrap();
    let mut stream = TcpStream::connect_timeout(&addr, timeout)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    let body = body.unwrap_or("");
    let mut req = format!(
        "{method} {} HTTP/1.1\r\nHost: {}:{}\r\nConnection: close\r\nAccept: application/json\r\n",
        u.path, u.host, u.port
    );
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    if method == "POST" {
        req.push_str(&format!("Content-Type: application/json\r\nContent-Length: {}\r\n", body.len()));
    }
    req.push_str("\r\n");
    req.push_str(body);
    stream.write_all(req.as_bytes())?;
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw)?;
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, rest) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let status = head.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    let chunked = head.to_lowercase().contains("transfer-encoding: chunked");
    let body = if chunked { dechunk(rest) } else { rest.to_string() };
    Ok(Response { status, body })
}

fn dechunk(mut text: &str) -> String {
    let mut out = String::new();
    loop {
        let Some((size, rest)) = text.split_once("\r\n") else { break };
        let Ok(n) = usize::from_str_radix(size.trim(), 16) else { break };
        if n == 0 || rest.len() < n {
            break;
        }
        out.push_str(&rest[..n]);
        text = rest[n..].trim_start_matches("\r\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn この端末の_url_だけ() {
        assert_eq!(parse_local("http://127.0.0.1:54321/").unwrap().port, 54321);
        assert_eq!(parse_local("http://127.0.0.1:8733/api/health").unwrap().path, "/api/health");
        assert!(parse_local("http://192.168.0.5:80/").is_none());
        assert!(parse_local("https://127.0.0.1:443/").is_none());
        assert!(parse_local("http://127.0.0.1.evil.example:80/").is_none());
        assert!(parse_local("http://127.0.0.1:0/").is_none());
    }
}
