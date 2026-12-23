//! Protocol v2 sideband (thin-client plan PR 9): pixel surfaces host -> client (`Surfaces`) and
//! client-captured image upload client -> host (`ImageChunk`). Pure data, validation and the
//! per-client / per-connection state machines; no sockets and no clocks beyond the `Instant`
//! the caller passes in.
//!
//! Every count and length that crosses the wire is capped via `limits` before anything is
//! allocated from it (`bounding-untrusted-resource-use`).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::input::{decode_b64_capped, TokenBucket};
use super::limits::*;
use super::msg::{ErrorCode, HostMsg, MsgError};
use crate::clipboard_image::{ImageError, ImageLimits, MemBudget, MemoryHold};

/// Capability: the host may send `Surfaces` (the client can paint kitty-graphics pixels).
pub const CAP_SURFACES: &str = "surfaces";
/// Capability: the client may send `ImageChunk` (client-side image paste upload).
pub const CAP_IMAGE_UPLOAD: &str = "image_upload";
/// Capability: the client opens URLs the host sends in `OpenUrl` (`URL-01`), on its own machine.
/// The host asks "are you sure?" when a GUI client forwards its window close as `Super+Q`.
pub const CAP_QUIT_CONFIRM: &str = "quit_confirm";
pub const CAP_OPEN_URL: &str = "open_url";
/// Capability: the client runs on the host's own machine, so `file://` URLs and local paths mean
/// the same thing on both sides. Sent only over the local transport.
pub const CAP_OPEN_PATH_LOCAL: &str = "open_path_local";

/// One pixel placement on the composed screen. `data_b64` (RGBA, `px_w * px_h * 4` bytes) is
/// absent when the client already holds the pixels for `(id, rev)`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SurfaceItem {
    pub id: u32,
    pub rev: u64,
    pub col: u16,
    pub row: u16,
    pub cols: u16,
    pub rows: u16,
    pub px_w: u16,
    pub px_h: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_b64: Option<String>,
}

impl SurfaceItem {
    /// Bounds-checks one item against the screen it is placed on (base caps).
    pub fn validate(&self, screen_cols: u16, screen_rows: u16) -> Result<(), MsgError> {
        self.validate_with(screen_cols, screen_rows, &SurfaceLimits::BASE)
    }

    /// [`SurfaceItem::validate`] under the connection's negotiated caps.
    pub fn validate_with(&self, screen_cols: u16, screen_rows: u16, lim: &SurfaceLimits) -> Result<(), MsgError> {
        let dims_ok = (1..=lim.surface_px).contains(&self.px_w) && (1..=lim.surface_px).contains(&self.px_h);
        let raw = usize::from(self.px_w) * usize::from(self.px_h) * 4;
        let rect_ok = self.cols >= 1
            && self.rows >= 1
            && u32::from(self.col) + u32::from(self.cols) <= u32::from(screen_cols)
            && u32::from(self.row) + u32::from(self.rows) <= u32::from(screen_rows);
        if !dims_ok || raw > lim.surface_bytes || !rect_ok {
            return Err(MsgError::Invalid("surface geometry"));
        }
        if self.data_b64.as_ref().is_some_and(|d| d.len() > raw.div_ceil(3) * 4) {
            return Err(MsgError::Invalid("surface data"));
        }
        Ok(())
    }

    /// The decoded pixels when this item carries them (base caps). The length must match the
    /// declared size.
    pub fn decode_rgba(&self) -> Result<Option<Vec<u8>>, MsgError> {
        self.decode_rgba_with(&SurfaceLimits::BASE)
    }

    /// [`SurfaceItem::decode_rgba`] under the connection's negotiated caps.
    pub fn decode_rgba_with(&self, lim: &SurfaceLimits) -> Result<Option<Vec<u8>>, MsgError> {
        let Some(d) = &self.data_b64 else { return Ok(None) };
        let raw = usize::from(self.px_w) * usize::from(self.px_h) * 4;
        let bytes = decode_b64_capped(d, raw.min(lim.surface_bytes)).map_err(|_| MsgError::Invalid("surface data"))?;
        if bytes.len() != raw {
            return Err(MsgError::Invalid("surface data length"));
        }
        Ok(Some(bytes))
    }
}

/// Validates a whole `Surfaces` payload (count, each item, unique ids, total carried bytes)
/// under the base caps.
pub fn validate_surfaces(screen_cols: u16, screen_rows: u16, items: &[SurfaceItem]) -> Result<(), MsgError> {
    validate_surfaces_with(screen_cols, screen_rows, items, &SurfaceLimits::BASE)
}

/// [`validate_surfaces`] under the connection's negotiated caps (a `gui_pixels` client passes
/// [`SurfaceLimits::GUI`]); also bounds the pixel bytes the whole list references.
pub fn validate_surfaces_with(screen_cols: u16, screen_rows: u16, items: &[SurfaceItem], lim: &SurfaceLimits) -> Result<(), MsgError> {
    if items.len() > MAX_SURFACES {
        return Err(MsgError::Invalid("surface count"));
    }
    let (mut carried, mut held) = (0usize, 0usize);
    for (i, it) in items.iter().enumerate() {
        it.validate_with(screen_cols, screen_rows, lim)?;
        if items[..i].iter().any(|o| o.id == it.id) {
            return Err(MsgError::Invalid("surface duplicate id"));
        }
        let len = usize::from(it.px_w) * usize::from(it.px_h) * 4;
        held += len;
        if it.data_b64.is_some() {
            carried += len;
        }
    }
    if carried > lim.frame_raw_bytes {
        return Err(MsgError::Invalid("surface frame size"));
    }
    if held > lim.held_bytes {
        return Err(MsgError::Invalid("surface total size"));
    }
    Ok(())
}

/// One placement as the host holds it (shared by every client's [`SurfaceSync`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostSurface {
    pub id: u32,
    pub rev: u64,
    pub col: u16,
    pub row: u16,
    pub cols: u16,
    pub rows: u16,
    pub px_w: u16,
    pub px_h: u16,
    pub rgba: Arc<Vec<u8>>,
}

/// Everything the host wants displayed as pixels on the composed screen this tick.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SurfaceSet {
    pub cols: u16,
    pub rows: u16,
    pub items: Vec<HostSurface>,
}

impl SurfaceSet {
    /// `true` when `a` and `b` place the same pixels at the same spots (`None` = no surfaces).
    pub fn same_placements(a: Option<&Self>, b: Option<&Self>) -> bool {
        let key = |s: &HostSurface| (s.id, s.rev, s.col, s.row, s.cols, s.rows, s.px_w, s.px_h);
        let (ai, bi) = (a.map_or(&[][..], |s| &s.items[..]), b.map_or(&[][..], |s| &s.items[..]));
        ai.len() == bi.len() && ai.iter().zip(bi).all(|(x, y)| key(x) == key(y)) && (ai.is_empty() || a.map(|s| (s.cols, s.rows)) == b.map(|s| (s.cols, s.rows)))
    }
}

/// FNV-1a over 8-byte words: a fast content revision for pixel data.
pub fn pixel_rev(px_w: u16, px_h: u16, rgba: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ (u64::from(px_w) << 16 | u64::from(px_h));
    let (words, rem) = rgba.as_chunks::<8>();
    for w in words {
        h = (h ^ u64::from_le_bytes([w[0], w[1], w[2], w[3], w[4], w[5], w[6], w[7]])).wrapping_mul(0x0000_0100_0000_01b3);
    }
    for &b in rem {
        h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    h ^ rgba.len() as u64
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Meta {
    id: u32,
    rev: u64,
    rect: (u16, u16, u16, u16),
    px: (u16, u16),
}

/// Per-client surface state on the host: which `(id, rev)` pixels the client holds, the last
/// placement list sent, and the byte-rate bucket. `next` is cheap when nothing changed.
pub struct SurfaceSync {
    sent: BTreeMap<u32, u64>,
    last: Vec<Meta>,
    last_screen: (u16, u16),
    bucket: TokenBucket,
    lim: SurfaceLimits,
}

impl Default for SurfaceSync {
    fn default() -> Self {
        Self::new()
    }
}

impl SurfaceSync {
    pub fn new() -> Self {
        Self::with_limits(SurfaceLimits::BASE)
    }

    /// A sync under the connection's negotiated caps (per-frame bytes, held bytes, byte rate).
    pub fn with_limits(lim: SurfaceLimits) -> Self {
        Self { sent: BTreeMap::new(), last: Vec::new(), last_screen: (0, 0), bucket: TokenBucket::new(lim.bytes_per_sec, lim.burst_bytes), lim }
    }

    /// Forgets what the client holds (its queued frames were dropped): the next `next` resends.
    pub fn reset(&mut self) {
        self.sent.clear();
        self.last.clear();
    }

    /// The `Surfaces` message this client is owed for `set`, if any. Pixels are carried only for
    /// `(id, rev)` the client does not hold, within the per-frame and per-second byte budgets; an
    /// item whose new pixels do not fit yet keeps its old pixels (repositioned) or is left out
    /// when the client holds none, and is retried on a later call.
    pub fn next(&mut self, set: Option<&SurfaceSet>, now: Instant) -> Option<HostMsg> {
        let none = SurfaceSet::default();
        let set = set.unwrap_or(&none);
        let mut items = Vec::new();
        let mut new_sent = BTreeMap::new();
        let (mut raw, mut placed) = (0usize, 0usize);
        for s in set.items.iter().take(MAX_SURFACES) {
            let held = self.sent.get(&s.id).copied();
            let len = s.rgba.len();
            // Items past the caps are left out (never sent invalid): one surface, and the total
            // the client would hold.
            if len > self.lim.surface_bytes || s.px_w > self.lim.surface_px || s.px_h > self.lim.surface_px || placed + len > self.lim.held_bytes {
                continue;
            }
            let carry = held != Some(s.rev) && raw + len <= self.lim.frame_raw_bytes && self.bucket.try_take(len, now);
            let rev = if carry { s.rev } else if let Some(h) = held { h } else { continue };
            let data_b64 = carry.then(|| {
                raw += len;
                crate::ui::pixel_canvas::base64_encode(&s.rgba)
            });
            placed += len;
            new_sent.insert(s.id, rev);
            items.push(SurfaceItem { id: s.id, rev, col: s.col, row: s.row, cols: s.cols, rows: s.rows, px_w: s.px_w, px_h: s.px_h, data_b64 });
        }
        let metas: Vec<Meta> = items.iter().map(|i| Meta { id: i.id, rev: i.rev, rect: (i.col, i.row, i.cols, i.rows), px: (i.px_w, i.px_h) }).collect();
        let screen = (set.cols, set.rows);
        let changed = metas != self.last || (!metas.is_empty() && screen != self.last_screen);
        self.sent = new_sent;
        if !changed {
            return None;
        }
        self.last = metas;
        self.last_screen = screen;
        Some(HostMsg::Surfaces { screen_cols: set.cols, screen_rows: set.rows, items })
    }
}

/// Host-side tracker that turns each tick's candidate placements into a [`SurfaceSet`] and
/// applies the per-surface media rate limit (`SURFACE_MIN_INTERVAL` between pixel changes of one
/// surface whose geometry is unchanged) so a video canvas cannot flood the wire.
pub struct SurfaceTracker {
    prev: BTreeMap<u32, (HostSurface, Instant, u64)>,
    lim: SurfaceLimits,
}

impl Default for SurfaceTracker {
    fn default() -> Self {
        Self::with_limits(SurfaceLimits::BASE)
    }
}

/// Lazily produces `(px_w, px_h, rgba)` for a candidate (only called when its pixels changed).
pub type PixelSource<'a> = Box<dyn FnOnce() -> Option<(u16, u16, Vec<u8>)> + 'a>;

/// A placement before rate limiting: `src_key` is a cheap identity of the source pixels (so
/// unchanged sources are not re-hashed or re-encoded).
pub struct Candidate<'a> {
    pub id: u32,
    pub col: u16,
    pub row: u16,
    pub cols: u16,
    pub rows: u16,
    pub src_key: u64,
    pub media: bool,
    pub pixels: PixelSource<'a>,
}

impl SurfaceTracker {
    /// A tracker whose candidates may be as large as `lim` allows (the GUI pixel scenes, served
    /// only to `gui_pixels` clients, use [`SurfaceLimits::GUI`]).
    pub fn with_limits(lim: SurfaceLimits) -> Self {
        Self { prev: BTreeMap::new(), lim }
    }

    pub fn clear(&mut self) {
        self.prev.clear();
    }

    pub fn build(&mut self, cols: u16, rows: u16, cands: Vec<Candidate<'_>>, now: Instant) -> SurfaceSet {
        let mut out = Vec::new();
        let mut next = BTreeMap::new();
        for c in cands.into_iter().take(MAX_SURFACES * 2) {
            if out.len() >= MAX_SURFACES || next.contains_key(&c.id) {
                continue;
            }
            let prev = self.prev.get(&c.id);
            let same_src = prev.is_some_and(|(_, _, k)| *k == c.src_key);
            let geometry = |p: &HostSurface| (p.col, p.row, p.cols, p.rows) == (c.col, c.row, c.cols, c.rows);
            let surf = match prev {
                Some((p, _, _)) if same_src => HostSurface { col: c.col, row: c.row, cols: c.cols, rows: c.rows, ..p.clone() },
                Some((p, at, _)) if c.media && geometry(p) && now.saturating_duration_since(*at) < SURFACE_MIN_INTERVAL => {
                    next.insert(c.id, prev.cloned().expect("matched Some"));
                    out.push(p.clone());
                    continue;
                }
                _ => {
                    let Some((w, h, rgba)) = (c.pixels)() else { continue };
                    if w == 0 || h == 0 || w > self.lim.surface_px || h > self.lim.surface_px || rgba.len() != usize::from(w) * usize::from(h) * 4 || rgba.len() > self.lim.surface_bytes {
                        continue;
                    }
                    HostSurface { id: c.id, rev: pixel_rev(w, h, &rgba), col: c.col, row: c.row, cols: c.cols, rows: c.rows, px_w: w, px_h: h, rgba: Arc::new(rgba) }
                }
            };
            let at = match prev {
                Some((_, at, _)) if same_src => *at,
                _ => now,
            };
            next.insert(c.id, (surf.clone(), at, c.src_key));
            out.push(surf);
        }
        self.prev = next;
        SurfaceSet { cols, rows, items: out }
    }
}

/// A fully received, size-checked client image (bytes plus the share of the process-wide read
/// budget it holds until it has been stored).
pub struct UploadedImage {
    pub bytes: Vec<u8>,
    _hold: MemoryHold,
}

impl std::fmt::Debug for UploadedImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "UploadedImage({} bytes)", self.bytes.len())
    }
}

impl PartialEq for UploadedImage {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

impl Eq for UploadedImage {}

static UPLOAD_LIMITS: Mutex<Option<ImageLimits>> = Mutex::new(None);

/// The host sets the configured image budgets here (`[clipboard.images]`) so connection tasks,
/// which do not own the config, enforce the same caps as the in-process paste.
pub fn set_upload_limits(limits: ImageLimits) {
    if let Ok(mut g) = UPLOAD_LIMITS.lock() {
        *g = Some(limits);
    }
}

pub fn upload_limits() -> ImageLimits {
    UPLOAD_LIMITS.lock().ok().and_then(|g| *g).unwrap_or_default()
}

struct Upload {
    id: u64,
    total: usize,
    next_seq: u32,
    buf: Vec<u8>,
    last: Instant,
    hold: MemoryHold,
}

/// What one chunk did.
#[derive(Debug)]
pub enum UploadStep {
    Pending,
    Done(Arc<UploadedImage>),
    /// Refused; the partial upload (if any) is dropped.
    Refused(ErrorCode, &'static str),
}

/// Per-connection upload assembler: one upload at a time, sequential chunks, declared total
/// checked against the configured per-image cap and reserved from the shared memory budget
/// before the first byte is buffered, stale uploads dropped.
pub struct UploadState {
    cur: Option<Upload>,
    budget: Arc<MemBudget>,
}

impl Default for UploadState {
    fn default() -> Self {
        Self::with_budget(crate::clipboard_image::shared_upload_budget())
    }
}

impl UploadState {
    /// An assembler drawing on `budget` (tests pass a private one; the host uses the shared one).
    pub fn with_budget(budget: Arc<MemBudget>) -> Self {
        Self { cur: None, budget }
    }

    pub fn active(&self) -> bool {
        self.cur.is_some()
    }

    pub fn cancel(&mut self) {
        self.cur = None;
    }

    #[allow(clippy::too_many_arguments)] // one wire message's fields plus policy and clock
    pub fn chunk(&mut self, id: u64, seq: u32, total: Option<u64>, last: bool, data_b64: &str, limits: &ImageLimits, now: Instant) -> UploadStep {
        if self.cur.as_ref().is_some_and(|u| now.saturating_duration_since(u.last) > IMAGE_UPLOAD_STALE) {
            self.cur = None;
        }
        if seq == 0 {
            self.cur = None; // a new upload replaces whatever was half-way
            let Some(total) = total.filter(|t| *t >= 1) else { return UploadStep::Refused(ErrorCode::BadRequest, "first image chunk needs a total size") };
            if total > limits.max_image_bytes as u64 || total > MAX_IMAGE_UPLOAD_CEILING {
                return UploadStep::Refused(ErrorCode::LimitExceeded, "image exceeds the size limit");
            }
            let total = total as usize;
            let hold = match self.budget.reserve(total, limits.max_memory_bytes) {
                Ok(h) => h,
                Err(ImageError::Busy) => return UploadStep::Refused(ErrorCode::RateLimited, "another image paste is in progress"),
                Err(_) => return UploadStep::Refused(ErrorCode::Internal, "cannot reserve upload memory"),
            };
            self.cur = Some(Upload { id, total, next_seq: 0, buf: Vec::new(), last: now, hold });
        }
        let Some(u) = self.cur.as_mut() else { return UploadStep::Refused(ErrorCode::BadRequest, "no image upload in progress") };
        if u.id != id || u.next_seq != seq {
            self.cur = None;
            return UploadStep::Refused(ErrorCode::BadRequest, "image chunk out of order");
        }
        let bytes = match decode_b64_capped(data_b64, MAX_IMAGE_CHUNK_BYTES) {
            Ok(b) => b,
            Err(_) => {
                self.cur = None;
                return UploadStep::Refused(ErrorCode::BadRequest, "invalid image chunk");
            }
        };
        if u.buf.len() + bytes.len() > u.total {
            self.cur = None;
            return UploadStep::Refused(ErrorCode::LimitExceeded, "image larger than declared");
        }
        u.buf.extend_from_slice(&bytes);
        u.next_seq = u.next_seq.saturating_add(1);
        u.last = now;
        if !last {
            return UploadStep::Pending;
        }
        let Some(u) = self.cur.take() else { return UploadStep::Pending };
        if u.buf.len() != u.total {
            return UploadStep::Refused(ErrorCode::BadRequest, "image shorter than declared");
        }
        UploadStep::Done(Arc::new(UploadedImage { bytes: u.buf, _hold: u.hold }))
    }
}

/// Byte bucket for upload chunks, one per connection.
pub fn upload_bucket() -> TokenBucket {
    TokenBucket::new(IMAGE_UPLOAD_BYTES_PER_SEC, IMAGE_UPLOAD_BURST_BYTES)
}

/// How long a client waits between chunks so it stays under the host's rate (used by the thin client).
pub const CLIENT_CHUNK_INTERVAL: Duration = Duration::from_millis(25);
