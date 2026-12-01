//! A tiny HTTP abstraction for the auth and Helix code, so the whole token life cycle can be
//! tested against scripted responses without a network.
//!
//! The real implementation is blocking `ureq` like the rest of glint. Unlike the shared agent in
//! [`crate::net`], it does not turn 4xx/5xx into errors: the OAuth endpoints answer with
//! meaningful 400/401 bodies (`authorization_pending`, `Invalid refresh token`, ...).

use std::sync::OnceLock;
use std::time::Duration;

use anyhow::{Context as _, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
}

/// One request. `form` is sent as an `application/x-www-form-urlencoded` body (POST only).
#[derive(Clone, PartialEq, Eq)]
pub struct Request {
    pub method: Method,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub form: Vec<(String, String)>,
}

impl Request {
    pub fn get(url: impl Into<String>) -> Self {
        Self {
            method: Method::Get,
            url: url.into(),
            headers: Vec::new(),
            form: Vec::new(),
        }
    }

    pub fn post_form(url: impl Into<String>, form: &[(&str, &str)]) -> Self {
        Self {
            method: Method::Post,
            url: url.into(),
            headers: Vec::new(),
            form: form
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        }
    }

    pub fn header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.push((name.to_string(), value.into()));
        self
    }

    pub fn header_value(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub fn form_value(&self, name: &str) -> Option<&str> {
        self.form
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

/// Requests carry tokens (headers, form fields): never print them.
impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let path = self.url.split('?').next().unwrap_or("");
        write!(f, "{:?} {path} (headers and body redacted)", self.method)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Response {
    pub status: u16,
    /// Header names are lower-case.
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub fn json<T: serde::de::DeserializeOwned>(&self) -> Result<T> {
        serde_json::from_str(&self.body).context("parse JSON response")
    }

    /// The human readable part of an error body: Twitch uses `{"status":400,"message":"..."}`,
    /// RFC-style servers `{"error":"...","error_description":"..."}`.
    pub fn error_message(&self) -> String {
        let v: serde_json::Value = serde_json::from_str(&self.body).unwrap_or_default();
        ["message", "error", "error_description"]
            .iter()
            .find_map(|k| v.get(*k).and_then(|m| m.as_str()))
            .map(str::to_string)
            .unwrap_or_else(|| self.body.chars().take(200).collect())
    }
}

/// Anything that can perform a [`Request`]. Network failures are `Err`; any HTTP status is `Ok`.
pub trait Http: Send + Sync {
    fn send(&self, req: &Request) -> Result<Response>;
}

/// `application/x-www-form-urlencoded` / query-string encoding of one value.
pub fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn encode_pairs(pairs: &[(String, String)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", encode(k), encode(v)))
        .collect::<Vec<_>>()
        .join("&")
}

/// The real thing: blocking `ureq`, rustls, 20 s timeout, statuses are not errors.
pub struct UreqHttp;

fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .user_agent(crate::net::USER_AGENT)
            .timeout_global(Some(Duration::from_secs(20)))
            .http_status_as_error(false)
            .build()
            .into()
    })
}

impl Http for UreqHttp {
    fn send(&self, req: &Request) -> Result<Response> {
        let path = req.url.split('?').next().unwrap_or("").to_string();
        let mut resp = match req.method {
            Method::Get => {
                let mut b = agent().get(&req.url);
                for (k, v) in &req.headers {
                    b = b.header(k, v);
                }
                b.call()
            }
            Method::Post => {
                let mut b = agent()
                    .post(&req.url)
                    .header("Content-Type", "application/x-www-form-urlencoded");
                for (k, v) in &req.headers {
                    b = b.header(k, v);
                }
                b.send(encode_pairs(&req.form))
            }
        }
        .with_context(|| format!("request to {path}"))?;
        let status = resp.status().as_u16();
        let headers = resp
            .headers()
            .iter()
            .filter_map(|(k, v)| {
                Some((
                    k.as_str().to_ascii_lowercase(),
                    v.to_str().ok()?.to_string(),
                ))
            })
            .collect();
        let body = resp
            .body_mut()
            .with_config()
            .limit(crate::net::MAX_BODY)
            .read_to_string()
            .with_context(|| format!("read body of {path}"))?;
        Ok(Response {
            status,
            headers,
            body,
        })
    }
}

#[cfg(test)]
pub mod mock {
    //! Scripted responses for tests: each call pops the next one, every request is recorded.

    use std::collections::VecDeque;
    use std::sync::Mutex;

    use anyhow::{Result, anyhow};

    use super::{Http, Request, Response};

    #[derive(Default)]
    pub struct MockHttp {
        replies: Mutex<VecDeque<Result<Response, String>>>,
        pub requests: Mutex<Vec<Request>>,
    }

    impl MockHttp {
        pub fn new() -> Self {
            Self::default()
        }

        pub fn reply(&self, status: u16, body: &str) -> &Self {
            self.reply_with_headers(status, body, &[])
        }

        pub fn reply_with_headers(
            &self,
            status: u16,
            body: &str,
            headers: &[(&str, &str)],
        ) -> &Self {
            self.replies.lock().unwrap().push_back(Ok(Response {
                status,
                headers: headers
                    .iter()
                    .map(|(k, v)| (k.to_ascii_lowercase(), v.to_string()))
                    .collect(),
                body: body.to_string(),
            }));
            self
        }

        pub fn network_error(&self) -> &Self {
            self.replies
                .lock()
                .unwrap()
                .push_back(Err("connection refused".into()));
            self
        }

        pub fn requests(&self) -> Vec<Request> {
            self.requests.lock().unwrap().clone()
        }

        pub fn remaining(&self) -> usize {
            self.replies.lock().unwrap().len()
        }
    }

    impl Http for MockHttp {
        fn send(&self, req: &Request) -> Result<Response> {
            self.requests.lock().unwrap().push(req.clone());
            match self.replies.lock().unwrap().pop_front() {
                Some(Ok(r)) => Ok(r),
                Some(Err(e)) => Err(anyhow!(e)),
                None => Err(anyhow!("mock: unexpected request {req:?}")),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn form_encoding() {
        assert_eq!(encode("chat:read chat:edit"), "chat%3Aread%20chat%3Aedit");
        assert_eq!(encode("a-b_c.d~"), "a-b_c.d~");
        let pairs = vec![
            ("grant_type".to_string(), "urn:x".to_string()),
            ("k".to_string(), "ü&=".to_string()),
        ];
        assert_eq!(encode_pairs(&pairs), "grant_type=urn%3Ax&k=%C3%BC%26%3D");
    }

    #[test]
    fn debug_never_shows_secrets() {
        let r = Request::post_form(
            "https://id.twitch.tv/oauth2/token?x=secret",
            &[("refresh_token", "secret")],
        )
        .header("Authorization", "Bearer secret");
        let s = format!("{r:?}");
        assert!(!s.contains("secret"), "{s}");
    }

    #[test]
    fn error_message_shapes() {
        let r = Response {
            status: 400,
            headers: vec![],
            body: r#"{"status":400,"message":"authorization_pending"}"#.into(),
        };
        assert_eq!(r.error_message(), "authorization_pending");
        let r = Response {
            status: 400,
            headers: vec![],
            body: r#"{"error":"slow_down"}"#.into(),
        };
        assert_eq!(r.error_message(), "slow_down");
    }
}
