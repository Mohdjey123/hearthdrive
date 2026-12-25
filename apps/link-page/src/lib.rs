//! Downloads a "Link from this PC" share straight from the computer that has
//! it, in the browser.
//!
//! The link's `#` part (which browsers never send to the page's server) names
//! the computer by its iroh key, the link, and a secret token:
//!
//! ```text
//! #1.<computer key>.<link id>.<token>[.<relay URL, base64url>]
//! ```
//!
//! The page dials that key over iroh. Browsers cannot send UDP, so the
//! connection always goes through a relay, but it is QUIC with TLS bound to
//! the computer's key: the relay forwards packets it cannot read, and nobody
//! else can pretend to be the computer.
//!
//! Each request is one bidirectional stream. The page writes a 4-byte
//! big-endian length and a JSON request, then finishes its side. The
//! computer answers with a length and a JSON header; for a download the
//! file's bytes follow until the stream ends. Review links have more to ask
//! (pieces of a video, comments): the page writes those requests itself.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use iroh::endpoint::{Connection, presets};
use iroh::{Endpoint, EndpointAddr, PublicKey, RelayMode, RelayUrl, TransportAddr};
use serde_json::{Value, json};
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{JsFuture, future_to_promise};

/// Must match `nexus_network::LINK_ALPN`.
const ALPN: &[u8] = b"hearthdrive/link/1";
const MAX_HEADER: usize = 64 * 1024;
const CHUNK: usize = 256 * 1024;

struct Parsed {
    node: PublicKey,
    link: String,
    token: String,
    relay: Option<RelayUrl>,
}

fn parse(fragment: &str) -> Result<Parsed, String> {
    let bad = || "This link is not complete. Ask for it again.".to_string();
    let fragment = fragment.trim().trim_start_matches('#');
    let parts: Vec<&str> = fragment.split('.').collect();
    if !(4..=5).contains(&parts.len()) || parts[0] != "1" {
        return Err(bad());
    }
    let key: [u8; 32] = URL_SAFE_NO_PAD.decode(parts[1]).ok().and_then(|b| b.try_into().ok()).ok_or_else(bad)?;
    let node = PublicKey::from_bytes(&key).map_err(|_| bad())?;
    let ok = |s: &str| !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if !ok(parts[2]) || !ok(parts[3]) {
        return Err(bad());
    }
    let relay = match parts.get(4) {
        Some(r) => {
            let text = URL_SAFE_NO_PAD.decode(r).ok().and_then(|b| String::from_utf8(b).ok()).ok_or_else(bad)?;
            if !text.starts_with("https://") {
                return Err(bad());
            }
            Some(text.parse::<RelayUrl>().map_err(|_| bad())?)
        }
        None => None,
    };
    Ok(Parsed { node, link: parts[2].to_string(), token: parts[3].to_string(), relay })
}

struct Inner {
    endpoint: Endpoint,
    conn: Connection,
    link: String,
    token: String,
}

/// An open connection to the computer a link points to.
#[wasm_bindgen]
pub struct Link {
    inner: Rc<Inner>,
}

fn err(e: impl std::fmt::Display) -> JsValue {
    JsValue::from_str(&e.to_string())
}

/// Sends one request and reads the computer's JSON header.
async fn request(inner: &Inner, mut body: Value) -> Result<(Value, iroh::endpoint::RecvStream), String> {
    body["link"] = json!(inner.link);
    body["token"] = json!(inner.token);
    let body = serde_json::to_vec(&body).map_err(|e| e.to_string())?;
    let lost = |e: &dyn std::fmt::Display| format!("The connection to the computer was lost ({e})");
    let (mut send, mut recv) = inner.conn.open_bi().await.map_err(|e| lost(&e))?;
    send.write_all(&(body.len() as u32).to_be_bytes()).await.map_err(|e| lost(&e))?;
    send.write_all(&body).await.map_err(|e| lost(&e))?;
    send.finish().map_err(|e| lost(&e))?;
    let mut len = [0u8; 4];
    recv.read_exact(&mut len).await.map_err(|e| lost(&e))?;
    let len = u32::from_be_bytes(len) as usize;
    if len > MAX_HEADER {
        return Err("The computer sent an unexpected answer".into());
    }
    let mut header = vec![0u8; len];
    recv.read_exact(&mut header).await.map_err(|e| lost(&e))?;
    let header: Value = serde_json::from_slice(&header).map_err(|_| "The computer sent an unexpected answer".to_string())?;
    Ok((header, recv))
}

/// Hands what follows a header to `sink`, piece by piece (a `Uint8Array`).
/// When `sink` returns a promise it is awaited before more is read, so a
/// slow disk slows the download instead of filling memory.
async fn pump(mut recv: iroh::endpoint::RecvStream, sink: &js_sys::Function, expected: u64) -> Result<(), JsValue> {
    let mut got = 0u64;
    while let Some(bytes) =
        recv.read_chunk(CHUNK).await.map_err(|e| err(format!("The connection to the computer was lost ({e})")))?
    {
        got += bytes.len() as u64;
        let ret = sink.call1(&JsValue::NULL, &js_sys::Uint8Array::from(bytes.as_ref()))?;
        if let Ok(promise) = ret.dyn_into::<js_sys::Promise>() {
            JsFuture::from(promise).await?;
        }
    }
    if got != expected {
        return Err(err("The download stopped before the end. Try again."));
    }
    Ok(())
}

fn object(body: &str) -> Result<Value, JsValue> {
    serde_json::from_str(body).ok().filter(Value::is_object).ok_or_else(|| err("Not a request"))
}

#[wasm_bindgen]
impl Link {
    /// Connects to the computer named in the link's `#` part.
    pub async fn open(fragment: String) -> Result<Link, JsValue> {
        console_error_panic_hook::set_once();
        let parsed = parse(&fragment).map_err(err)?;
        let builder = match &parsed.relay {
            // The computer uses its own relay and is found through it.
            Some(relay) => Endpoint::builder(presets::Minimal).relay_mode(RelayMode::custom([relay.clone()])),
            // The public relays; the computer's current one is looked up by key.
            None => Endpoint::builder(presets::N0),
        };
        let endpoint = builder.bind().await.map_err(err)?;
        let addr = EndpointAddr::from_parts(parsed.node, parsed.relay.iter().cloned().map(TransportAddr::Relay));
        let conn = endpoint.connect(addr, ALPN).await.map_err(|e| err(format!("Could not reach the computer ({e})")))?;
        Ok(Link { inner: Rc::new(Inner { endpoint, conn, link: parsed.link, token: parsed.token }) })
    }

    /// What the link holds: resolves to a JSON string such as
    /// `{"ok":true,"name":"a.pdf","size":123,"mime":"application/pdf"}` or
    /// `{"ok":false,"error":"password","message":"…"}`.
    pub fn info(&self, password: Option<String>) -> js_sys::Promise {
        let inner = self.inner.clone();
        future_to_promise(async move {
            let (header, _) = request(&inner, json!({ "op": "info", "password": password })).await.map_err(err)?;
            Ok(JsValue::from_str(&header.to_string()))
        })
    }

    /// Sends a request (JSON) and resolves to the computer's JSON answer.
    pub fn ask(&self, body: String) -> js_sys::Promise {
        let inner = self.inner.clone();
        future_to_promise(async move {
            let (header, _) = request(&inner, object(&body)?).await.map_err(err)?;
            Ok(JsValue::from_str(&header.to_string()))
        })
    }

    /// Sends a request (JSON) whose answer is followed by bytes, which go to
    /// `sink`; `begun` is called when the answer arrives. Resolves to the
    /// JSON header (`ok: false` when refused).
    pub fn fetch(&self, body: String, sink: js_sys::Function, begun: js_sys::Function) -> js_sys::Promise {
        let inner = self.inner.clone();
        future_to_promise(async move {
            let (header, recv) = request(&inner, object(&body)?).await.map_err(err)?;
            if header["ok"] == json!(true) {
                begun.call0(&JsValue::NULL)?;
                pump(recv, &sink, header["length"].as_u64().unwrap_or(0)).await?;
            }
            Ok(JsValue::from_str(&header.to_string()))
        })
    }

    /// Downloads from `offset`, handing the bytes to `sink` (see `pump`).
    /// Resolves to the JSON header (`ok: false` when refused).
    pub fn download(&self, password: Option<String>, offset: f64, sink: js_sys::Function) -> js_sys::Promise {
        let inner = self.inner.clone();
        future_to_promise(async move {
            let offset = offset.max(0.0) as u64;
            let (header, recv) =
                request(&inner, json!({ "op": "get", "password": password, "offset": offset })).await.map_err(err)?;
            if header["ok"] != json!(true) {
                return Ok(JsValue::from_str(&header.to_string()));
            }
            let expected = header["size"].as_u64().unwrap_or(0).saturating_sub(offset);
            pump(recv, &sink, expected).await?;
            Ok(JsValue::from_str(&header.to_string()))
        })
    }

    /// `relay` or `direct`: how the connection flows now.
    pub fn route(&self) -> String {
        let paths = self.inner.conn.paths();
        match paths.iter().find(|p| p.is_selected()) {
            Some(p) if !p.is_relay() => "direct".into(),
            _ => "relay".into(),
        }
    }

    pub fn close(&self) -> js_sys::Promise {
        let inner = self.inner.clone();
        future_to_promise(async move {
            inner.conn.close(0u32.into(), b"done");
            inner.endpoint.close().await;
            Ok(JsValue::UNDEFINED)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_are_parsed() {
        let key = URL_SAFE_NO_PAD.encode(iroh::SecretKey::from_bytes(&[7u8; 32]).public().as_bytes());
        let p = parse(&format!("#1.{key}.abc-1.tok_2")).unwrap();
        assert_eq!((p.link.as_str(), p.token.as_str()), ("abc-1", "tok_2"));
        assert!(p.relay.is_none());
        let relay = URL_SAFE_NO_PAD.encode("https://relay.example.com/");
        assert!(parse(&format!("1.{key}.a.b.{relay}")).unwrap().relay.is_some());
        let plain = URL_SAFE_NO_PAD.encode("http://relay.example.com/");
        assert!(parse(&format!("1.{key}.a.b.{plain}")).is_err());
        assert!(parse(&format!("2.{key}.a.b")).is_err());
        assert!(parse("1.nope.a.b").is_err());
        assert!(parse(&format!("1.{key}.a/b.c")).is_err());
    }
}
