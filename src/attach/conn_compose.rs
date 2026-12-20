//! Connection-side handling of the v2 `Event`/`ClientInfo`/`Env` messages: gating on the
//! negotiated `compose` capability, role enforcement, rate limits and hand-off to the bounded
//! compose sink. Pure with respect to I/O; the clock is `Instant::now()` like `Input`/`Act`.

use std::time::Instant;

use super::compose::{ClientEvent, ComposeRequest};
use super::conn::{enqueue_compose, require_rw, soft_step, unsupported, HostInfo, Limits, Step};
use super::limits::MAX_PASTE_TOTAL_BYTES;
use super::msg::{ClientMsg, ErrorCode};
use super::registry::ClientSlot;
use super::sideband::{upload_limits, UploadStep};
use super::size_owner::SizeError;

pub(super) fn handle(slot: &ClientSlot, host: &HostInfo, limits: &mut Limits, msg: ClientMsg) -> Step {
    if !limits.compose {
        return soft_step(ErrorCode::UnknownMessage, "compose capability not negotiated");
    }
    let Some(sink) = &host.compose else {
        return unsupported();
    };
    let now = Instant::now();
    let client = slot.id();
    match msg {
        ClientMsg::Event { ev } => {
            if let Err(step) = require_rw(slot) {
                return step;
            }
            if !limits.events.try_take(1, now) {
                return soft_step(ErrorCode::RateLimited, "event rate limit exceeded");
            }
            if let ClientEvent::Resize { cols, rows, .. } = &ev {
                // Resize rides the same size-owner election/debounce as `Resize`; not forwarded.
                let Some(hub) = &host.hub else {
                    return unsupported();
                };
                return match hub.resize_event(client, *cols, *rows) {
                    Ok(()) => Step::Continue,
                    Err(SizeError::BadDims(_)) => soft_step(ErrorCode::LimitExceeded, "terminal size out of bounds"),
                    Err(SizeError::ReadOnly) => soft_step(ErrorCode::ReadOnly, "read-only client"),
                    Err(_) => soft_step(ErrorCode::BadRequest, "cannot resize"),
                };
            }
            if let ClientEvent::Paste { text, more } = &ev {
                if !limits.input.try_take(text.len(), now) {
                    return soft_step(ErrorCode::RateLimited, "paste rate limit exceeded");
                }
                limits.paste_total = limits.paste_total.saturating_add(text.len());
                let over = limits.paste_total > MAX_PASTE_TOTAL_BYTES;
                if over || !*more {
                    limits.paste_total = 0;
                }
                if over {
                    // Tell the plane to drop the chunks it already holds for this paste.
                    let _ = sink.try_send(ComposeRequest::PasteAbort { client, more: *more });
                    return soft_step(ErrorCode::LimitExceeded, "paste too large");
                }
            } else if let (ClientEvent::Key { .. } | ClientEvent::Mouse { .. }, Some(h)) = (&ev, &host.hub) {
                h.activity(client); // typing makes this client the size owner, as `Input` does
            }
            enqueue_compose(sink, ComposeRequest::Event { client, ev })
        }
        ClientMsg::ClientInfo { info } => {
            if !limits.control.try_take(1, now) {
                return soft_step(ErrorCode::RateLimited, "control rate limit exceeded");
            }
            enqueue_compose(sink, ComposeRequest::Info { client, info })
        }
        ClientMsg::Env { vars } => {
            if !limits.control.try_take(1, now) {
                return soft_step(ErrorCode::RateLimited, "control rate limit exceeded");
            }
            // Before `Attach` the role is unknown; the host applies env only for `rw` clients.
            if let Err(step @ Step::Soft(ErrorCode::ReadOnly, _)) = require_rw(slot) {
                return step;
            }
            enqueue_compose(sink, ComposeRequest::Env { client, vars })
        }
        ClientMsg::ImageChunk { id, seq, total, last, data_b64 } => {
            if !limits.image_upload {
                return soft_step(ErrorCode::UnknownMessage, "image_upload capability not negotiated");
            }
            if let Err(step) = require_rw(slot) {
                return step;
            }
            if host.hub.as_ref().is_some_and(|h| h.scope_of(client).is_some()) {
                return soft_step(ErrorCode::BadRequest, "image paste is disabled in scoped attach");
            }
            if !limits.upload_bucket.try_take(data_b64.len() / 4 * 3, now) {
                limits.upload.cancel();
                return soft_step(ErrorCode::RateLimited, "image upload rate limit exceeded");
            }
            match limits.upload.chunk(id, seq, total, last, &data_b64, &upload_limits(), now) {
                UploadStep::Pending => Step::Continue,
                UploadStep::Refused(code, why) => soft_step(code, why),
                UploadStep::Done(image) => enqueue_compose(sink, ComposeRequest::Image { client, image }),
            }
        }
        _ => soft_step(ErrorCode::BadRequest, "not a compose message"),
    }
}
