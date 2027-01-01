//! Unit tests for `OSC 8` cell-span tracking (`LINK-04`) and `OSC 7` host preservation (`LINK-05`).

use crate::links::LinkTarget;
use crate::vt::{MAX_OSC8_LINKS, VtParser};

#[test]
fn basic_open_close_span_and_priority_over_plain_url() {
    let mut vt = VtParser::new(6, 60, 100);
    vt.process(b"see \x1b]8;;https://evil.example\x07https://good.example\x1b]8;;\x07 ok\r\n");

    let s = vt.link_span_at(0, 6, &|_| true).expect("span inside link");
    assert_eq!(s.start, (0, 4));
    assert_eq!(s.end, (0, 23));
    assert_eq!(
        s.target,
        LinkTarget::Osc8 {
            uri: "https://evil.example".to_string(),
            text: "https://good.example".to_string(),
        }
    );
    assert!(vt.link_span_at(0, 3, &|_| true).is_none());
    assert!(vt.link_span_at(0, 24, &|_| true).is_none());

    let spans = vt.visible_link_spans(&|_| true);
    assert_eq!(spans, vec![s]);
}

#[test]
fn same_id_adjacent_spans_merge_and_separated_do_not() {
    let mut vt = VtParser::new(6, 40, 100);
    vt.process(
        b"\x1b]8;id=doc;https://a.example\x07foo\x1b]8;;\x07\x1b]8;id=doc;https://a.example\x07bar\x1b]8;;\x07 \x1b]8;id=doc;https://a.example\x07baz\x1b]8;;\x07\r\n",
    );
    let spans = vt.visible_link_spans(&|_| true);
    assert_eq!(spans.len(), 2);
    assert_eq!(spans[0].start, (0, 0));
    assert_eq!(spans[0].end, (0, 5));
    assert_eq!(
        spans[0].target,
        LinkTarget::Osc8 { uri: "https://a.example".into(), text: "foobar".into() }
    );
    assert_eq!(spans[1].start, (0, 7));
    assert_eq!(spans[1].end, (0, 9));
    assert_eq!(
        spans[1].target,
        LinkTarget::Osc8 { uri: "https://a.example".into(), text: "baz".into() }
    );
}

#[test]
fn wrapped_span_and_exact_row_width() {
    let mut vt = VtParser::new(6, 10, 100);
    vt.process(b"xx \x1b]8;;https://wrap.example\x07abcdefghijklmno\x1b]8;;\x07\r\n");
    let s = vt.link_span_at(1, 2, &|_| true).expect("wrapped row hit");
    assert_eq!(s.start, (0, 3));
    assert_eq!(s.end, (1, 7));
    assert_eq!(
        s.target,
        LinkTarget::Osc8 { uri: "https://wrap.example".into(), text: "abcdefghijklmno".into() }
    );
    assert_eq!(vt.link_span_at(0, 5, &|_| true), Some(s));
}

#[test]
fn scrolled_span_tracks_both_with_and_without_scrollback() {
    for cap in [100usize, 0usize] {
        let mut vt = VtParser::new(4, 30, cap);
        // Row 0 (`top`) scrolls off, shifting the link from row 1 up to row 0.
        vt.process(b"top\r\n\x1b]8;;https://scroll.example\x07click\x1b]8;;\x07\r\nline2\r\nline3\r\nline4");
        let s = vt.link_span_at(0, 2, &|_| true).expect("scrolled up to row 0");
        assert_eq!(s.start, (0, 0));
        assert_eq!(s.end, (0, 4));
        assert_eq!(
            s.target,
            LinkTarget::Osc8 { uri: "https://scroll.example".into(), text: "click".into() }
        );
    }

    // With scrollback history, scrolling viewport back up finds the scrolled-off link.
    let mut vt = VtParser::new(4, 30, 100);
    vt.process(b"\x1b]8;;https://hist.example\x07saved\x1b]8;;\x07\r\n");
    for i in 0..6 {
        vt.process(format!("row-{i}\r\n").as_bytes());
    }
    assert!(vt.link_span_at(0, 1, &|_| true).is_none());
    let used = vt.scrollback_used_rows();
    vt.set_scrollback_offset(used);
    let s = vt.link_span_at(0, 1, &|_| true).expect("link in scrollback");
    assert_eq!(
        s.target,
        LinkTarget::Osc8 { uri: "https://hist.example".into(), text: "saved".into() }
    );
}

#[test]
fn overwrite_clear_reset_and_reflow_invalidate_spans() {
    // Overwrite invalidates on live-cell verification.
    let mut vt = VtParser::new(4, 30, 100);
    vt.process(b"\x1b]8;;https://a.example\x07hello\x1b]8;;\x07\x1b[1;1Hworld");
    assert!(vt.link_span_at(0, 1, &|_| true).is_none());

    // CSI 2J clears visible spans.
    let mut vt = VtParser::new(4, 30, 100);
    vt.process(b"\x1b]8;;https://a.example\x07hello\x1b]8;;\x07\x1b[2J");
    assert!(vt.visible_link_spans(&|_| true).is_empty());

    // ESC c clears everything.
    let mut vt = VtParser::new(4, 30, 100);
    vt.process(b"\x1b]8;;https://a.example\x07hello\x1b]8;;\x07\x1bc");
    assert!(vt.osc8_spans().is_empty());

    // Reflow (column change) clears spans cleanly.
    let mut vt = VtParser::new(4, 30, 100);
    vt.process(b"\x1b]8;;https://a.example\x07hello\x1b]8;;\x07\r\n");
    assert_eq!(vt.osc8_spans().len(), 1);
    vt.set_size(4, 20);
    assert!(vt.osc8_spans().is_empty());
}

#[test]
fn alt_screen_spans_are_isolated_from_primary() {
    let mut vt = VtParser::new(4, 30, 100);
    vt.process(b"\x1b]8;;https://primary.example\x07prim\x1b]8;;\x07\r\n");
    vt.process(b"\x1b[?1049h\x1b[H\x1b]8;;https://alt.example\x07alt\x1b]8;;\x07");
    let alt = vt.link_span_at(0, 1, &|_| true).expect("alt span");
    assert_eq!(
        alt.target,
        LinkTarget::Osc8 { uri: "https://alt.example".into(), text: "alt".into() }
    );
    vt.process(b"\x1b[?1049l");
    let prim = vt.link_span_at(0, 1, &|_| true).expect("primary span restored");
    assert_eq!(
        prim.target,
        LinkTarget::Osc8 { uri: "https://primary.example".into(), text: "prim".into() }
    );
}

#[test]
fn hostile_oversized_unterminated_and_many_osc8_are_bounded() {
    // Oversized URI closes any prior open span and is not retained.
    let mut vt = VtParser::new(4, 40, 100);
    let huge = format!("https://x.example/{}", "a".repeat(3000));
    vt.process(format!("\x1b]8;;https://ok.example\x07ok\x1b]8;;{huge}\x07bad\x1b]8;;\x07").as_bytes());
    let spans = vt.visible_link_spans(&|_| true);
    assert_eq!(spans.len(), 1);
    assert_eq!(
        spans[0].target,
        LinkTarget::Osc8 { uri: "https://ok.example".into(), text: "ok".into() }
    );

    // Unterminated OSC 8 does not panic or finalize a bogus span.
    let mut vt = VtParser::new(4, 40, 100);
    vt.process(b"\x1b]8;;https://open.example\x07still open");
    assert!(vt.visible_link_spans(&|_| true).is_empty());

    // Span text longer than MAX_OSC8_SPAN_TEXT_BYTES is dropped on close.
    let mut vt = VtParser::new(40, 80, 100);
    let long = "z".repeat(2500);
    vt.process(format!("\x1b]8;;https://long.example\x07{long}\x1b]8;;\x07").as_bytes());
    assert!(vt.osc8_spans().is_empty());

    // Span count is capped at MAX_OSC8_LINKS.
    let mut vt = VtParser::new(4, 40, 100);
    for i in 0..(MAX_OSC8_LINKS + 50) {
        vt.process(format!("\x1b[H\x1b]8;;https://c.example/{i}\x07x\x1b]8;;\x07").as_bytes());
    }
    assert_eq!(vt.osc8_spans().len(), MAX_OSC8_LINKS);
}

#[test]
fn osc8_span_tracking_is_split_invariant() {
    let input = b"pre \x1b]8;id=k;https://split.example\x07label\x1b]8;;\x07 post\r\n";
    let mut whole = VtParser::new(4, 30, 50);
    whole.process(input);

    let mut byte_by_byte = VtParser::new(4, 30, 50);
    for b in input {
        byte_by_byte.process(std::slice::from_ref(b));
    }
    assert_eq!(whole.osc8_spans(), byte_by_byte.osc8_spans());
    assert_eq!(
        whole.visible_link_spans(&|_| false),
        byte_by_byte.visible_link_spans(&|_| false)
    );
}

#[test]
fn osc7_preserves_host_and_checks_locality() {
    let mut vt = VtParser::new(4, 30, 50);
    vt.process(b"\x1b]7;file://remotehost.example/etc/nginx\x07");
    assert_eq!(vt.reported_cwd(), Some(std::path::Path::new("/etc/nginx")));
    assert_eq!(vt.reported_cwd_host(), Some("remotehost.example"));
    assert!(!vt.reported_cwd_is_local());

    vt.process(b"\x1b]7;file://localhost/tmp\x07");
    assert_eq!(vt.reported_cwd(), Some(std::path::Path::new("/tmp")));
    assert_eq!(vt.reported_cwd_host(), Some("localhost"));
    assert!(vt.reported_cwd_is_local());

    vt.process(b"\x1b]7;file:///var/log\x07");
    assert_eq!(vt.reported_cwd(), Some(std::path::Path::new("/var/log")));
    assert_eq!(vt.reported_cwd_host(), None);
    assert!(vt.reported_cwd_is_local());

    // Malformed file://host without a path slash must not overwrite cwd with the hostname.
    vt.process(b"\x1b]7;file://onlyhost\x07");
    assert_eq!(vt.reported_cwd(), Some(std::path::Path::new("/var/log")));
}
