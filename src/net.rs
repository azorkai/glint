//! Shared networking: one HTTP agent, one TLS config, one small worker pool.
//!
//! Everything in glint is blocking I/O on a handful of background threads.
//! There is no async runtime on purpose: it keeps the binary small and the
//! idle thread count low.

use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use anyhow::{Context as _, Result};

pub const USER_AGENT: &str = concat!("glint/", env!("CARGO_PKG_VERSION"));

/// Upper bound for any single HTTP body we read into memory (images, JSON).
pub const MAX_BODY: u64 = 16 * 1024 * 1024;

pub fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .user_agent(USER_AGENT)
            .timeout_global(Some(Duration::from_secs(20)))
            .http_status_as_error(true)
            .build()
            .into()
    })
}

pub fn get_bytes(url: &str) -> Result<Vec<u8>> {
    let mut resp = agent()
        .get(url)
        .call()
        .with_context(|| format!("GET {url}"))?;
    let bytes = resp
        .body_mut()
        .with_config()
        .limit(MAX_BODY)
        .read_to_vec()
        .with_context(|| format!("read body {url}"))?;
    Ok(bytes)
}

pub fn get_text(url: &str) -> Result<String> {
    let mut resp = agent()
        .get(url)
        .call()
        .with_context(|| format!("GET {url}"))?;
    let text = resp
        .body_mut()
        .with_config()
        .limit(MAX_BODY)
        .read_to_string()
        .with_context(|| format!("read body {url}"))?;
    Ok(text)
}

pub fn get_json<T: serde::de::DeserializeOwned>(url: &str) -> Result<T> {
    let text = get_text(url)?;
    serde_json::from_str(&text).with_context(|| format!("parse JSON from {url}"))
}

/// rustls client config with the Mozilla root store (webpki-roots), ring provider.
pub fn tls_config() -> Arc<rustls::ClientConfig> {
    static CFG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    CFG.get_or_init(|| {
        let roots = rustls::RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        };
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let cfg = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("rustls protocol versions")
            .with_root_certificates(roots)
            .with_no_client_auth();
        Arc::new(cfg)
    })
    .clone()
}

type Job = Box<dyn FnOnce() + Send + 'static>;

/// A tiny fixed-size thread pool for background fetches (emotes, thumbnails, API calls).
struct Pool {
    tx: Mutex<Sender<Job>>,
}

fn pool() -> &'static Pool {
    static POOL: OnceLock<Pool> = OnceLock::new();
    POOL.get_or_init(|| {
        let (tx, rx) = channel::<Job>();
        let rx = Arc::new(Mutex::new(rx));
        for i in 0..4 {
            let rx = rx.clone();
            std::thread::Builder::new()
                .name(format!("glint-net-{i}"))
                .stack_size(512 * 1024)
                .spawn(move || {
                    loop {
                        let job = {
                            let Ok(guard) = rx.lock() else { return };
                            match guard.recv() {
                                Ok(job) => job,
                                Err(_) => return,
                            }
                        };
                        job();
                    }
                })
                .expect("spawn net worker");
        }
        Pool { tx: Mutex::new(tx) }
    })
}

/// Run `f` on the shared background pool.
pub fn spawn(f: impl FnOnce() + Send + 'static) {
    if let Ok(tx) = pool().tx.lock() {
        let _ = tx.send(Box::new(f));
    }
}
