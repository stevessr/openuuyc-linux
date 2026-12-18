//! Remote Terminal (远程终端) — official 4.51 wire-compatible controller & host.

pub(crate) mod cli;
pub(crate) mod client;
pub(crate) mod launch;
pub(crate) mod legacy_protocol;
pub(crate) mod relay;
pub(crate) mod service;
pub(crate) mod tty;
pub(crate) mod controller;
pub(crate) mod host;
pub(crate) mod protocol;
pub(crate) mod transport;

pub(crate) use transport::Transport;
