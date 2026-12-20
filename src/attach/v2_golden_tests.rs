//! Stored v2 frames (hex). Changing any of these bytes is a wire-compatibility break: bump
//! `ATTACH_PROTO_VERSION` and add new vectors instead of editing these. The v1 vectors in
//! `golden_tests.rs` stay untouched and must keep passing: that is the v1-compat guarantee.

use super::compose::*;
use super::frame::*;
use super::limits::*;
use super::msg::*;

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

const HELLO_V2: &str = "4254485300010100000000687b2274223a2268656c6c6f222c2270726f746f5f6d696e223a312c2270726f746f5f6d6178223a322c22636c69656e745f6b696e64223a22747569222c22636c69656e745f6e616d65223a2262696c7465726d222c2263617073223a5b22636f6d706f7365225d7d";
const EVENT_KEY: &str = "4254485300020a00000000417b2274223a226576656e74222c226576223a7b226b223a226b6579222c22636f6465223a2261222c226d6f6473223a322c226b696e64223a227072657373227d7d";
const EVENT_MOUSE: &str = "4254485300020a00000000587b2274223a226576656e74222c226576223a7b226b223a226d6f757365222c226b696e64223a22646f776e222c22627574746f6e223a226c656674222c22636f6c223a31302c22726f77223a342c226d6f6473223a307d7d";
const EVENT_PASTE: &str = "4254485300020a00000000397b2274223a226576656e74222c226576223a7b226b223a227061737465222c2274657874223a226869222c226d6f7265223a66616c73657d7d";
const EVENT_RESIZE: &str = "4254485300020a000000004c7b2274223a226576656e74222c226576223a7b226b223a22726573697a65222c22636f6c73223a3132302c22726f7773223a34302c2270785f77223a3936302c2270785f68223a3830307d7d";
const CLIENT_INFO: &str = "4254485300020b00000000a97b2274223a22636c69656e745f696e666f222c22696e666f223a7b226f73223a226c696e7578222c2273757266616365223a22747569222c226b697474795f6b62223a747275652c22696e736964655f746d7578223a66616c73652c2263656c6c5f70785f77223a382c2263656c6c5f70785f68223a31362c22636f6c6f725f6465707468223a2274727565636f6c6f72222c226772617068696373223a5b226b69747479225d7d7d";
const ENV: &str = "4254485300020c000000004a7b2274223a22656e76222c2276617273223a5b5b22444953504c4159222c223a30225d2c5b225844475f52554e54494d455f444952222c222f72756e2f757365722f31303030225d5d7d";
const ATTACH_SCREEN: &str = "4254485300010200000000557b2274223a22617474616368222c2273657373696f6e223a224073637265656e222c22726f6c65223a227277222c22636f6c73223a38302c22726f7773223a32342c2270616e655f66696c746572223a6e756c6c7d";
const HELLO_OK_V2: &str = "42544853000181000000007e7b2274223a2268656c6c6f5f6f6b222c2270726f746f223a322c22686f73745f76657273696f6e223a22302e312e30222c22686f73745f6e616d65223a2268222c22686f73745f706964223a34322c2263617073223a5b22636f6d706f7365225d2c2273657373696f6e73223a5b5d2c22636c69656e745f6964223a337d";

fn client_cases() -> Vec<(&'static str, ClientMsg)> {
    let key = |c: &str, mods| ClientEvent::Key { code: c.into(), mods, kind: KeyKind::Press, text: None };
    vec![
        (HELLO_V2, ClientMsg::Hello { proto_min: 1, proto_max: 2, client_kind: ClientKind::Tui, client_name: "bilterm".into(), caps: vec![CAP_COMPOSE.into()] }),
        (EVENT_KEY, ClientMsg::Event { ev: key("a", MOD_CTRL) }),
        (EVENT_MOUSE, ClientMsg::Event { ev: ClientEvent::Mouse { kind: MouseKind::Down, button: Some(MouseButton::Left), col: 10, row: 4, mods: 0 } }),
        (EVENT_PASTE, ClientMsg::Event { ev: ClientEvent::Paste { text: "hi".into(), more: false } }),
        (EVENT_RESIZE, ClientMsg::Event { ev: ClientEvent::Resize { cols: 120, rows: 40, px_w: Some(960), px_h: Some(800) } }),
        (
            CLIENT_INFO,
            ClientMsg::ClientInfo {
                info: ClientInfo {
                    os: InfoOs::Linux, surface: InfoSurface::Tui, kitty_kb: true, inside_tmux: false, cell_px_w: 8,
                    cell_px_h: 16, color_depth: ColorDepth::Truecolor, graphics: vec!["kitty".into()], browsers: vec![],
                },
            },
        ),
        (ENV, ClientMsg::Env { vars: vec![("DISPLAY".into(), ":0".into()), ("XDG_RUNTIME_DIR".into(), "/run/user/1000".into())] }),
        (ATTACH_SCREEN, ClientMsg::Attach { session: SCREEN_SESSION.into(), role: Role::Rw, cols: 80, rows: 24, pane_filter: None, scope: None, window: None }),
    ]
}

#[test]
fn v2_client_vectors_encode_and_decode_exactly() {
    for (hex, msg) in client_cases() {
        let bytes = unhex(hex);
        assert_eq!(msg.encode().unwrap(), bytes, "encode {msg:?}");
        let (f, used) = decode_one(&bytes, MAX_CLIENT_FRAME_BYTES).unwrap().unwrap();
        assert_eq!(used, bytes.len());
        assert_eq!(ClientMsg::decode(&f).unwrap(), msg);
    }
}

#[test]
fn v2_host_vector_encodes_and_decodes_exactly() {
    let msg = HostMsg::HelloOk { proto: 2, host_version: "0.1.0".into(), host_name: "h".into(), host_pid: 42, caps: vec![CAP_COMPOSE.into()], sessions: vec![], client_id: 3 };
    let bytes = unhex(HELLO_OK_V2);
    assert_eq!(msg.encode().unwrap(), bytes);
    let (f, _) = decode_one(&bytes, MAX_ATTACH_FRAME_BYTES).unwrap().unwrap();
    assert_eq!(HostMsg::decode(&f).unwrap(), msg);
}

/// What lets an unmodified v1 peer talk to a v2 build: every v1 message type keeps header
/// version 1 even when carrying v2-era content (`@screen`, `proto: 2`, a v2 `Hello`), and only
/// the three new types are stamped 2.
#[test]
fn only_new_message_types_use_header_version_2() {
    for (hex, msg) in client_cases() {
        let want = if matches!(msg, ClientMsg::Event { .. } | ClientMsg::ClientInfo { .. } | ClientMsg::Env { .. }) { 2 } else { 1 };
        assert_eq!(u16::from_be_bytes([unhex(hex)[4], unhex(hex)[5]]), want, "{msg:?}");
        assert_eq!(msg.msg_type().min_proto(), want);
    }
    assert_eq!(unhex(HELLO_OK_V2)[5], 1);
    for t in MsgType::ALL {
        let want = if matches!(t, MsgType::Event | MsgType::ClientInfo | MsgType::Env | MsgType::ImageChunk | MsgType::Surfaces | MsgType::OpenUrl | MsgType::GuiLayer | MsgType::FontNotice) { 2 } else { 1 };
        assert_eq!(t.min_proto(), want, "{t:?}");
    }
}

#[test]
fn msg_type_codes_v2_are_pinned() {
    assert_eq!((MsgType::Event as u8, MsgType::ClientInfo as u8, MsgType::Env as u8), (0x0a, 0x0b, 0x0c));
    assert_eq!((MsgType::ImageChunk as u8, MsgType::Surfaces as u8), (0x0d, 0x8f), "PR 9 sideband codes");
    assert_eq!(MsgType::OpenUrl as u8, 0x90, "URL-01 open_url");
    assert_eq!((MsgType::GuiLayer as u8, MsgType::FontNotice as u8), (0x91, 0x92), "11d GUI sidebands");
}

const GUI_LAYER: &str = "4254485300029100000000b27b2274223a226775695f6c61796572222c2273637265656e5f636f6c73223a38302c2273637265656e5f726f7773223a32342c226f7665726c617973223a5b7b22636f6c223a322c22726f77223a312c22636f6c73223a31302c22726f7773223a357d5d2c227363726f6c6c223a5b7b2272656374223a7b22636f6c223a302c22726f77223a312c22636f6c73223a38302c22726f7773223a32307d2c2270686173655f6d696c6c69223a2d3235307d5d7d";
const FONT_NOTICE: &str = "4254485300029200000000497b2274223a22666f6e745f6e6f74696365222c2266616d696c79223a2249424d20506c6578204d6f6e6f222c2273697a655f7074223a31342c227363616c655f706374223a3132357d";

#[test]
fn v2_gui_sideband_vectors_encode_and_decode_exactly() {
    use super::gui_layer::{CellRect, ScrollHint};
    let layer = HostMsg::GuiLayer {
        screen_cols: 80,
        screen_rows: 24,
        overlays: vec![CellRect { col: 2, row: 1, cols: 10, rows: 5 }],
        scroll: vec![ScrollHint { rect: CellRect { col: 0, row: 1, cols: 80, rows: 20 }, phase_milli: -250 }],
    };
    let font = HostMsg::FontNotice { family: "IBM Plex Mono".into(), size_pt: 14, scale_pct: 125 };
    for (hex, msg) in [(GUI_LAYER, layer), (FONT_NOTICE, font)] {
        let bytes = unhex(hex);
        assert_eq!(msg.encode().unwrap(), bytes, "encode {msg:?}");
        assert_eq!(bytes[5], 2, "stamped v2");
        let (f, used) = decode_one(&bytes, MAX_ATTACH_FRAME_BYTES).unwrap().unwrap();
        assert_eq!(used, bytes.len());
        assert_eq!(HostMsg::decode(&f).unwrap(), msg);
        let mut v1 = bytes.clone();
        v1[5] = 1;
        let (f, _) = decode_one(&v1, MAX_ATTACH_FRAME_BYTES).unwrap().unwrap();
        assert_eq!(HostMsg::decode(&f), Err(MsgError::UnknownType(bytes[6])), "a v1 header cannot carry it");
    }
    // Missing lists decode as empty (forward compatible), unknown fields are ignored.
    let p = br#"{"t":"gui_layer","screen_cols":4,"screen_rows":2,"future":1}"#;
    let f = Frame { proto_version: 2, type_code: 0x91, flags: 0, payload: p.to_vec() };
    assert_eq!(HostMsg::decode(&f).unwrap(), HostMsg::GuiLayer { screen_cols: 4, screen_rows: 2, overlays: vec![], scroll: vec![] });
}

#[test]
fn v2_message_under_a_v1_header_is_unknown() {
    let mut b = unhex(EVENT_KEY);
    b[5] = 1;
    let (f, _) = decode_one(&b, MAX_CLIENT_FRAME_BYTES).unwrap().unwrap();
    assert_eq!(ClientMsg::decode(&f), Err(MsgError::UnknownType(0x0a)));
}

#[test]
fn proto_3_is_still_unsupported() {
    let mut b = unhex(EVENT_KEY);
    b[5] = 3;
    assert_eq!(decode_one(&b, MAX_CLIENT_FRAME_BYTES), Err(FrameError::UnsupportedVersion(3)));
}
