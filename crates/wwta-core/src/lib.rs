//! Core library for What Was That About.

pub mod acp;
pub mod adobe_connect;
pub mod agent;
pub mod audio;
pub mod bbb;
pub mod context;
pub mod db;
pub mod export;
pub mod flv;
pub mod ggml;
pub mod hardware;
pub mod llm;
pub mod models;
pub mod moodle;
pub mod opus;
pub mod page_media;
pub mod remote;
pub mod search;
pub mod slides;
pub mod speakers;
pub mod tasks;
pub mod text;
pub mod types;

/// Re-exported so the app shares this exact HTTP client build (rustls with ring).
pub use reqwest;

#[cfg(feature = "asr")]
pub mod asr;
pub mod chunking;

/// Install the ring-based rustls provider once (reqwest is built without a default provider).
pub fn ensure_crypto_provider() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}
