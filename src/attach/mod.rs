//! Attach protocol wire layer (P2 of `docs/plans/session-host-p2-attach.md`, task T-A1).
//!
//! Wire layer (T-A1: `frame`, `limits`, `msg`) plus the T-A2 listener: `listener` (sibling
//! socket, accept loop), `conn` (handshake + control loop), `registry`, `handshake`, `host`
//! (wiring). No screen data yet; later tasks (T-A3..T-A7) build on these.

pub mod client;
pub mod compose;
pub mod conn;
pub mod conn_compose;
pub mod frame;
pub mod gui_layer;
pub mod handshake;
pub mod host;
pub mod hub;
pub mod outq;
pub mod proxy;
pub mod stream;
pub mod input;
pub mod diff;
pub mod layout;
pub mod limits;
pub mod listener;
pub mod msg;
pub mod registry;
pub mod scope;
pub mod view;
pub mod screen_grid;
pub mod session;
pub mod sideband;
pub mod wire_grid;
pub mod size_owner;

#[cfg(test)]
mod sideband_tests;
#[cfg(test)]
mod sideband_route_tests;
#[cfg(test)]
mod surface_route_tests;
#[cfg(test)]
mod gui_pixel_route_tests;
#[cfg(test)]
mod frame_tests;
#[cfg(test)]
mod compose_tests;
#[cfg(test)]
mod input_route_tests;
#[cfg(test)]
mod url_route_tests;
#[cfg(test)]
mod v2_golden_tests;
#[cfg(test)]
mod v2_conn_tests;
#[cfg(test)]
mod screen_tests;
#[cfg(test)]
mod stream_tests;
#[cfg(test)]
mod conn_tests;
#[cfg(test)]
mod input_tests;
#[cfg(test)]
mod golden_tests;
#[cfg(test)]
mod msg_tests;
#[cfg(test)]
mod view_tests;
#[cfg(test)]
mod size_owner_tests;
#[cfg(test)]
mod kick_tests;
