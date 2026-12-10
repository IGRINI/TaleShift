//! OpenAI-compatible model connector and wire protocol implementation.

mod catalog;
mod client;
mod connector;
mod endpoint;

pub use client::{build_payload, OpenAICompatClient};
pub use connector::OpenAICompatConnector;
