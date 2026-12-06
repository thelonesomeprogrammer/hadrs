//! hadrs: a fast, lightweight interface for edge devices.
//!
//! Renders a small page of configured widgets on the server, hands each tap
//! to Home Assistant or MQTT, and owns nothing else.

pub mod adapter_ha;
pub mod app;
pub mod config;
pub mod guard;
pub mod ha;
pub mod icons;
pub mod logging;
pub mod mqtt;
pub mod render;
pub mod state;
pub mod theme;
pub mod widget;
