//! Automation, Robotics, JSON-RPC 2.0 Control Plane, Native MCP Server & Declarative Playbook Engine (`v1.1.0`–`v1.3.0`).
//!
//! Exposes 100% of Bilterm's `WindowManager`, `CompositePane`, `VtParser`, and `:colon` command
//! capabilities over:
//! 1. **JSON-RPC 2.0 Control Plane** (`AutomationControlPlane`, `run_headless_tcp_server`, `bilterm ctl`)
//! 2. **Model Context Protocol (MCP) Server** (`bilterm --mcp` over `stdio` JSON-RPC 2.0)
//! 3. **Real-Time Event Subscription Bus & Declarative Robot Playbooks** (`AutomationEvent`, `Playbook`, `bilterm --playbook`)

mod agent_wait;
mod agent_events;
mod host_compose;
mod host_gui_pixels;
mod host_tick;
mod rpc_attach;
mod rpc_pane_mail;
mod rpc_parked;
mod rpc_remote_status;
pub mod agents_hud_json;
pub mod client_view;
pub mod explorer_http;
pub mod http;
pub mod http_web;
pub mod instance_registry;
pub mod live;
#[cfg(unix)]
pub mod stable_socket;
pub mod json;
pub mod mcp;
mod mcp_director;
pub mod metered;
pub mod mcp_resources;
pub mod output_ring;
pub mod playbook;
pub mod rpc;
pub mod rpc_dispatch;
mod rpc_dispatch_jobs;
pub mod rpc_find;
pub mod rpc_semantic;
pub mod rpc_agents;
pub mod rpc_agent_ctl;
pub mod rpc_agent_hud;
mod rpc_agent_session;
pub mod selector;
pub mod rpc_clipboard;
pub mod rpc_quick;
pub mod rpc_daemon;
pub mod rpc_director;
mod rpc_director_advice;
mod rpc_director_learning;
mod http_director_learning;
mod rpc_dos;
mod rpc_restore;
mod rpc_editor;
mod rpc_explorer;
pub mod rpc_handlers;
pub mod rpc_keys;
pub mod rpc_link;
pub mod rpc_tmux;
pub mod rpc_media;
pub mod rpc_window;
pub mod rpc_session_end;
pub mod rpc_session_map;
pub mod rpc_group_view;
pub mod rpc_traffic;
pub mod rpc_tray;
pub mod rpc_coords;
pub mod rpc_context;
pub mod rpc_hosts;
pub mod rpc_on;
pub mod rpc_swarm;
pub mod rpc_speech;
pub mod rpc_voice;
mod rpc_wall;
pub mod rpc_web;
pub mod server;
pub mod static_serve;
pub mod view_model;
pub mod web_surface;
pub mod ws;
pub mod ws_codec;
#[cfg(test)]
mod tests;

pub use explorer_http::{ExplorerState, serve_explorer, serve_explorer_standalone, bind_explorer_listener, EXPLORER_CSP, SCOPED_METHODS};
pub use http::*;
pub use json::*;
pub use mcp::*;
pub use playbook::*;
pub use rpc::*;
pub use server::*;
