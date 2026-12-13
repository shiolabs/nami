//! nami's commands, a file for each group. main.rs's `run` decides which need the store,
//! the daemon or root, and sends each here.

pub(crate) mod files;
pub(crate) mod packages;
pub(crate) mod apply;
pub(crate) mod config;
pub(crate) mod generations;
pub(crate) mod project;
pub(crate) mod bundle;
pub(crate) mod update;
pub(crate) mod setup;
pub(crate) mod daemon;
pub(crate) mod propose;
pub(crate) mod catalog;
pub(crate) mod fork;
pub(crate) mod desktop;
pub(crate) mod misc;
pub(crate) mod self_uninstall;
pub(crate) mod keep;
