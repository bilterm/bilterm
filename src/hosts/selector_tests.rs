use super::*;

fn known(n: &str) -> bool {
    matches!(n, "monster" | "om.lab" | "gpu-1")
}

fn none(_: &str) -> bool {
    false
}

fn sel(host: HostPart, local: Option<&str>) -> HostSelector {
    HostSelector { host, local: local.map(str::to_string) }
}

fn name(n: &str, local: Option<&str>) -> HostSelector {
    sel(HostPart::Name(n.into()), local)
}

fn tag(t: &str, local: Option<&str>) -> HostSelector {
    sel(HostPart::Tag(t.into()), local)
}

fn parse(raw: &str) -> Result<HostSelector, String> {
    parse_host_selector(raw, known)
}

/// Every input `src/wm/coordinates_tests.rs` parses successfully, in each spelling used there.
const COORDS: &[&str] = &[
    "(d0:(w1,s1,y2,p1))",
    "  ( d0 : ( w1 , s1 , y2 ) ) ",
    "(w1,main,y2)",
    "(w1,main,#2,%3)",
    "(main,2)",
    "(Wksp: w1, Sess: main, Win: y2, Pane: %3)",
    "(pane: %3, WIN: #2, sess: main, wksp: w1)",
    "(Win: 2)",
    "(Daemon: d0, Win: y2)",
    "d0:w1:s1:y2:p1",
    "d0/w1/s1/y2/p1",
    "w1:s1:y2",
    "w12:p6",
    "s1:y2",
    "w1:main:y2:%3",
    "d0:w1:main:y2",
    "d0:w1:main:y2:%3",
    "#2",
    "Y2",
    "y2",
    "2",
    "%3",
    "P6",
    "w1",
    "w1:p2",
    "p3",
    "y99",
    "d1:y2",
    "w2:s1:y2",
    "nosuchsession:y2",
    "(*,*,y2)",
    "(d0:(w1,main,y2,%3))",
];

#[test]
fn local_coordinates_pass_through_unchanged() {
    for raw in COORDS {
        assert!(TargetCoord::parse(raw).is_ok(), "fixture is not a coordinate: {raw:?}");
        assert_eq!(parse(raw), Ok(sel(HostPart::Local, Some(raw))), "{raw:?}");
    }
}

#[test]
fn unrecognised_local_text_is_left_for_the_local_resolver() {
    for raw in ["my pane", "claude-2", "a:b:c:d:e:f", "w1::y2", ":w1", "monsters:w1", "Monster:w1", "nobody:", "w1:@gpu", "user@box:w1"] {
        assert_eq!(parse(raw), Ok(sel(HostPart::Local, Some(raw))), "{raw:?}");
    }
}

#[test]
fn known_host_prefix() {
    assert_eq!(parse("monster:w1:p2"), Ok(name("monster", Some("w1:p2"))));
    assert_eq!(parse("om.lab:%3"), Ok(name("om.lab", Some("%3"))));
    assert_eq!(parse("gpu-1:2"), Ok(name("gpu-1", Some("2"))));
    assert_eq!(parse("monster"), Ok(name("monster", None)));
}

#[test]
fn unknown_host_is_local() {
    for raw in ["monster:w1:p2", "monster"] {
        assert_eq!(parse_host_selector(raw, none), Ok(sel(HostPart::Local, Some(raw))));
    }
}

#[test]
fn every_coordinate_form_works_behind_a_host_or_tag() {
    for raw in COORDS.iter().filter(|c| c.trim() == **c) {
        assert_eq!(parse(&format!("monster:{raw}")), Ok(name("monster", Some(raw))), "{raw:?}");
        assert_eq!(parse(&format!("@gpu:{raw}")), Ok(tag("gpu", Some(raw))), "{raw:?}");
    }
}

#[test]
fn non_coordinate_rest_is_opaque() {
    for rest in ["claude-2", "my pane", "*", "w1:main:y2", "s1:abc", "other:w1"] {
        assert_eq!(parse(&format!("monster:{rest}")), Ok(name("monster", Some(rest))), "{rest:?}");
    }
}

#[test]
fn coordinate_looking_rest_is_validated() {
    for rest in ["y2:w1", "w1:w2", "w1::y2", ":w1", ":", "w1:", "1:2:3:4:5:6", "(w1,s1,y2", "(Foo: 1)", "(w1)"] {
        for head in ["monster", "@gpu"] {
            let raw = format!("{head}:{rest}");
            assert!(parse(&raw).is_err(), "should fail: {raw:?}");
        }
    }
}

#[test]
fn tags() {
    assert_eq!(parse("@gpu"), Ok(tag("gpu", None)));
    assert_eq!(parse("@gpu:w1:p2"), Ok(tag("gpu", Some("w1:p2"))));
    assert_eq!(parse_host_selector("@A_b.c-9", none), Ok(tag("A_b.c-9", None)));
    // '@' always means a tag, even when a link shares the name.
    assert_eq!(parse("@monster"), Ok(tag("monster", None)));
}

#[test]
fn host_links_win_over_coordinate_heads() {
    let is_host = |n: &str| matches!(n, "w1" | "d0" | "y2" | "2");
    assert_eq!(parse_host_selector("w1:p2", is_host), Ok(name("w1", Some("p2"))));
    assert_eq!(parse_host_selector("d0:w1:s1:y2", is_host), Ok(name("d0", Some("w1:s1:y2"))));
    assert_eq!(parse_host_selector("y2", is_host), Ok(name("y2", None)));
    assert_eq!(parse_host_selector("2", is_host), Ok(name("2", None)));
    // Without the link the same text is a local coordinate.
    assert_eq!(parse_host_selector("w1:p2", none), Ok(sel(HostPart::Local, Some("w1:p2"))));
    // Only ':' separates a host, so the '/' and tuple spellings stay local.
    for raw in ["w1/p2", "(w1,main,y2)"] {
        assert_eq!(parse_host_selector(raw, is_host), Ok(sel(HostPart::Local, Some(raw))));
    }
}

#[test]
fn errors() {
    for bad in [
        "",
        "   ",
        "@",
        "@:w1",
        "@gpu:",
        "@bad tag",
        "@gpu ",
        "@g/pu",
        "@@gpu",
        "@gp\u{fc}",
        "monster:",
        "@gpu\n",
        "monster:w1\t",
        "w1\u{1b}[2J",
        "y2\0",
        "-",
        "-oProxyCommand=x",
        "-x:w1",
        "monster:-x",
        " monster",
        "monster ",
        " monster:w1",
        "monster :w1",
        "monster: w1",
        "monster:w1 ",
        "monster: ",
        " @gpu",
        "@gpu: w1",
    ] {
        assert!(parse(bad).is_err(), "should fail: {bad:?}");
    }
}

#[test]
fn a_host_the_link_table_could_not_hold_is_rejected() {
    for raw in ["a b:w1", "me@box:w1", "a/b"] {
        assert!(parse_host_selector(raw, |_| true).is_err(), "should fail: {raw:?}");
    }
}

#[test]
fn length_is_capped_in_bytes() {
    let fits = "a".repeat(MAX_SELECTOR_LEN);
    assert_eq!(parse(&fits), Ok(sel(HostPart::Local, Some(&fits))));
    for long in ["a".repeat(MAX_SELECTOR_LEN + 1), format!("@{}", "g".repeat(MAX_SELECTOR_LEN)), "\u{e9}".repeat(129), "x".repeat(1 << 20)] {
        let e = parse(&long).unwrap_err();
        assert!(e.len() < 100, "error must not echo the input: {} bytes", e.len());
    }
}

#[test]
fn is_remote() {
    assert!(parse("monster").unwrap().is_remote());
    assert!(parse("@gpu:w1").unwrap().is_remote());
    assert!(!parse("w1:p2").unwrap().is_remote());
}

#[test]
fn round_trip() {
    let mut inputs: Vec<String> = COORDS.iter().map(|s| s.to_string()).collect();
    for head in ["monster", "om.lab", "gpu-1", "@gpu", "@a.b"] {
        inputs.push(head.to_string());
        inputs.extend(COORDS.iter().filter(|c| c.trim() == **c).map(|c| format!("{head}:{c}")));
    }
    for raw in &inputs {
        let parsed = parse(raw).unwrap_or_else(|e| panic!("{raw:?}: {e}"));
        let text = parsed.to_selector_string();
        assert_eq!(&text, raw);
        assert_eq!(parse(&text), Ok(parsed));
    }
}
