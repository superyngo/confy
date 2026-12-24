//! Document-level conversion keeps every value (audit H4 / backlog `B10`,
//! `B54`): each case converts exactly, is listed in the warnings, or is refused.

use confy_core::model::any_doc::AnyDocument;
use confy_core::model::convert::{convert, ConvertResult, ConvertWarning};
use confy_core::model::document::{ConfigDocument, DocFormat};
use confy_core::model::value::{Item, Value};
use proptest::prelude::*;
use DocFormat::{Json, Toml, Yaml};

fn try_conv(src: &str, from: DocFormat, to: DocFormat) -> Result<ConvertResult, String> {
    let doc = AnyDocument::from_str_as(src, from).unwrap_or_else(|e| panic!("{src:?}: {e}"));
    convert(&doc, to).map_err(|e| e.0)
}

fn conv(src: &str, from: DocFormat, to: DocFormat) -> ConvertResult {
    try_conv(src, from, to).unwrap_or_else(|e| panic!("{src:?} {from:?}->{to:?}: {e}"))
}

#[track_caller]
fn check(src: &str, from: DocFormat, to: DocFormat, want: &str) {
    assert_eq!(conv(src, from, to).text, want, "{src:?} {from:?}->{to:?}");
}

/// The string `a` holds, read back from the JSON conversion of a YAML / TOML file.
#[track_caller]
fn string_a(src: &str, from: DocFormat) -> String {
    let text = conv(src, from, Json).text;
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    v["a"].as_str().unwrap_or_else(|| panic!("{text}")).into()
}

// ── strings ────────────────────────────────────────────────────────────────────

#[test]
fn json_surrogate_pairs_decode_in_values_and_keys() {
    let src = "{\"a\": \"\\ud83d\\ude00\", \"\\ud83d\\ude00\\n\\u00e9\": 1}\n";
    check(src, Json, Yaml, "a: 😀\n\"😀\\né\": 1\n");
    check(src, Json, Toml, "a = \"😀\"\n\"😀\\né\" = 1\n");
}

#[test]
fn a_lone_surrogate_stays_visible_and_is_warned_about() {
    for s in [
        "\\ud83d",
        "\\ude00",
        "\\ud83dx",
        "\\ud83d\\n",
        "\\ud83d\\u0041",
    ] {
        let r = conv(&format!("{{\"a\": \"{s}\"}}\n"), Json, Toml);
        assert!(r.text.contains(&s[1..6]), "{s}: {}", r.text);
        assert_eq!(r.warnings, vec![ConvertWarning::LoneSurrogate], "{s}");
    }
    let r = conv("{\"\\ud83d\": 1}\n", Json, Yaml);
    assert_eq!(r.warnings, vec![ConvertWarning::LoneSurrogate]);
}

#[test]
fn control_characters_are_escaped_in_every_target() {
    let src = "{\"a\\u0007\": \"x\\u0000\\u0007\\b\\f\\r\\u007f\\u0085\\u2028\\ufeffy\"}\n";
    check(
        src,
        Json,
        Yaml,
        "\"a\\x07\": \"x\\x00\\x07\\x08\\x0c\\r\\x7f\\x85\\u2028\\ufeffy\"\n",
    );
    let toml = conv(src, Json, Toml).text;
    assert!(toml.contains("\\u0000\\u0007\\b\\f\\r\\u007F"), "{toml}");
    let (want, _) = AnyDocument::from_str_as(src, Json)
        .unwrap()
        .to_value()
        .unwrap();
    for (text, fmt) in [(toml, Toml), (conv(src, Json, Yaml).text, Yaml)] {
        let back = conv(&text, fmt, Json).text;
        serde_json::from_str::<serde_json::Value>(&back).expect("valid JSON");
        let (got, _) = AnyDocument::from_str_as(&back, Json)
            .unwrap()
            .to_value()
            .unwrap();
        assert_eq!(got, want, "{fmt:?}");
    }
}

#[test]
fn yaml_double_quoted_escapes_all_decode() {
    let src = r#"a: "\0\a\b\t\n\v\f\r\e\ \"\/\\\N\_\L\P\x41\u00e9\U0001F600""#;
    assert_eq!(
        string_a(&format!("{src}\n"), Yaml),
        "\0\u{7}\u{8}\t\n\u{b}\u{c}\r\u{1b} \"/\\\u{85}\u{a0}\u{2028}\u{2029}Aé😀"
    );
}

#[test]
fn toml_multiline_strings_follow_the_spec() {
    let cases = [
        ("a = \"\"\"\nx \\\n   y\nz\"\"\"\n", "x y\nz"),
        ("a = \"\"\"x \\  \n\n   y\"\"\"\n", "x y"),
        ("a = \"\"\"\r\nx\r\ny\"\"\"\r\n", "x\ny"),
        ("a = '''\r\nx\\n\r\n'''\r\n", "x\\n\n"),
        ("a = \"\"\"x \"q\" \"\"\"\"\n", "x \"q\" \""),
        ("a = \"\\u00e9\\U0001F600\\b\"\n", "é😀\u{8}"),
    ];
    for (src, want) in cases {
        assert_eq!(string_a(src, Toml), want, "{src:?}");
    }
}

#[test]
fn yaml_block_text_follows_chomping_folding_and_indent() {
    let cases = [
        ("|\n  x\n  y\n", "x\ny\n"),
        ("|-\n  x\n  y\n", "x\ny"),
        ("|+\n  x\n\n\n", "x\n\n\n"),
        ("|\n  x\n\n\n", "x\n"),
        ("|\n  x", "x"),
        ("|\n  x \n \n  y\n", "x \n\ny\n"),
        ("|\n\n  x\n", "\nx\n"),
        ("|2\n    x\n   y\n", "  x\n y\n"),
        ("|-2\n    x\n", "  x"),
        ("|\n    x\n      y\n", "x\n  y\n"),
        ("|\n", ""),
        ("|+\n\n\n", "\n\n"),
        ("|\r\n  x\r\n  y\r\n", "x\ny\n"),
        ("| # note\n  x\n", "x\n"),
        (">\n  one\n  two\n", "one two\n"),
        (">\n  one\n  two\n\n  three\n", "one two\nthree\n"),
        (">\n  one\n\n\n  two\n", "one\n\ntwo\n"),
        (">-\n  one\n  two\n", "one two"),
        (">+\n  one\n  two\n\n", "one two\n\n"),
        (">\n  one\n    deep\n  two\n", "one\n  deep\ntwo\n"),
        (">\n  one\n\n    deep\n\n  two\n", "one\n\n  deep\n\ntwo\n"),
        (">\n\n  one\n  two\n", "\none two\n"),
        ("|\n   x\n  # not text\n", "x\n"),
    ];
    for (block, want) in cases {
        assert_eq!(string_a(&format!("a: {block}"), Yaml), want, "{block:?}");
    }
    // The indent digit counts from the parent's own column.
    let nested = conv("m:\n    a: |2\n        x\n", Yaml, Json).text;
    assert!(nested.contains("\"  x\\n\""), "{nested}");
    let item = conv("l:\n  - |1\n      x\n  - 1\n", Yaml, Json).text;
    assert!(item.contains("\"   x\\n\""), "{item}");
    let item_map = conv("- a: |2\n      x\n", Yaml, Json).text;
    assert!(item_map.contains("\"  x\\n\""), "{item_map}");
}

// ── numbers ────────────────────────────────────────────────────────────────────

#[test]
fn big_integers_keep_their_digits() {
    for n in [
        "9223372036854775807",
        "-9223372036854775808",
        "9223372036854775808",
        "-99999999999999999999999999999999999999999999",
    ] {
        check(
            &format!("{{\"a\": {n}}}\n"),
            Json,
            Yaml,
            &format!("a: {n}\n"),
        );
        check(
            &format!("a: {n}\n"),
            Yaml,
            Json,
            &format!("{{\n  \"a\": {n}\n}}\n"),
        );
    }
    for (src, want) in [
        ("0xFFFFFFFFFFFFFFFF", "18446744073709551615"),
        ("0o777777777777777777777777", "4722366482869645213695"),
        (
            "0x100000000000000000000000000000000",
            "340282366920938463463374607431768211456",
        ),
    ] {
        check(
            &format!("a: {src}\n"),
            Yaml,
            Json,
            &format!("{{\n  \"a\": {want}\n}}\n"),
        );
    }
}

#[test]
fn an_integer_toml_cannot_hold_becomes_text_with_a_warning() {
    let r = conv("{\"a\": 9223372036854775808}\n", Json, Toml);
    assert_eq!(r.text, "a = \"9223372036854775808\"\n");
    assert_eq!(r.warnings, vec![ConvertWarning::BigIntToString]);
    let r = conv("{\"a\": -9223372036854775808}\n", Json, Toml);
    assert_eq!(r.text, "a = -9223372036854775808\n");
    assert!(r.warnings.is_empty());
}

#[test]
fn decimals_keep_their_digits() {
    for (n, want) in [
        ("3.141592653589793238462643", "3.141592653589793238462643"),
        ("1e400", "1.0e+400"),
        ("-1.5E-400", "-1.5e-400"),
        // A form the shortest decimal already states exactly stays normalized.
        ("1.10", "1.1"),
        ("1e3", "1000.0"),
        ("-0.0", "-0.0"),
        ("0e500", "0.0"),
    ] {
        check(
            &format!("{{\"a\": {n}}}\n"),
            Json,
            Yaml,
            &format!("a: {want}\n"),
        );
        check(
            &format!("{{\"a\": {n}}}\n"),
            Json,
            Toml,
            &format!("a = {want}\n"),
        );
        check(
            &format!("a: {n}\n"),
            Yaml,
            Json,
            &format!("{{\n  \"a\": {want}\n}}\n"),
        );
    }
    check(
        "a = 1_000.123_456_789_012_345_678_9\n",
        Toml,
        Yaml,
        "a: 1000.1234567890123456789\n",
    );
    check(
        "a: +.10000000000000000000001\n",
        Yaml,
        Toml,
        "a = 0.10000000000000000000001\n",
    );
}

// ── YAML quoting ───────────────────────────────────────────────────────────────

#[test]
fn strings_another_yaml_reader_could_mistake_are_quoted() {
    for s in [
        "0o17",
        "0x1F",
        "+0x1F",
        "0b11",
        "1_000",
        ".inf",
        "+.inf",
        ".NaN",
        ".5",
        "5.",
        "1e3",
        "yes",
        "No",
        "ON",
        "off",
        "y",
        "N",
        "2024-01-01",
        "2024-01-01T10:00:00Z",
        "12:30:45",
        "1:30",
        "=",
        "<<",
        "a\tb",
        "a:\tb",
        "a\u{85}b",
        "null",
        "~",
        "true",
        "007",
        "99999999999999999999",
    ] {
        let json = serde_json::to_string(s).unwrap();
        for src in [format!("{{\"a\": {json}}}\n"), format!("{{{json}: 1}}\n")] {
            let text = conv(&src, Json, Yaml).text;
            assert!(text.contains('"'), "{src} -> {text}");
        }
    }
    for s in [
        "abc",
        "a b",
        "1.2.3",
        "127.0.0.1",
        "v1",
        "a:b",
        "é",
        "2024-01-x",
        "nope",
        "0x",
    ] {
        check(
            &format!("{{\"a\": \"{s}\"}}\n"),
            Json,
            Yaml,
            &format!("a: {s}\n"),
        );
    }
}

#[test]
fn datetimes_are_written_quoted_as_the_warning_says() {
    for d in ["1979-05-27T07:32:00Z", "1979-05-27", "07:32:00"] {
        let r = conv(&format!("a = {d}\n"), Toml, Yaml);
        assert_eq!(r.text, format!("a: \"{d}\"\n"));
        assert_eq!(r.warnings, vec![ConvertWarning::DatetimeToString]);
    }
}

// ── the document root ──────────────────────────────────────────────────────────

#[test]
fn a_root_list_stays_a_list() {
    check("- 1\n", Yaml, Json, "[\n  1\n]\n");
    check("- # c\n", Yaml, Json, "[\n  null // c\n]\n");
    check("[1]\n", Json, Yaml, "- 1\n");
    check("[1]\n", Json, Json, "[\n  1\n]\n");
    check("[]\n", Json, Json, "[]\n");
    check("1\n", Json, Json, "1\n");
    for src in ["[1]\n", "[]\n", "[ // c\n]\n", "// [\n[]\n", "/* { */ []\n"] {
        let e = try_conv(src, Json, Toml).unwrap_err();
        assert!(e.contains("not a table"), "{src:?}: {e}");
    }
}

#[test]
fn a_root_yaml_cannot_hold_is_refused_plainly() {
    for src in ["1\n", "\"a\"\n", "null\n", "[]\n"] {
        let e = try_conv(src, Json, Yaml).unwrap_err();
        assert!(e.contains("cannot convert to YAML"), "{src:?}: {e}");
        assert!(!e.contains("internal"), "{src:?}: {e}");
    }
}

#[test]
fn a_key_the_output_would_have_twice_is_refused_by_name() {
    for (src, from, to, key) in [
        ("{\"a\": 1, \"a\": 2}\n", Json, Toml, "a"),
        ("{\"a\": 1, \"a\": 2}\n", Json, Yaml, "a"),
        ("[{\"o\": {\"b\": 1, \"\\u0062\": 2}}]\n", Json, Yaml, "b"),
        (
            "#:schema ./s.json\n\"$schema\" = \"t\"\n",
            Toml,
            Json,
            "$schema",
        ),
        (
            "# yaml-language-server: $schema=./s.json\n$schema: t\n",
            Yaml,
            Json,
            "$schema",
        ),
    ] {
        let e = try_conv(src, from, to).unwrap_err();
        let want = format!("the converted file would have the key `{key}` twice");
        assert_eq!(e, want, "{src:?}");
    }
    // The same key in two maps, and JSON kept as JSON.
    check("{\"a\": {\"a\": 1}}\n", Json, Yaml, "a:\n  a: 1\n");
    check(
        "{\"a\": 1, \"a\": 2}\n",
        Json,
        Json,
        "{\n  \"a\": 1,\n  \"a\": 2\n}\n",
    );
}

// ── comments ───────────────────────────────────────────────────────────────────

#[test]
fn a_comment_is_dropped_only_with_a_warning() {
    let dropped = |src: &str, from, to| {
        let r = conv(src, from, to);
        r.warnings.contains(&ConvertWarning::CommentDropped)
    };
    assert!(dropped("// c\n1\n", Json, Json));
    assert!(dropped("a: |\n   x\n  # c\n", Yaml, Json));
    assert!(!dropped("{\"m\": {\n // m\n}}\n", Json, Yaml));
}

#[test]
fn comments_in_toml() {
    // In a list and beside it; a list without comments stays on one line.
    check(
        "l: # l\n  # one\n  - 1 # a\n  - # in\n    - 2 # b\n  - [3, 4]\n  # end\n",
        Yaml,
        Toml,
        "l = [\n  # one\n  1,  # a\n  [\n    2,  # b\n  ],  # in\n  [3, 4],\n  # end\n]  # l\n",
    );
    // An inline table and an empty one have no place inside.
    check(
        "{\"e\": {\n // none\n}, \"f\": [\n // none\n], \"l\": [1, {\"x\": [2 // x\n]}]}\n",
        Json,
        Toml,
        "# none\ne = {}\nf = [\n  # none\n]\nl = [\n  1,\n  # x\n  { x = [2] },\n]\n",
    );
    // Beside a header, and above the section it is about.
    check(
        "{\n// a\n\"a\": {\n// x\n\"x\": 1},\n// k\n\"k\": 1,\n// b\n\"b\": {\"y\": 2} // beside b\n// end\n}\n",
        Json,
        Toml,
        "# k\nk = 1\n# end\n\n# a\n[a]\n# x\nx = 1\n\n# b\n[b]  # beside b\ny = 2\n",
    );
    check(
        "{\"p\": [\n// first\n{\"n\": 1}, // beside\n// second\n{\"n\": 2}\n// end\n] // group\n}\n",
        Json,
        Toml,
        "# group\n# first\n[[p]]  # beside\nn = 1\n\n# second\n[[p]]\nn = 2\n# end\n",
    );
    // The schema line stays first.
    check(
        "# yaml-language-server: $schema=./s.json\n# t\nt:\n  x: 1\n",
        Yaml,
        Toml,
        "#:schema ./s.json\n\n# t\n[t]\nx = 1\n",
    );
}

#[test]
fn comments_in_yaml() {
    check(
        "{\"m\": {\"x\": 1}, // m\n\"l\": [[1], // in\n{\"q\": 1}, // q\n{\n// o\n\"o\": 1}, {\"p\": 1}] // l\n}\n",
        Json,
        Yaml,
        "m:  # m\n  x: 1\nl:  # l\n  -  # in\n    - 1\n  -  # q\n    q: 1\n  -\n    # o\n    o: 1\n  - p: 1\n",
    );
    check(
        "{\"e\": {\n // none\n}, // e\n\"l\": [[\n // none\n], {\"x\": [\n // x\n]}]}\n",
        Json,
        Yaml,
        "# none\ne: {}  # e\nl:\n  # none\n  - []\n  -\n    # x\n    x: []\n",
    );
}

#[test]
fn a_yaml_key_with_only_comments_under_it_is_null() {
    check(
        "r: # one\n  # two\n  # three\nl:\n  - # four\n  - 1\ne: {}\n",
        Yaml,
        Json,
        "{\n  // two\n  // three\n  \"r\": null, // one\n  \"l\": [\n    null, // four\n    1\n  ],\n  \"e\": {}\n}\n",
    );
    let refused = |src| try_conv(src, Yaml, Toml).err().unwrap();
    assert_eq!(refused("r:\n  # two\n"), refused("r:\n"));
}

#[test]
fn a_date_like_key_survives_as_a_toml_header() {
    check(
        "{\"2024-01-01\": {\"x\": 1}, \"2024-01-01-b\": {\"x\": 1}}\n",
        Json,
        Toml,
        "\n[\"2024-01-01\"]\nx = 1\n\n[2024-01-01-b]\nx = 1\n",
    );
    check("{\"2024-1\": 1}\n", Json, Toml, "2024-1 = 1\n");
}

// ── any value, every format ────────────────────────────────────────────────────

fn scalar() -> impl Strategy<Value = serde_json::Value> {
    use serde_json::json;
    prop_oneof![
        any::<bool>().prop_map(|b| json!(b)),
        any::<i64>().prop_map(|n| json!(n)),
        any::<f64>()
            .prop_filter("finite", |f| f.is_finite())
            .prop_map(|f| json!(f)),
        any::<String>().prop_map(|s| json!(s)),
        // Short texts out of the characters YAML and TOML give meaning to.
        "[-+.0-9xobeEn_:~#&*!|>%@`'\"{}\\[\\], \t\n\r\\\\=<?yN\u{0}\u{7}\u{85}\u{feff}]{0,6}"
            .prop_map(|s| json!(s)),
    ]
}

fn table() -> impl Strategy<Value = serde_json::Value> {
    let map =
        |v: Vec<(String, serde_json::Value)>| serde_json::Value::Object(v.into_iter().collect());
    let entry = |inner| proptest::collection::vec(("[-+.0-9xe:#\"' a\n\u{e9}]{0,4}", inner), 0..4);
    let any = scalar().prop_recursive(3, 24, 4, move |inner| {
        prop_oneof![
            proptest::collection::vec(inner.clone(), 0..4).prop_map(serde_json::Value::Array),
            entry(inner).prop_map(map),
        ]
    });
    proptest::collection::vec(("[-+.0-9xe:#\"' a\n\u{e9}]{0,4}", any), 0..4).prop_map(map)
}

/// `v` as JSON with numbered comments (`<c0>`, …) above, beside and below its
/// entries, as the bits of `seed` have it.
fn commented(v: &serde_json::Value, seed: &mut u64, count: &mut usize) -> String {
    let mut comment = || {
        *seed = seed.rotate_left(7).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        if *seed >> 62 != 0 {
            return String::new();
        }
        *count += 1;
        format!(" // <c{}>", *count - 1)
    };
    let (open, close, entries): (_, _, Vec<_>) = match v {
        serde_json::Value::Object(m) => {
            let key = |k: &String| format!("{}: ", serde_json::json!(k));
            ('{', '}', m.iter().map(|(k, v)| (key(k), v)).collect())
        }
        serde_json::Value::Array(a) => ('[', ']', a.iter().map(|v| (String::new(), v)).collect()),
        scalar => return scalar.to_string(),
    };
    let mut around: Vec<String> = (0..entries.len() * 2 + 1).map(|_| comment()).collect();
    let end = around.pop().unwrap();
    let last = entries.len().saturating_sub(1);
    let mut out = format!("{open}\n");
    for (i, (key, v)) in entries.into_iter().enumerate() {
        let comma = if i < last { "," } else { "" };
        let value = commented(v, seed, count);
        out += &format!(
            "{}\n{key}{value}{comma}{}\n",
            around[i * 2],
            around[i * 2 + 1]
        );
    }
    out + &format!("{end}\n{close}")
}

fn plain(v: &Value) -> serde_json::Value {
    confy_core::schema::value_bridge::value_to_json(v)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(1500))]

    /// Every comment gets through every format, once.
    #[test]
    fn a_conversion_keeps_every_comment(v in table(), mut seed in 1u64..) {
        let mut count = 0;
        let mut text = commented(&v, &mut seed, &mut count) + "\n";
        let mut from = Json;
        for to in [Yaml, Toml, Yaml, Json, Toml, Json] {
            let r = conv(&text, from, to);
            for i in 0..count {
                let found = r.text.matches(&format!("<c{i}>")).count();
                prop_assert_eq!(found, 1, "<c{}> {:?}->{:?}\n{}\n{}", i, from, to, text, r.text);
            }
            (text, from) = (r.text, to);
        }
        let doc = AnyDocument::from_str_as(&text, Json).unwrap();
        prop_assert_eq!(plain(&doc.to_value().unwrap().0), v, "{}", text);
    }

    /// JSON → YAML / TOML → JSON gives the same value, and so does reading the
    /// middle file directly.
    #[test]
    fn any_value_survives_every_format(v in table()) {
        // TOML writes tables after plain entries, so order may change; maps compare unordered.
        for mid in [Yaml, Toml] {
            let r = conv(&v.to_string(), Json, mid);
            let (read, _) = AnyDocument::from_str_as(&r.text, mid).unwrap().to_value().unwrap();
            prop_assert_eq!(&plain(&read), &v, "{:?}: {}", mid, r.text);
            let back = conv(&r.text, mid, Json).text;
            let back: serde_json::Value = serde_json::from_str(&back).unwrap();
            prop_assert_eq!(&back, &v, "{:?}: {}", mid, r.text);
        }
    }
}

#[test]
fn schema_validation_reads_a_big_integer_as_a_number() {
    let doc =
        AnyDocument::from_str_as("{\"a\": 18446744073709551615, \"b\": 1e400}\n", Json).unwrap();
    let (value, _) = doc.to_value().unwrap();
    assert!(matches!(&value, Value::Map(i) if matches!(i[0], Item::Node { .. })));
    let json = plain(&value);
    assert_eq!(json["a"].as_u64(), Some(u64::MAX));
    assert!(json["b"].is_number());
    let doc = AnyDocument::from_str_as("[1]\n", Json).unwrap();
    assert!(plain(&doc.to_value().unwrap().0).is_array());
}
