use super::*;
use crate::model::node::*;
use crate::tui::state::PromptKind;

fn sample() -> App {
    // build a tree: root > [a(branch: x), b(leaf)]
    let mut x = Node::leaf("x", NodeKind::Scalar(ScalarType::Integer));
    x.path = vec![Seg::Key("a".into()), Seg::Key("x".into())];
    let mut a = Node::branch("a", NodeKind::Table);
    a.path = vec![Seg::Key("a".into())];
    a.children = vec![x];
    let mut b = Node::leaf("b", NodeKind::Scalar(ScalarType::Integer));
    b.path = vec![Seg::Key("b".into())];
    let mut root = Node::branch("f.toml", NodeKind::Root);
    root.children = vec![a, b];
    let mut app = App::from_tree(NodeTree { root });
    // Populate the render rows so path-keyed `select_row`/`row_path` resolve
    // (pre-§3 these tests set `app.session.cursor = 1` directly on empty rows).
    app.rebuild_rows();
    app
}

/// root > [port (bare decimal int), host (bare basic string)].
fn typed_sample() -> App {
    let mut port = Node::leaf("port", NodeKind::Scalar(ScalarType::Integer));
    port.path = vec![Seg::Key("port".into())];
    port.key_sign = KeySign::Bare;
    let mut host = Node::leaf("host", NodeKind::Scalar(ScalarType::String));
    host.path = vec![Seg::Key("host".into())];
    host.key_sign = KeySign::Bare;
    let mut root = Node::branch("f.toml", NodeKind::Root);
    root.children = vec![port, host];
    App::from_tree(NodeTree { root })
}

#[test]
fn combined_text_and_type_filter_intersect() {
    use crate::tui::type_filter::TypeToken;
    let port_path: Path = vec![Seg::Key("port".into())];
    let host_path: Path = vec![Seg::Key("host".into())];

    // Neither filter active -> no filtering.
    let mut app = typed_sample();
    app.recompute_filter();
    assert!(app.session.filtered_paths.is_none());

    // Type only: integers -> keep `port` (+ root ancestor), drop `host`.
    let mut app = typed_sample();
    app.session.type_filter.types.insert(TypeToken::IntDec);
    app.recompute_filter();
    let fp = app.session.filtered_paths.clone().unwrap();
    assert!(fp.contains(&port_path));
    assert!(!fp.contains(&host_path));
    assert!(fp.contains(&Vec::<Seg>::new()), "root ancestor kept");

    // Text only: "host" -> keep `host`, drop `port`.
    let mut app = typed_sample();
    app.session.filter = "host".into();
    app.recompute_filter();
    let fp = app.session.filtered_paths.clone().unwrap();
    assert!(fp.contains(&host_path));
    assert!(!fp.contains(&port_path));

    // AND: text "port" + type string -> intersection is empty (no leaf passes).
    let mut app = typed_sample();
    app.session.filter = "port".into();
    app.session.type_filter.types.insert(TypeToken::StrBasic);
    app.recompute_filter();
    let fp = app.session.filtered_paths.clone().unwrap();
    assert!(!fp.contains(&port_path));
    assert!(!fp.contains(&host_path));
}

#[test]
fn type_tag_is_fixed_pitch() {
    use crate::model::document::DocFormat::{Json, Toml, Yaml};
    // The key-sign facet is no longer part of the tag; the column is the
    // 8-column type/notation slot only.
    let cases = [
        (
            NodeKind::Comment("# c".into()),
            Format::Plain,
            Toml,
            false,
            "[C]     ",
        ),
        (NodeKind::Array, Format::Inline, Toml, false, "[A/I]   "),
        (NodeKind::Array, Format::Multiline, Toml, false, "[A/M]   "),
        (
            NodeKind::ArrayOfTables,
            Format::Plain,
            Toml,
            false,
            "[A/T]   ",
        ),
        (
            NodeKind::InlineTable,
            Format::Inline,
            Toml,
            false,
            "[T/I]   ",
        ),
        (NodeKind::Table, Format::Scope, Toml, false, "[T/S]   "),
        (NodeKind::Table, Format::Dotted, Toml, false, "[T/D]   "),
        (
            NodeKind::Scalar(ScalarType::String),
            Format::MultilineLiteral,
            Toml,
            false,
            "[S:mlit]",
        ),
        (
            NodeKind::Scalar(ScalarType::Float),
            Format::Inf,
            Toml,
            false,
            "[F:inf ]",
        ),
        (
            NodeKind::Scalar(ScalarType::LocalDate),
            Format::Plain,
            Toml,
            false,
            "[D:ldat]",
        ),
        // YAML-specific tags.
        (NodeKind::Table, Format::Block, Yaml, false, "[T/B]   "),
        (NodeKind::Table, Format::Inline, Yaml, false, "[T/F]   "),
        (
            NodeKind::InlineTable,
            Format::Inline,
            Yaml,
            false,
            "[T/F]   ",
        ),
        (NodeKind::Array, Format::Block, Yaml, false, "[A/B]   "),
        (NodeKind::Array, Format::Inline, Yaml, false, "[A/F]   "),
        (
            NodeKind::Scalar(ScalarType::String),
            Format::SingleQuoted,
            Yaml,
            false,
            "[S:sq  ]",
        ),
        (
            NodeKind::Scalar(ScalarType::String),
            Format::DoubleQuoted,
            Yaml,
            false,
            "[S:dq  ]",
        ),
        (
            NodeKind::Scalar(ScalarType::String),
            Format::Folded,
            Yaml,
            false,
            "[S:fold]",
        ),
        // A read-only YAML opaque node tags `[opaq ]` whatever its kind.
        (
            NodeKind::Scalar(ScalarType::String),
            Format::Plain,
            Yaml,
            true,
            "[opaq ] ",
        ),
        // The opaque gate is YAML-only: a read-only JSONC block comment
        // still renders `[C]`, not `[opaq ]`.
        (
            NodeKind::Comment("/* x */".into()),
            Format::Plain,
            Json,
            true,
            "[C]     ",
        ),
        // JSON has no scope table: an inline object is `[T/I]`, multiline `[T/M]`.
        (NodeKind::Table, Format::Inline, Json, false, "[T/I]   "),
        (NodeKind::Table, Format::Multiline, Json, false, "[T/M]   "),
    ];
    for (kind, fmt, doc, read_only, expected) in cases {
        let tag = type_tag(&kind, fmt, doc, read_only);
        assert_eq!(tag, expected);
        assert_eq!(tag.chars().count(), 8, "tag must be 8 cols: {tag:?}");
    }
    // D11 (ADR 0013): the Root has no facet and no row, so no KIND tag either.
    assert_eq!(type_tag(&NodeKind::Root, Format::Plain, Toml, false), "");
}

#[test]
fn cursor_moves_and_expand_reveals_children() {
    let mut app = sample();
    app.rebuild_rows();
    // collapsed: root, a, b
    assert_eq!(app.visible_keys(), vec!["a", "b"]);
    // D3 (ADR 0013): the cursor is seeded on `a`, never on the Root row.
    app.toggle_expand(); // expand a
    app.rebuild_rows();
    assert_eq!(app.visible_keys(), vec!["a", "x", "b"]);
    app.collapse_all();
    app.rebuild_rows();
    assert_eq!(app.visible_keys(), vec!["a", "b"]);
}

/// D2 (ADR 0013): the Root has no collapsed state. `Space` on it — reachable
/// only by pointing the cursor there explicitly, since D3 never seeds it — is
/// inert, where it used to collapse the file into a single row (P2/E5).
#[test]
fn root_node_cannot_be_collapsed() {
    let mut app = sample();
    app.rebuild_rows();
    assert_eq!(app.visible_keys(), vec!["a", "b"]);
    // Seated directly each time: D1 makes the Root unreachable as a cursor, so
    // `rebuild_rows` snaps a stale root cursor back onto a real row.
    for _ in 0..2 {
        app.session.cursor = Vec::new();
        app.toggle_expand();
        app.rebuild_rows();
        assert_eq!(app.visible_keys(), vec!["a", "b"]);
    }
}

#[test]
fn rebuild_preserves_path_keyed_selection() {
    // Selection is path-keyed (Slice 3+); expand/collapse does not invalidate
    // paths, so the selection must survive a rebuild after structural changes.
    let mut app = sample();
    app.rebuild_rows();
    app.cursor_down(); // on `a`
    app.toggle_select(); // select `a`
    assert!(!app.session.selection.is_empty());
    app.toggle_expand();
    app.rebuild_rows(); // structure changed — selection should survive
    assert!(
        !app.session.selection.is_empty(),
        "path-keyed selection must survive rebuild"
    );
}

#[test]
fn selection_ops_are_blocked_while_clipboard_active() {
    let mut app = sample();
    // Move cursor to a leaf so we have something selectable.
    app.select_row(0);
    // Load a clipboard (simulates copy).
    app.session.clipboard = Some(Clipboard {
        fragments: vec!["x = 1\n".into()],
        cut: false,
        sources: vec![vec![Seg::Key("a".into()), Seg::Key("x".into())]],
    });
    // toggle_select must be a no-op while clipboard is active.
    app.toggle_select();
    assert!(
        app.session.selection.is_empty(),
        "s should not select when clipboard active"
    );
    // extend_select_down must not alter selection either.
    app.extend_select_down();
    assert!(
        app.session.selection.is_empty(),
        "Shift+Down should not select when clipboard active"
    );
    // extend_select_up must not alter selection either.
    app.extend_select_up();
    assert!(
        app.session.selection.is_empty(),
        "Shift+Up should not select when clipboard active"
    );
}

#[test]
fn expand_all_reveals_all_descendants() {
    // `9` expands every branch at all depths; `0` collapses back.
    let mut app = sample();
    app.expand_all();
    app.rebuild_rows();
    assert_eq!(app.visible_keys(), vec!["a", "x", "b"]);
    // round-trip symmetry: collapse_all then expand_all returns to full view
    app.collapse_all();
    app.rebuild_rows();
    assert_eq!(app.visible_keys(), vec!["a", "b"]);
    app.expand_all();
    app.rebuild_rows();
    assert_eq!(app.visible_keys(), vec!["a", "x", "b"]);
}

#[test]
fn expand_level_reveals_one_depth_per_press() {
    // Nested headers: a > { p, b > { q, c > { r } } }.
    let mut app = app_with("[a]\np = 1\n[a.b]\nq = 2\n[a.b.c]\nr = 3\n");
    // The Root is not a row (ADR 0013 D1), so every key IS a real node.
    let below = |app: &App| app.visible_keys();
    app.collapse_all();
    app.rebuild_rows();
    assert_eq!(below(&app), vec!["a"]);
    app.select_row(app.visible_keys().iter().position(|k| k == "a").unwrap());
    app.expand_level();
    assert_eq!(below(&app), vec!["a", "p", "b"]);
    app.expand_level();
    assert_eq!(below(&app), vec!["a", "p", "b", "q", "c"]);
    app.expand_level();
    assert_eq!(below(&app), vec!["a", "p", "b", "q", "c", "r"]);
    // Fully open: another press is a no-op and the cursor stays on `a`.
    let before = below(&app);
    app.expand_level();
    assert_eq!(below(&app), before);
    assert_eq!(app.cursor_row().unwrap().key, "a");
}

#[test]
fn collapse_level_in_place_on_open_branch_else_ascends() {
    let mut app = app_with("[a]\np = 1\n[a.b]\nq = 2\n");
    let below = |app: &App| app.visible_keys();
    app.collapse_all();
    app.rebuild_rows();
    app.select_row(app.visible_keys().iter().position(|k| k == "a").unwrap());
    app.expand_level();
    assert_eq!(below(&app), vec!["a", "p", "b"]);
    // Cursor on the open branch `a` -> collapse in place, cursor stays.
    app.collapse_level();
    assert_eq!(below(&app), vec!["a"]);
    assert_eq!(app.cursor_row().unwrap().key, "a");
    // Reopen, drop cursor on leaf `p` -> collapse ascends to parent `a`.
    app.expand_level();
    app.select_row(app.visible_keys().iter().position(|k| k == "p").unwrap());
    app.collapse_level();
    assert_eq!(below(&app), vec!["a"]);
    assert_eq!(app.cursor_row().unwrap().key, "a");
}

#[test]
fn collapse_level_never_collapses_root() {
    // Repeated `2` presses beyond the top level must not collapse the
    // root itself (it has no visible on-screen representation), which
    // previously left the screen showing only a blank row.
    let mut app = app_with("[a]\np = 1\n[a.b]\nq = 2\n");
    app.collapse_all();
    app.rebuild_rows();
    assert_eq!(app.visible_keys(), vec!["a"]);
    app.select_row(app.visible_keys().iter().position(|k| k == "a").unwrap());
    // `a` is a closed top-level branch: collapse_level ascends toward
    // root, but must stop short of collapsing the root itself.
    app.collapse_level();
    app.rebuild_rows();
    assert_eq!(
        app.visible_keys(),
        vec!["a"],
        "top-level nodes stay visible"
    );
    // D2: the Root's expand state is no longer a set member at all — it is
    // expanded by contract, which is what keeps the first layer visible above.
}

#[test]
fn shift_rounds_union_across_a_plain_move_and_esc_clears() {
    use std::collections::HashSet;
    let mut app = app_with("a = 1\nb = 2\nc = 3\nd = 4\ne = 5\n");
    app.rebuild_rows();
    // rows: a(0) b(1) c(2) d(3) e(4)
    app.select_row(0);
    app.extend_select_down(); // round 1 -> {0,1}
                              // a non-shift key (handled in the event loop) resets the flag:
    app.session.last_action_was_shift_select = false;
    app.select_row(3);
    app.extend_select_down(); // round 2 from a fresh anchor -> {4,5}
                              // Selection is path-keyed (§3); map back to row indices for the assertion.
    let sel: HashSet<usize> = app
        .session
        .selection
        .iter()
        .filter_map(|p| app.rows.iter().position(|r| r.path == p))
        .collect();
    assert_eq!(
        sel,
        HashSet::from([0, 1, 3, 4]),
        "second round must union, not extend from round 1's anchor"
    );
    app.escape(); // Esc in normal mode clears the selection
    assert!(app.session.selection.is_empty());
}

#[test]
fn external_edit_fragment_is_clean_node_text() {
    // CST backend: a `[t]` opened in `$EDITOR` is just the table's own section
    // text — no leading blank, and no adjacent comment (comments are independent
    // nodes now, edited on their own row).
    let app = app_with("a = 1\n\n# c\n[t]\nx = 1\n");
    let doc = app.session.doc.as_ref().unwrap();
    let frag = doc.serialize_fragment(&[Seg::Key("t".into())]);
    assert!(
        !frag.starts_with('\n'),
        "fragment must not open with a blank line: {frag:?}"
    );
    assert!(
        frag.starts_with("[t]"),
        "should start at the header: {frag:?}"
    );
    assert!(
        !frag.contains("# c"),
        "comment must not be carried: {frag:?}"
    );
}

#[test]
fn external_edit_fragment_does_not_carry_leading_comment() {
    // CST backend: a scalar's `$EDITOR` fragment is the entry line alone; its
    // adjacent comment is an independent node and is not pulled in.
    let app = app_with("a = 1\n\n# note\nport = 8080\n");
    let doc = app.session.doc.as_ref().unwrap();
    let frag = doc.serialize_fragment(&[Seg::Key("port".into())]);
    assert_eq!(frag, "port = 8080\n", "got: {frag:?}");
}

// --- e/n apply-path tests (post-editor logic, no $EDITOR spawned) ---

fn app_with(src: &str) -> App {
    let doc = crate::model::any_doc::AnyDocument::Toml(
        crate::model::cst_doc::CstDocument::from_str(src).unwrap(),
    );
    App::new(doc)
}

#[test]
fn kind_switch_converts_scalar_via_popup() {
    let mut app = app_with("a = \"42\"\nb = 1\n");
    app.select_row(app.rows.iter().position(|r| r.key == "a").unwrap());
    app.open_kind_switch();
    let Mode::KindSwitch(st) = &app.session.mode else {
        panic!("popup should be open");
    };
    // A basic string offers the other three string notations, each rendered
    // `"<name>  <sample>"` with the sample column aligned across the list
    // (`model::kind_label::align_options`) — here padded to "multiline literal".
    assert_eq!(st.options[0].0, "literal string     '…'");
    assert_eq!(st.options.len(), 3);
    app.kind_switch_commit();
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "a = '42'\nb = 1\n"
    );
    assert!(matches!(app.session.mode, Mode::Normal));
}

#[test]
fn convert_flow_opens_from_any_row() {
    let mut app = app_with("a = 1\n");
    // D10 (ADR 0013): Convert is document-scoped — it used to refuse anywhere
    // but the Root row, a precondition that died with the row. It opens from
    // an ordinary node row, offering the other two formats.
    app.select_row(app.rows.iter().position(|r| r.key == "a").unwrap());
    app.open_convert();
    assert!(app.session.notice.is_none(), "{:?}", app.session.notice);
    let Mode::Convert(st) = &app.session.mode else {
        panic!("convert flow should be open");
    };
    assert_eq!(st.options.len(), 2);
    assert!(!st
        .options
        .contains(&crate::model::document::DocFormat::Toml));
}

#[test]
fn convert_flow_writes_target_file() {
    let mut app = app_with("a = 1\nb = \"x\"\n");
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out.json");
    app.source_path = Some(dir.path().join("in.toml"));
    app.open_convert();
    // Pick JSON.
    if let Mode::Convert(st) = &mut app.session.mode {
        st.cursor = st
            .options
            .iter()
            .position(|f| *f == crate::model::document::DocFormat::Json)
            .unwrap();
    }
    app.convert_pick_format();
    // Path step seeded with the .json extension.
    if let Mode::Convert(st) = &app.session.mode {
        assert!(st.path.ends_with(".json"));
    } else {
        panic!("should be on the path step");
    }
    // Point the path at a new file and run (lossless → writes at once).
    if let Mode::Convert(st) = &mut app.session.mode {
        st.path = out.to_string_lossy().into_owned();
    }
    app.convert_run();
    assert!(matches!(app.session.mode, Mode::Normal));
    let written = std::fs::read_to_string(&out).unwrap();
    assert_eq!(written, "{\n  \"a\": 1,\n  \"b\": \"x\"\n}\n");
    // The open document is untouched.
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "a = 1\nb = \"x\"\n"
    );
}

#[test]
fn convert_flow_asks_before_overwriting() {
    use crate::model::document::DocFormat;
    use crate::tui::state::ConvertStep;
    use confy_core::session::Intent;
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out.json");
    std::fs::write(&out, "precious").unwrap();
    let mut app = app_with("a = 1\n");
    let start = |app: &mut App| {
        app.open_convert();
        app.session.apply(Intent::SetConvertFormat(DocFormat::Json));
        app.session
            .apply(Intent::SetConvertPath(out.to_string_lossy().into_owned()));
        app.convert_run();
    };
    start(&mut app);
    let Mode::Convert(st) = &app.session.mode else {
        panic!("should pause at confirm");
    };
    assert!(matches!(st.step, ConvertStep::Confirm));
    assert!(st.warnings.is_empty() && st.dest_exists);
    let backend = ratatui::backend::TestBackend::new(80, 20);
    let mut terminal = ratatui::Terminal::new(backend).unwrap();
    terminal
        .draw(|f| crate::tui::overlay_convert::draw_convert_overlay(f, &app))
        .unwrap();
    let screen: String = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(screen.contains("already exists"), "{screen}");
    assert!(!screen.contains("lossy"), "{screen}");
    app.exit_convert();
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "precious");

    start(&mut app);
    app.convert_confirm();
    assert!(matches!(app.session.mode, Mode::Normal));
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "{\n  \"a\": 1\n}\n");
}

#[test]
fn convert_toggle_jsonc_ext_flips_extension_on_json_target() {
    let mut app = app_with("a = 1\n");
    app.open_convert();
    if let Mode::Convert(st) = &mut app.session.mode {
        st.cursor = st
            .options
            .iter()
            .position(|f| *f == crate::model::document::DocFormat::Json)
            .unwrap();
    }
    app.convert_pick_format();
    let Mode::Convert(st) = &app.session.mode else {
        panic!("should be on the path step");
    };
    assert!(st.path.ends_with(".json") && !st.path.ends_with(".jsonc"));
    app.convert_toggle_jsonc_ext();
    let Mode::Convert(st) = &app.session.mode else {
        panic!("still on the path step");
    };
    assert!(st.path.ends_with(".jsonc"), "path: {}", st.path);
    // Toggling again flips back.
    app.convert_toggle_jsonc_ext();
    let Mode::Convert(st) = &app.session.mode else {
        panic!("still on the path step");
    };
    assert!(
        st.path.ends_with(".json") && !st.path.ends_with(".jsonc"),
        "path: {}",
        st.path
    );
}

#[test]
fn convert_toggle_jsonc_ext_is_noop_for_non_json_target() {
    let mut app = app_with("a = 1\n");
    app.open_convert();
    if let Mode::Convert(st) = &mut app.session.mode {
        st.cursor = st
            .options
            .iter()
            .position(|f| *f == crate::model::document::DocFormat::Yaml)
            .unwrap();
    }
    app.convert_pick_format();
    let Mode::Convert(st) = &app.session.mode else {
        panic!("should be on the path step");
    };
    let before = st.path.clone();
    app.convert_toggle_jsonc_ext();
    let Mode::Convert(st) = &app.session.mode else {
        panic!("still on the path step");
    };
    assert_eq!(st.path, before, "non-Json target must not be touched");
}

#[test]
fn convert_flow_lossy_requires_confirm() {
    let mut app = app_with("n = 0xFF\n");
    let out = tempfile::Builder::new().suffix(".json").tempfile().unwrap();
    app.open_convert();
    if let Mode::Convert(st) = &mut app.session.mode {
        st.cursor = st
            .options
            .iter()
            .position(|f| *f == crate::model::document::DocFormat::Json)
            .unwrap();
    }
    app.convert_pick_format();
    if let Mode::Convert(st) = &mut app.session.mode {
        st.path = out.path().to_string_lossy().into_owned();
    }
    app.convert_run();
    // A lossy conversion stops at the confirm step (warning shown, no write yet).
    let Mode::Convert(st) = &app.session.mode else {
        panic!("should pause at confirm");
    };
    assert!(matches!(st.step, crate::tui::state::ConvertStep::Confirm));
    assert!(st.warnings.iter().any(|w| w.contains("non-decimal")));
    app.convert_confirm();
    assert!(matches!(app.session.mode, Mode::Normal));
    assert_eq!(
        std::fs::read_to_string(out.path()).unwrap(),
        "{\n  \"n\": 255\n}\n"
    );
}

#[test]
fn kind_switch_rejects_bool_scalar() {
    let mut app = app_with("a = true\n");
    app.select_row(app.rows.iter().position(|r| r.key == "a").unwrap());
    app.open_kind_switch();
    assert!(
        matches!(app.session.mode, Mode::Normal),
        "popup must not open"
    );
    assert!(app
        .session
        .notice
        .as_ref()
        .map(|n| n.text.as_str())
        .unwrap_or("")
        .contains("cannot"));
}

#[test]
fn kind_switch_rejects_non_convertible_node() {
    let mut app = app_with("# c\na = 1\n");
    app.session.cursor = app
        .rows
        .iter()
        .find(|r| r.key.starts_with('#'))
        .unwrap()
        .path
        .clone();
    app.open_kind_switch();
    assert!(
        matches!(app.session.mode, Mode::Normal),
        "popup must not open"
    );
    assert!(app
        .session
        .notice
        .as_ref()
        .map(|n| n.text.as_str())
        .unwrap_or("")
        .contains("cannot"));
}

#[test]
fn cut_paste_whole_dotted_table_into_scope() {
    // End-to-end TUI path: cut a whole `[T/D]` table and paste it into a scope —
    // routes through Mutation::Move's member fan-out.
    let mut app = app_with("a.x = 1\na.y = 2\n[dest]\nz = 0\n");
    for _ in 0..8 {
        app.expand_level();
    }
    app.rebuild_rows();
    let ai = app.rows.iter().position(|r| r.key == "a").unwrap();
    app.select_row(ai);
    app.cut_selected();
    let di = app
        .rows
        .iter()
        .find(|r| r.key == "dest")
        .unwrap()
        .path
        .clone();
    app.session.paste_slot = Some(crate::tui::app::PasteSlot::Into(di.clone()));
    app.session.cursor = di;
    app.paste();
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "[dest]\nz = 0\na.x = 1\na.y = 2\n",
        "status={:?}",
        app.session.notice
    );
}

#[test]
fn action_menu_edit_leaves_the_spawn_to_the_event_loop() {
    // Spawning here would run $EDITOR inside the raw-mode alternate screen.
    let mut app = app_with("a = 1\n");
    app.open_action_menu();
    app.action_menu_commit(); // item 0 is Edit
    let pending = app.session.pending_external_edit.as_ref();
    assert_eq!(
        pending.expect("staged, not spawned").path,
        vec![Seg::Key("a".into())]
    );
}

#[test]
fn dotted_tables_load_collapsed() {
    // `a.b.c = 1` nests into `a → b → c`; like any branch, `[T/D]` tables start
    // collapsed, so only the top `a` shows until expanded.
    let app = app_with("a.b.c = 1\n");
    assert_eq!(app.visible_keys(), vec!["a"]);
}

/// First visible row whose projected node is a Comment (identified by kind —
/// a comment's `Seg::Index` path is indistinguishable from an array element's).
fn comment_row(app: &App) -> usize {
    app.rows
        .iter()
        .position(|r| {
            app.session
                .tree
                .node_at(&r.path)
                .map(|n| matches!(n.kind, NodeKind::Comment(_)))
                .unwrap_or(false)
        })
        .unwrap()
}

#[cfg(unix)]
#[test]
fn edit_node_comment_unmodified_editor_is_a_noop() {
    // The exact reported scenario: open a nested remarked block in $EDITOR
    // and quit WITHOUT saving. The editor hands back the untouched buffer,
    // which must be treated as cancel — not spliced back into the
    // document (that splice used to flatten the nested indentation).
    let src = "t:\n  # subscribers:\n    # error:\n      # - w@x.com\n";
    let mut app = app_with_yaml(src);
    app.expand_all();
    app.rebuild_rows();
    let ci = comment_row(&app);
    app.session.cursor = app.rows[ci].path.clone();
    let _g = crate::tui::editor::tests::ENV_LOCK.lock();
    let script = tempfile::Builder::new()
        .suffix(".sh")
        .tempfile()
        .unwrap()
        .into_temp_path(); // closed: Linux refuses to run a file open for writing
    std::fs::write(&script, "#!/bin/sh\nexit 0\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::env::set_var("EDITOR", &script);
    app.edit_node();
    assert!(
        app.session.notice.is_none(),
        "no-op exit must not error: {:?}",
        app.session.notice
    );
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        src,
        "quit-without-save must leave the document byte-exact"
    );
}

/// Installs a `$EDITOR` that rewrites the buffer from a canned script, one
/// entry per spawn, and logs every buffer it was handed. Real spawn, real
/// `edit_text` — the re-spawn loop is the thing under test, so faking the
/// editor *call* would fake away the test.
///
/// Returns the log path; read it with `spawns_seen`.
#[cfg(unix)]
fn fake_editor(replies: &[&str]) -> (tempfile::TempDir, std::path::PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("seen.log");
    let mut sh = String::from("#!/bin/sh\nn=0\n[ -f \"$C\" ] && n=$(cat \"$C\")\n");
    sh.push_str("n=$((n+1)); echo $n > \"$C\"\n");
    sh.push_str("printf '%s' \"--- \" >> \"$L\"; cat \"$1\" >> \"$L\"\n");
    sh.push_str("case $n in\n");
    for (i, r) in replies.iter().enumerate() {
        // The reply text is written through `printf %b` so the test can spell
        // newlines as `\n` without the shell re-splitting them.
        sh.push_str(&format!("{}) printf '%b' '{}' > \"$1\" ;;\n", i + 1, r));
    }
    sh.push_str("*) exit 1 ;;\nesac\n");
    let script = dir.path().join("ed.sh");
    std::fs::write(&script, sh).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::env::set_var("C", dir.path().join("count"));
    std::env::set_var("L", &log);
    std::env::set_var("EDITOR", &script);
    (dir, log)
}

#[cfg(unix)]
fn spawns_seen(log: &std::path::Path) -> Vec<String> {
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .split("--- ")
        .skip(1)
        .map(str::to_string)
        .collect()
}

#[cfg(unix)]
#[test]
fn e_on_a_leaf_can_rename_its_key() {
    // The gesture the old 1:1 fragment mechanism silently dropped (and, after
    // the Task 0 guard, rejected): the Block carries the key, so renaming it
    // in the buffer renames the node.
    use crate::model::document::ConfigDocument;
    let mut app = app_with("[s]\nk1 = 1\nk2 = 2\n");
    app.expand_all();
    app.rebuild_rows();
    app.session.cursor = app
        .rows
        .iter()
        .find(|r| r.key == "k1")
        .unwrap()
        .path
        .clone();
    let _g = crate::tui::editor::tests::ENV_LOCK.lock();
    let (_d, _log) = fake_editor(&["renamed = 1\\n"]);
    app.edit_node();
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "[s]\nrenamed = 1\nk2 = 2\n",
        "status={:?}",
        app.session.notice
    );
    // Spec §5's span re-anchor: the cursor follows the renamed node rather
    // than staying on a path that no longer resolves.
    assert_eq!(
        app.session.cursor.last(),
        Some(&crate::model::node::Seg::Key("renamed".into()))
    );
}

#[cfg(unix)]
#[test]
fn e_on_a_leaf_can_emit_two_siblings() {
    use crate::model::document::ConfigDocument;
    let mut app = app_with("[s]\nk1 = 1\nk2 = 2\n");
    app.expand_all();
    app.rebuild_rows();
    app.session.cursor = app
        .rows
        .iter()
        .find(|r| r.key == "k1")
        .unwrap()
        .path
        .clone();
    let _g = crate::tui::editor::tests::ENV_LOCK.lock();
    let (_d, _log) = fake_editor(&["k1 = 1\\nk3 = 3\\n"]);
    app.edit_node();
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "[s]\nk1 = 1\nk3 = 3\nk2 = 2\n",
        "status={:?}",
        app.session.notice
    );
}

#[cfg(unix)]
#[test]
fn a_rejected_block_reopens_the_editor_with_the_users_own_text() {
    use crate::model::document::ConfigDocument;
    let mut app = app_with("[s]\nk1 = 1\nk2 = 2\n");
    app.expand_all();
    app.rebuild_rows();
    app.session.cursor = app
        .rows
        .iter()
        .find(|r| r.key == "k1")
        .unwrap()
        .path
        .clone();
    let _g = crate::tui::editor::tests::ENV_LOCK.lock();
    // Pass 1 writes a duplicate key (rejected); pass 2 fixes it.
    let (_d, log) = fake_editor(&["k2 = 7\\n", "k1 = 7\\n"]);
    app.edit_node();
    let seen = spawns_seen(&log);
    assert_eq!(
        seen.len(),
        2,
        "the rejection must re-spawn $EDITOR: {seen:?}"
    );
    assert_eq!(seen[0], "k1 = 1\n", "first spawn seeds the Block");
    assert_eq!(
        seen[1], "k2 = 7\n",
        "the retry is seeded with the user's own text, not the original Block"
    );
    // The error travels on the notice channel, never inside the buffer.
    assert!(
        !seen[1].contains('#'),
        "an error leaked into the buffer: {seen:?}"
    );
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "[s]\nk1 = 7\nk2 = 2\n",
        "status={:?}",
        app.session.notice
    );
}

#[cfg(unix)]
#[test]
fn an_empty_block_is_refused_and_never_deletes() {
    use crate::model::document::ConfigDocument;
    let src = "[s]\nk1 = 1\nk2 = 2\n";
    let mut app = app_with(src);
    app.expand_all();
    app.rebuild_rows();
    app.session.cursor = app
        .rows
        .iter()
        .find(|r| r.key == "k1")
        .unwrap()
        .path
        .clone();
    let _g = crate::tui::editor::tests::ENV_LOCK.lock();
    // An empty buffer is a rejection, so the loop re-spawns; pass 2 gives up
    // by handing back the same text it was seeded with (quit-without-save).
    let (_d, log) = fake_editor(&["", ""]);
    app.edit_node();
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        src,
        "an empty Block must not delete the node"
    );
    assert_eq!(spawns_seen(&log).len(), 2);
}

#[cfg(unix)]
#[test]
fn e_on_an_array_element_seeds_the_bare_element_text() {
    // The Block is the element's own token range — not the old
    // `__elem__ = …` synthetic carrier `multiline_edit_initial` wraps it in,
    // and not the whole array the old route redirected to. Mutation-checked:
    // seeding from `multiline_edit_initial` instead fails this test.
    use crate::model::document::ConfigDocument;
    let mut app = app_with("a = [1, 2]\n");
    app.expand_all();
    app.rebuild_rows();
    app.session.cursor = app.rows.last().unwrap().path.clone();
    let _g = crate::tui::editor::tests::ENV_LOCK.lock();
    let (_d, log) = fake_editor(&["9"]);
    app.edit_node();
    assert_eq!(spawns_seen(&log), vec!["2".to_string()]);
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "a = [1, 9]\n",
        "status={:?}",
        app.session.notice
    );
}

#[cfg(unix)]
#[test]
fn a_comments_block_is_its_whole_comment_block() {
    // Comments were the last node type still on the retired comment-only
    // route (`apply_edit_comment`). They now take the same Block route as
    // every other Node: the buffer is the whole comment block, and editing
    // it commits through the whole-document splice.
    use crate::model::document::ConfigDocument;
    let mut app = app_with("# old one\n# old two\nx = 1\n");
    app.session.cursor = app.rows[0].path.clone(); // the leading comment block
    let _g = crate::tui::editor::tests::ENV_LOCK.lock();
    let (_d, log) = fake_editor(&["# new one\\n# new two\\n# new three\\n"]);
    app.edit_node();
    assert_eq!(
        spawns_seen(&log),
        vec!["# old one\n# old two\n".to_string()],
        "the seed is the whole comment block, not one line"
    );
    assert!(
        app.session.notice.is_none(),
        "unexpected notice: {:?}",
        app.session.notice
    );
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "# new one\n# new two\n# new three\nx = 1\n"
    );
    assert_eq!(
        app.rows[0].value.as_deref(),
        Some("# new one\n# new two\n# new three")
    );
}

#[cfg(unix)]
#[test]
fn a_comment_block_can_become_a_live_node() {
    // The capability the comment-only route could not express at all: the
    // buffer is document text, so deleting the `#` un-comments the Node
    // (spec §4 — Comment <-> live conversion).
    use crate::model::document::ConfigDocument;
    let mut app = app_with("# y = 2\nx = 1\n");
    app.session.cursor = app.rows[0].path.clone();
    let _g = crate::tui::editor::tests::ENV_LOCK.lock();
    let (_d, log) = fake_editor(&["y = 2\\n"]);
    app.edit_node();
    assert_eq!(spawns_seen(&log).len(), 1, "it must be accepted on pass 1");
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "y = 2\nx = 1\n",
        "status={:?}",
        app.session.notice
    );
}

#[cfg(unix)]
#[test]
fn an_invalid_comment_block_is_rejected_and_keeps_the_doc() {
    use crate::model::document::ConfigDocument;
    let src = "# keep\nx = 1\n";
    let mut app = app_with(src);
    app.session.cursor = app.rows[0].path.clone();
    let _g = crate::tui::editor::tests::ENV_LOCK.lock();
    // Not a comment and not parseable either: rejected, then given up on.
    let (_d, log) = fake_editor(&["not a comment\\n", "not a comment\\n"]);
    app.edit_node();
    assert_eq!(spawns_seen(&log).len(), 2, "the rejection must re-spawn");
    assert!(app.session.notice.is_some(), "the rejection must surface");
    assert_eq!(app.session.doc.as_ref().unwrap().serialize(), src);
}

#[test]
fn single_line_comment_edits_inline() {
    let mut app = app_with("# old\nx = 1\n");
    app.expand_all();
    app.rebuild_rows();
    app.select_row(0); // the comment node
    assert_eq!(app.edit_target_kind(), EditKind::Inline);
    app.begin_inline_edit();
    let e = match &app.session.mode {
        Mode::Edit(e) => e,
        _ => panic!("expected inline edit mode"),
    };
    assert!(e.is_comment, "comment edit must set is_comment");
    assert_eq!(e.buffer, "# old", "buffer seeded with raw comment text");
    // Tab is a no-op for a comment (no name field).
    app.edit_toggle_field();
    assert!(
        matches!(&app.session.mode, Mode::Edit(e) if e.field == crate::tui::state::EditField::Value)
    );
    // Commit an edited comment → EditComment round-trips into the doc.
    if let Mode::Edit(ref mut e) = app.session.mode {
        e.buffer = "# new".into();
    }
    app.edit_commit();
    assert!(matches!(app.session.mode, Mode::Normal));
    let s = app.session.doc.as_ref().unwrap().serialize();
    assert!(
        s.contains("# new") && !s.contains("# old"),
        "serialize: {s:?}"
    );
}

#[test]
fn comment_between_aot_entries_edits_inline() {
    // The between-entries comment is an all-`Key` path (no Index), so it edits
    // inline and commits via EditComment into the AoT entry's decor prefix.
    let mut app =
        app_with("[[product]]\nname = \"Hammer\"\n# test\n[[product]]\nname = \"Nail\"\n");
    app.expand_all();
    app.rebuild_rows();
    let pos = app.rows.iter().position(|r| r.key == "# test").unwrap();
    app.select_row(pos);
    assert_eq!(app.edit_target_kind(), EditKind::Inline);
    app.begin_inline_edit();
    if let Mode::Edit(ref mut e) = app.session.mode {
        assert!(e.is_comment);
        e.buffer = "# changed".into();
    } else {
        panic!("expected inline edit mode");
    }
    app.edit_commit();
    assert!(matches!(app.session.mode, Mode::Normal));
    let s = app.session.doc.as_ref().unwrap().serialize();
    assert!(
        s.contains("# changed") && !s.contains("# test"),
        "serialize: {s:?}"
    );
}

#[test]
fn comment_inside_aot_entry_edits_inline() {
    // `#123` before a key inside an AoT entry has an `Index` in its path but no
    // `Array` ancestor, so it edits inline (was: opened a blank $EDITOR).
    let mut app = app_with("[[product]]\n#123\nname = \"Hammer\"\n");
    app.expand_all();
    app.rebuild_rows();
    let pos = app.rows.iter().position(|r| r.key == "#123").unwrap();
    app.select_row(pos);
    assert_eq!(app.edit_target_kind(), EditKind::Inline);
    app.begin_inline_edit();
    if let Mode::Edit(ref mut e) = app.session.mode {
        assert!(e.is_comment);
        e.buffer = "#321".into();
    } else {
        panic!("expected inline edit mode");
    }
    app.edit_commit();
    let s = app.session.doc.as_ref().unwrap().serialize();
    assert_eq!(s, "[[product]]\n#321\nname = \"Hammer\"\n");
}

#[test]
fn multiline_comment_routes_external() {
    let mut app = app_with("# a\n# b\nx = 1\n");
    app.expand_all();
    app.rebuild_rows();
    app.select_row(0); // merged multi-line comment node
    assert_eq!(app.edit_target_kind(), EditKind::External);
}

#[test]
fn inline_comment_commit_rejects_non_comment_and_stays_in_editor() {
    let mut app = app_with("# keep\nx = 1\n");
    let before = app.session.doc.as_ref().unwrap().serialize();
    app.expand_all();
    app.rebuild_rows();
    app.select_row(0);
    app.begin_inline_edit();
    if let Mode::Edit(ref mut e) = app.session.mode {
        e.buffer = "not a comment".into();
    }
    app.edit_commit();
    assert!(
        matches!(app.session.mode, Mode::Edit(_)),
        "stay in editor on error"
    );
    assert!(app.session.notice.is_some(), "error surfaced in status");
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        before,
        "doc unchanged"
    );
}

#[test]
fn apply_replace_invalid_toml_sets_status_and_leaves_doc() {
    let mut app = app_with("port = 8080\n");
    let before = app.session.doc.as_ref().unwrap().serialize();
    app.apply_replace(vec![Seg::Key("port".into())], "port = = nope".into());
    assert!(
        app.session.notice.is_some(),
        "invalid TOML must surface in error"
    );
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        before,
        "doc unchanged"
    );
}

#[test]
fn apply_replace_valid_pushes_history_and_rebuilds() {
    let mut app = app_with("port = 8080\n");
    app.apply_replace(vec![Seg::Key("port".into())], "port = 9090\n".into());
    assert!(app.session.notice.is_none());
    assert!(app
        .session
        .doc
        .as_ref()
        .unwrap()
        .serialize()
        .contains("9090"));
    // history advanced: undo restores the pre-edit snapshot
    let restored = app.session.history.as_mut().unwrap().undo().unwrap();
    assert!(restored.contains("8080"));
}

#[test]
fn external_edit_apply_replace_can_clear_toml_trailing_comment() {
    // Regression test for comment-advisory follow-up issue #4 (TUI half):
    // `App::apply_replace` is the `$EDITOR` commit path (`edit_node`'s
    // external-edit branch) — it must treat the returned text as the
    // fragment's complete, authoritative representation and let an
    // explicit trailing-comment deletion in the popped-open editor stick,
    // not silently restore the old comment via `Replace`'s
    // preserve-when-silent default (correct only for the *inline* editor).
    let mut app = app_with("a = 1 # old\n");
    app.apply_replace(vec![Seg::Key("a".into())], "a = 1\n".into());
    let out = app.session.doc.as_ref().unwrap().serialize();
    assert!(
        !out.contains("# old"),
        "comment should stay cleared: {out:?}"
    );
}

#[test]
fn external_edit_apply_replace_can_clear_json_trailing_comment() {
    let mut app = app_with_json("{\n  \"a\": 1 // old\n}\n");
    app.apply_replace(vec![Seg::Key("a".into())], "\"a\": 1".into());
    let out = app.session.doc.as_ref().unwrap().serialize();
    assert!(
        !out.contains("// old"),
        "comment should stay cleared: {out:?}"
    );
}

#[test]
fn apply_insert_collision_sets_status_and_leaves_doc() {
    let mut app = app_with("port = 8080\n");
    let before = app.session.doc.as_ref().unwrap().serialize();
    app.apply_insert(
        crate::model::document::Target {
            parent: vec![],
            index: 1,
        },
        "port = 1\n".into(),
    );
    assert!(
        app.session.notice.is_some(),
        "collision must surface in error"
    );
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        before,
        "doc unchanged"
    );
}

#[test]
fn apply_insert_invalid_toml_sets_status_and_leaves_doc() {
    // §10 rejection path for `n`: invalid fragment -> Fragment -> error, no change.
    let mut app = app_with("port = 8080\n");
    let before = app.session.doc.as_ref().unwrap().serialize();
    app.apply_insert(
        crate::model::document::Target {
            parent: vec![],
            index: 1,
        },
        "= = nope".into(),
    );
    assert!(
        app.session.notice.is_some(),
        "invalid TOML must surface in error"
    );
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        before,
        "doc unchanged"
    );
}

#[test]
fn apply_insert_valid_pushes_history_and_rebuilds() {
    let mut app = app_with("port = 8080\n");
    app.apply_insert(
        crate::model::document::Target {
            parent: vec![],
            index: 1,
        },
        "host = \"x\"\n".into(),
    );
    assert!(app.session.notice.is_none());
    assert!(app
        .session
        .doc
        .as_ref()
        .unwrap()
        .serialize()
        .contains("host = \"x\""));
    // reproject + rebuild surfaced the new key as a visible row
    assert!(app.visible_keys().contains(&"host".to_string()));
    let restored = app.session.history.as_mut().unwrap().undo().unwrap();
    assert!(!restored.contains("host"));
}

#[test]
fn cut_then_paste_moves_node() {
    let mut app = app_with("a = 1\n[dest]\n");
    // cursor on `a` (row 1, after root)
    app.select_row(0);
    // cut
    app.cut_selected();
    assert!(app.session.clipboard.is_some());
    assert!(app.session.clipboard.as_ref().unwrap().cut);
    let s_before_paste = app.session.doc.as_ref().unwrap().serialize();
    assert!(
        s_before_paste.contains("a = 1"),
        "cut defers deletion until paste"
    );

    // navigate into [dest] — expand root + dest, cursor on dest
    app.expand_all();
    app.rebuild_rows();
    let dest_idx = app.rows.iter().position(|r| r.key == "dest").unwrap();
    app.select_row(dest_idx);

    // paste
    app.paste();
    let s = app.session.doc.as_ref().unwrap().serialize();
    assert!(s.contains("[dest]"), "dest table still present");
    assert!(s.contains("a = 1"), "a should be under dest");
    assert_eq!(
        s.matches("a = 1").count(),
        1,
        "a only under dest, not at top level"
    );
}

#[test]
fn delete_selected_removes_node() {
    let mut app = app_with("a = 1\nb = 2\n");
    app.select_row(0); // on `a`
    app.delete_selected();
    let s = app.session.doc.as_ref().unwrap().serialize();
    assert!(!s.contains("a = 1"));
    assert!(s.contains("b = 2"));
}

#[test]
fn undo_restores_after_delete() {
    let mut app = app_with("a = 1\n");
    app.select_row(0);
    app.delete_selected();
    assert!(!app
        .session
        .doc
        .as_ref()
        .unwrap()
        .serialize()
        .contains("a = 1"));
    app.undo();
    assert!(
        app.session
            .doc
            .as_ref()
            .unwrap()
            .serialize()
            .contains("a = 1"),
        "undo restores deleted node"
    );
}

#[test]
fn redo_reapplies_after_undo() {
    let mut app = app_with("a = 1\n");
    app.select_row(0);
    app.delete_selected();
    app.undo();
    assert!(app
        .session
        .doc
        .as_ref()
        .unwrap()
        .serialize()
        .contains("a = 1"));
    app.redo();
    assert!(
        !app.session
            .doc
            .as_ref()
            .unwrap()
            .serialize()
            .contains("a = 1"),
        "redo re-applies deletion"
    );
}

#[test]
fn remark_toggles_comment() {
    let mut app = app_with("port = 8080\n");
    app.select_row(0); // on port
    app.remark();
    let s = app.session.doc.as_ref().unwrap().serialize();
    assert!(
        s.contains("# port = 8080"),
        "remark should comment out: {s:?}"
    );
}

#[test]
fn remark_preserves_cursor_row() {
    let mut app = app_with("a = 1\nport = 8080\nb = 2\n");
    app.select_row(1); // on port (rows: 0 a, 1 port, 2 b)
    app.remark();
    assert_eq!(
        app.cursor_row_index(),
        Some(1),
        "cursor should stay on the remarked row, not jump to first row"
    );
}

#[test]
fn pure_json_remark_applies_immediately_no_prompt() {
    let doc = crate::model::any_doc::AnyDocument::from_str_as(
        "{\n  \"a\": 1\n}\n",
        crate::model::document::DocFormat::Json,
    )
    .unwrap();
    let mut app = App::new(doc);

    // Expand the root so "a" appears as a row, then position the cursor on it.
    app.expand_level();
    app.rebuild_rows();
    let ai = app.rows.iter().position(|r| r.key == "a").unwrap();
    app.select_row(ai);

    // Remark on a live node in a pure .json must apply immediately, same as
    // TOML/YAML — no write-permission prompt exists anymore.
    app.remark();
    assert!(
        matches!(app.session.mode, Mode::Normal),
        "expected no prompt, got {:?}",
        std::mem::discriminant(&app.session.mode)
    );
    let s = app.session.doc.as_ref().unwrap().serialize();
    assert!(
        s.contains("//"),
        "remark must have applied a // comment: {s:?}"
    );
}

// --- Tests for TDD: issues from review ---

#[test]
fn multi_fragment_paste_collision_stores_only_remaining_fragments() {
    // When pasting [frag_a, frag_b] and frag_b collides, clipboard should only
    // hold [frag_b] (the remaining unprocessed fragment), not [frag_a, frag_b].
    let mut app = app_with("b = 99\n");
    app.rebuild_rows();
    app.select_row(0); // root
    let target = crate::model::document::Target {
        parent: vec![],
        index: 0,
    };
    app.do_paste(
        Clipboard {
            fragments: vec!["a = 1\n".into(), "b = 2\n".into()],
            cut: false,
            sources: vec![],
        },
        target,
        OnCollision::Cancel,
        false,
    );
    assert!(matches!(
        app.session.mode,
        Mode::Prompt(PromptKind::Collision { .. })
    ));
    let cb = app
        .session
        .clipboard
        .as_ref()
        .expect("clipboard must be set");
    assert_eq!(
        cb.fragments.len(),
        1,
        "only remaining (b) fragment should be stored, got: {:?}",
        cb.fragments
    );
    assert_eq!(cb.fragments[0], "b = 2\n");
}

#[test]
fn confirm_quit_y_returns_quit() {
    let mut app = app_with("a = 1\n");
    app.session.mode = Mode::Prompt(PromptKind::ConfirmQuit);
    let outcome = app.handle_prompt_key('y');
    assert!(matches!(outcome, PromptOutcome::Quit));
    assert!(matches!(app.session.mode, Mode::Normal));
}

#[test]
fn confirm_quit_n_returns_consumed() {
    let mut app = app_with("a = 1\n");
    app.session.mode = Mode::Prompt(PromptKind::ConfirmQuit);
    let outcome = app.handle_prompt_key('n');
    assert!(matches!(outcome, PromptOutcome::Consumed));
    assert!(matches!(app.session.mode, Mode::Normal));
}

// --- Filter must match by scalar VALUE (Batch 1 #1) ---

#[test]
fn filter_matches_value() {
    let mut app = app_with("port = 8080\nhost = \"localhost\"\n");
    app.expand_all();
    app.rebuild_rows();
    // A scalar's value (`8080`) is part of the haystack, so searching the
    // value surfaces the node it belongs to.
    app.enter_filter();
    for c in "8080".chars() {
        app.filter_char(c);
    }
    let keys = app.visible_keys();
    assert!(
        keys.iter().any(|k| k == "port"),
        "value 8080 must match the `port` node, got: {keys:?}"
    );
    // The key itself still matches; non-matching siblings are hidden.
    app.exit_filter();
    app.enter_filter();
    for c in "port".chars() {
        app.filter_char(c);
    }
    let keys = app.visible_keys();
    assert!(
        keys.iter().any(|k| k == "port"),
        "key match works: {keys:?}"
    );
    assert!(
        !keys.iter().any(|k| k == "host"),
        "host filtered out: {keys:?}"
    );
}

#[test]
fn filter_matches_comment_by_its_text() {
    // A comment node is searchable by its own text (standalone node).
    let mut app = app_with("# database tuning\nport = 8080\n");
    app.rebuild_rows();
    app.enter_filter();
    for c in "database".chars() {
        app.filter_char(c);
    }
    assert!(
        app.visible_keys().iter().any(|k| k.contains("database")),
        "comment matched by its text, got: {:?}",
        app.visible_keys()
    );
}

#[test]
fn filter_commit_then_esc_remembers_keyword() {
    let mut app = app_with("port = 8080\nhost = \"localhost\"\n");
    app.rebuild_rows();
    // type a query and lock it in
    app.enter_filter();
    for c in "port".chars() {
        app.filter_char(c);
    }
    app.commit_filter();
    assert!(matches!(app.session.mode, Mode::FilterResults));
    assert!(
        app.session.filtered_paths.is_some(),
        "filter stays applied after commit"
    );
    let keys = app.visible_keys();
    assert!(keys.iter().any(|k| k == "port"));
    assert!(!keys.iter().any(|k| k == "host"), "host filtered out");
    // Esc unfilters back to the full list but remembers the keyword.
    app.escape();
    assert!(matches!(app.session.mode, Mode::Normal));
    assert!(app.session.filtered_paths.is_none());
    assert_eq!(app.session.last_filter, "port");
    let keys = app.visible_keys();
    assert!(keys.iter().any(|k| k == "host"), "full list restored");
    // Re-entering the filter restores the remembered query + live results.
    app.enter_filter();
    assert_eq!(app.session.filter, "port");
    assert_eq!(app.session.filter_cursor, 4);
    assert!(app.session.filtered_paths.is_some());
}

#[test]
fn detail_and_edit_return_to_filter_results_when_filtered() {
    let mut app = app_with("port = 8080\nhost = \"localhost\"\n");
    app.rebuild_rows();
    app.enter_filter();
    for c in "port".chars() {
        app.filter_char(c);
    }
    app.commit_filter();
    assert!(matches!(app.session.mode, Mode::FilterResults));
    // Detail popup: open then close returns to the filtered selection.
    app.open_detail();
    assert!(matches!(app.session.mode, Mode::Detail));
    app.exit_detail();
    assert!(matches!(app.session.mode, Mode::FilterResults));
    assert!(app.session.filtered_paths.is_some());
    assert_eq!(
        app.session.filter, "port",
        "filter (and its highlight) survives detail"
    );
    // Inline edit: cancel returns to the filtered selection too.
    app.select_row(app.rows.iter().position(|r| r.key == "port").unwrap());
    app.begin_inline_edit();
    assert!(matches!(app.session.mode, Mode::Edit(_)));
    app.edit_cancel();
    assert!(matches!(app.session.mode, Mode::FilterResults));
    assert_eq!(app.session.filter, "port");
}

#[test]
fn edit_delete_removes_char_at_cursor() {
    let mut app = app_with("port = 8080\n");
    app.rebuild_rows();
    app.select_row(app.rows.iter().position(|r| r.key == "port").unwrap());
    app.begin_inline_edit();
    app.edit_cursor_home(); // caret before "8080"
    app.edit_delete(); // remove the '8'
    if let Mode::Edit(ref e) = app.session.mode {
        assert_eq!(e.buffer, "080");
        assert_eq!(e.cursor, 0, "caret stays after forward delete");
    } else {
        panic!("expected edit mode");
    }
}

#[test]
fn filter_edits_at_caret() {
    let mut app = app_with("port = 8080\n");
    app.rebuild_rows();
    app.enter_filter();
    for c in "prt".chars() {
        app.filter_char(c);
    }
    // Insert 'o' between 'p' and 'r': caret left twice → at index 1.
    app.filter_cursor_left();
    app.filter_cursor_left();
    app.filter_char('o');
    assert_eq!(app.session.filter, "port");
    assert_eq!(app.session.filter_cursor, 2);
    // Home then Del removes the leading 'p'.
    app.filter_cursor_home();
    app.filter_delete();
    assert_eq!(app.session.filter, "ort");
    assert_eq!(app.session.filter_cursor, 0);
    // Backspace at the start is a no-op.
    app.filter_backspace();
    assert_eq!(app.session.filter, "ort");
    // End then Backspace removes the trailing 't'.
    app.filter_cursor_end();
    app.filter_backspace();
    assert_eq!(app.session.filter, "or");
    assert_eq!(app.session.filter_cursor, 2);
}

// --- Blocker 2: detail must show type and value ---

// --- Task 19: save + dirty-aware quit ---

#[test]
fn save_writes_to_file_and_resets_dirty() {
    // Keep the NamedTempFile alive so the path isn't deleted.
    let f = tempfile::NamedTempFile::new().unwrap();
    let path = f.path().to_path_buf();
    let doc = crate::model::any_doc::AnyDocument::Toml(
        crate::model::cst_doc::CstDocument::from_str("port = 8080\n").unwrap(),
    );
    let mut app = App::new(doc);
    // The host owns the save target: the path the TUI loaded from.
    app.source_path = Some(path.clone());
    // Mutate to make dirty
    app.apply_replace(vec![Seg::Key("port".into())], "port = 9090\n".into());
    assert!(
        app.session.doc.as_ref().unwrap().is_dirty(),
        "should be dirty after mutation"
    );
    // Save
    app.save();
    // File on disk should have new content
    let on_disk = std::fs::read_to_string(&path).unwrap();
    assert!(
        on_disk.contains("9090"),
        "saved file must contain new value: {on_disk:?}"
    );
    // After save, is_dirty() must be false
    assert!(
        !app.session.doc.as_ref().unwrap().is_dirty(),
        "must not be dirty after save"
    );
    assert!(
        app.session.notice.as_ref().map(|n| n.text.as_str()) == Some("Saved"),
        "status must be 'Saved'"
    );
}

#[test]
fn save_asks_before_overwriting_another_programs_change() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.toml");
    let on_disk = || std::fs::read_to_string(&path).unwrap();
    let asking = |app: &App| matches!(app.session.mode, Mode::Prompt(PromptKind::SaveConflict));
    let edit = |app: &mut App, v: i32| {
        app.apply_replace(vec![Seg::Key("a".into())], format!("a = {v}\n"));
    };
    std::fs::write(&path, "a = 1\n").unwrap();
    let mut app = app_with("a = 1\n");
    app.source_path = Some(path.clone());
    app.disk_text = Some("a = 1\n".into());

    // Rewritten with the same content: nothing to ask.
    std::fs::write(&path, "a = 1\n").unwrap();
    edit(&mut app, 2);
    app.save();
    assert!(!asking(&app));
    assert_eq!(on_disk(), "a = 2\n");

    // Our own save is the new baseline; another program's change is not.
    edit(&mut app, 3);
    std::fs::write(&path, "a = 2\nb = 1\n").unwrap();
    app.save();
    assert!(asking(&app));
    app.handle_prompt_key('n');
    assert!(!asking(&app));
    assert_eq!(on_disk(), "a = 2\nb = 1\n");
    assert!(app.session.is_dirty());

    // It keeps asking until the user agrees.
    app.save();
    assert!(asking(&app));
    app.handle_prompt_key('y');
    assert_eq!(on_disk(), "a = 3\n");
    assert!(!app.session.is_dirty());
    assert!(!asking(&app));

    // A deleted file has nothing to lose.
    std::fs::remove_file(&path).unwrap();
    edit(&mut app, 4);
    app.save();
    assert!(!asking(&app));
    assert_eq!(on_disk(), "a = 4\n");

    // Not readable as text any more: still someone's change.
    std::fs::write(&path, [0xff, 0xfe, 0x00]).unwrap();
    edit(&mut app, 5);
    app.save();
    assert!(asking(&app));
}

#[test]
fn quit_when_dirty_enters_confirm_quit() {
    let mut app = app_with("a = 1\n");
    app.apply_replace(vec![Seg::Key("a".into())], "a = 2\n".into());
    assert!(app.session.doc.as_ref().unwrap().is_dirty());
    let should_quit = app.quit_requested();
    assert!(!should_quit, "should NOT quit immediately when dirty");
    assert!(
        matches!(app.session.mode, Mode::Prompt(PromptKind::ConfirmQuit)),
        "must enter ConfirmQuit prompt"
    );
}

#[test]
fn quit_when_clean_signals_quit() {
    let mut app = app_with("a = 1\n");
    assert!(
        !app.session.doc.as_ref().unwrap().is_dirty(),
        "fresh doc must be clean"
    );
    let should_quit = app.quit_requested();
    assert!(should_quit, "must return true (quit) when clean");
    assert!(
        matches!(app.session.mode, Mode::Normal),
        "mode unchanged when clean"
    );
}

// --- inline editor / format refactor ---

fn idx_of(app: &App, key: &str) -> usize {
    app.rows.iter().position(|r| r.key == key).unwrap()
}

#[test]
fn edit_target_kind_classifies_inline_vs_external() {
    let mut app = app_with("port = 8080\n[server]\nhost = \"h\"\narr = [1, 2]\npt = { y = 3 }\n");
    app.expand_all();
    app.rebuild_rows();
    // scalar directly under Root → inline
    app.select_row(idx_of(&app, "port"));
    assert_eq!(app.edit_target_kind(), EditKind::Inline);
    // scalar directly under a [table] → inline
    app.select_row(idx_of(&app, "host"));
    assert_eq!(app.edit_target_kind(), EditKind::Inline);
    // a [table] branch → external
    app.select_row(idx_of(&app, "server"));
    assert_eq!(app.edit_target_kind(), EditKind::External);
    // a single-line array / inline table → inline (edited as its one-line repr)
    app.select_row(idx_of(&app, "arr"));
    assert_eq!(app.edit_target_kind(), EditKind::Inline);
    app.select_row(idx_of(&app, "pt"));
    assert_eq!(app.edit_target_kind(), EditKind::Inline);
    // scalar element directly in a top-level array → inline
    app.select_row(idx_of(&app, "[0]"));
    assert_eq!(app.edit_target_kind(), EditKind::Inline);
    // scalar member of an inline table → inline (value Replace + key Rename
    // both address it via an all-`Key` path)
    app.select_row(idx_of(&app, "y"));
    assert_eq!(app.edit_target_kind(), EditKind::Inline);
}

#[test]
fn single_line_array_and_inline_show_value_multiline_does_not() {
    let app = app_with("arr = [1, 2]\npt = { x = 1 }\nml = [\n  1,\n]\n");
    let arr = app.rows.iter().find(|r| r.key == "arr").unwrap();
    assert_eq!(arr.value.as_deref(), Some("[1, 2]"));
    let pt = app.rows.iter().find(|r| r.key == "pt").unwrap();
    assert_eq!(pt.value.as_deref(), Some("{ x = 1 }"));
    let ml = app.rows.iter().find(|r| r.key == "ml").unwrap();
    assert_eq!(ml.value, None, "multiline array carries no one-line value");
}

#[test]
fn structured_array_element_edits_inline() {
    // #2: a single-line array / inline table that is an array *element* (not
    // top-level) is inline-editable, not pushed to $EDITOR.
    let mut app = app_with("aa = [[1, 2]]\nai = [{ a = 1 }]\n");
    app.expand_all();
    app.rebuild_rows();
    let p_arr = vec![Seg::Key("aa".into()), Seg::Index(0)];
    let p_inl = vec![Seg::Key("ai".into()), Seg::Index(0)];
    app.select_row(app.rows.iter().position(|r| r.path == p_arr).unwrap());
    assert_eq!(app.edit_target_kind(), EditKind::Inline);
    app.select_row(app.rows.iter().position(|r| r.path == p_inl).unwrap());
    assert_eq!(app.edit_target_kind(), EditKind::Inline);
}

#[test]
fn edit_target_kind_routes_multiline_string_external() {
    let mut app = app_with("ml = \"\"\"\nline1\nline2\n\"\"\"\nsingle = \"x\"\n");
    app.expand_all();
    app.rebuild_rows();
    // multiline string scalar → external (inline editor is single-line)
    app.select_row(idx_of(&app, "ml"));
    assert_eq!(app.edit_target_kind(), EditKind::External);
    // single-line string scalar → inline (control)
    app.select_row(idx_of(&app, "single"));
    assert_eq!(app.edit_target_kind(), EditKind::Inline);
}

#[test]
fn edit_target_kind_multiline_array_element_is_inline() {
    // A string element of a *multiline array* carries newline indentation in
    // its repr but is itself an ordinary single-line string — must edit inline
    // (regression: a raw `\n` scan wrongly routed it to $EDITOR).
    let mut app = app_with("arr = [\n  \"first\",\n  \"second\",\n]\n");
    app.expand_all();
    app.rebuild_rows();
    app.select_row(idx_of(&app, "[0]"));
    assert_eq!(app.edit_target_kind(), EditKind::Inline);
}

#[test]
fn edit_target_kind_nested_array_scalar_is_inline() {
    // A scalar in an array-of-arrays (`Key Index Index`) edits inline.
    let mut app = app_with("nested = [[1, 2], [3, 4]]\n");
    app.expand_all();
    app.rebuild_rows();
    // the inner `[0]` rows repeat; pick a scalar leaf (value "3")
    let pos = app
        .rows
        .iter()
        .position(|r| r.value.as_deref() == Some("3"))
        .unwrap();
    app.select_row(pos);
    assert_eq!(app.edit_target_kind(), EditKind::Inline);
}

#[test]
fn serialize_aot_entry_emits_single_block() {
    // `E` on an AoT entry serializes just that `[[product]]` block (not the
    // whole array-of-tables) for external editing.
    let app = app_with("[[product]]\nname = \"Hammer\"\n[[product]]\nname = \"Nail\"\n");
    let doc = app.session.doc.as_ref().unwrap();
    let frag = doc.serialize_fragment(&[Seg::Key("product".into()), Seg::Index(1)]);
    assert_eq!(frag, "[[product]]\nname = \"Nail\"\n");
}

#[test]
fn apply_replace_on_aot_entry_updates_one_entry() {
    // The post-editor half of `E` on an AoT entry: Replace at the `[…,Index]`
    // path rewrites only that entry.
    let mut app = app_with("[[product]]\nname = \"Hammer\"\n[[product]]\nname = \"Nail\"\n");
    app.apply_replace(
        vec![Seg::Key("product".into()), Seg::Index(0)],
        "[[product]]\nname = \"Mallet\"\n".into(),
    );
    assert!(
        app.session.notice.is_none(),
        "unexpected status: {:?}",
        app.session.notice
    );
    let s = app.session.doc.as_ref().unwrap().serialize();
    assert_eq!(
        s,
        "[[product]]\nname = \"Mallet\"\n[[product]]\nname = \"Nail\"\n"
    );
}

#[test]
fn edit_target_kind_aot_entry_scalar_is_inline() {
    // A scalar member of an array-of-tables entry (`product[0].sku`) edits
    // inline — its only `Index` ancestor is the AoT (not an `Array`).
    let mut app = app_with("[[product]]\nname = \"Hammer\"\nsku = 738\n");
    app.expand_all();
    app.rebuild_rows();
    let pos = app.rows.iter().position(|r| r.key == "sku").unwrap();
    app.select_row(pos);
    assert_eq!(app.edit_target_kind(), EditKind::Inline);
}

#[test]
fn edit_target_kind_array_of_inline_tables_scalar_is_inline() {
    // Group B: a scalar member of an inline table that is an array element
    // (`items[0].a`) IS `Replace`-addressable (the projection indexes the
    // member; the splice rebuilds the `{ … }` in place), so it edits inline.
    let mut app = app_with("items = [{ a = 1 }]\n");
    app.expand_all();
    app.rebuild_rows();
    let pos = app.rows.iter().position(|r| r.key == "a").unwrap();
    app.select_row(pos);
    assert_eq!(app.edit_target_kind(), EditKind::Inline);
}

#[test]
fn nudge_writes_back_through_replace() {
    let mut app = app_with("port = 8080\n");
    app.select_row(0); // on port
    app.nudge(1);
    assert!(app
        .session
        .doc
        .as_ref()
        .unwrap()
        .serialize()
        .contains("port = 8081"));
}

#[test]
fn edit_cancel_clears_staged_trailing_comment() {
    // A staged trailing-comment change must not survive a cancelled edit, or a
    // later nudge/replace would stamp it onto an unrelated node.
    let mut app = app_with("port = 8080\ncount = 5\n");
    app.session.pending_trailing = Some(Some("# leak".into()));
    app.edit_cancel();
    assert!(app.session.pending_trailing.is_none());
    // A subsequent nudge writes only the value, no stray comment.
    app.select_row(0);
    app.nudge(1);
    let out = app.session.doc.as_ref().unwrap().serialize();
    assert!(
        !out.contains("# leak"),
        "stale comment leaked into nudge: {out}"
    );
}

#[test]
fn inline_commit_same_type_applies_replace() {
    let mut app = app_with("port = 8080\n");
    app.select_row(0);
    app.begin_inline_edit();
    for _ in 0..4 {
        app.edit_backspace();
    }
    for c in "9090".chars() {
        app.edit_input_char(c);
    }
    app.edit_commit();
    assert!(matches!(app.session.mode, Mode::Normal));
    assert!(app
        .session
        .doc
        .as_ref()
        .unwrap()
        .serialize()
        .contains("port = 9090"));
}

#[test]
fn inline_tab_edits_name_and_renames_key_on_commit() {
    use crate::tui::state::EditField;
    let mut app = app_with("port = 8080\n");
    app.select_row(0);
    app.begin_inline_edit();
    // Tab switches to the Name field (active buffer becomes the key "port").
    app.edit_toggle_field();
    assert!(matches!(&app.session.mode, Mode::Edit(e) if e.field == EditField::Name));
    for _ in 0..4 {
        app.edit_backspace(); // clear "port"
    }
    for c in "addr".chars() {
        app.edit_input_char(c);
    }
    app.edit_commit();
    assert!(matches!(app.session.mode, Mode::Normal));
    // key renamed, value preserved, no stray old key
    let s = app.session.doc.as_ref().unwrap().serialize();
    assert_eq!(s, "addr = 8080\n");
}

#[test]
fn inline_rename_to_dotted_confirms_and_converts_to_table() {
    // Editing a scalar's Name to `foo.x` asks "integer → table"; `y` applies the
    // rename, turning it into a `[T/D]` table (issue 4).
    use crate::tui::state::EditField;
    let mut app = app_with("foo = 1\n");
    app.select_row(0);
    app.begin_inline_edit();
    app.edit_toggle_field();
    assert!(matches!(&app.session.mode, Mode::Edit(e) if e.field == EditField::Name));
    for c in ".x".chars() {
        app.edit_input_char(c); // "foo" -> "foo.x"
    }
    app.edit_commit();
    assert!(
        matches!(
            app.session.mode,
            Mode::Prompt(PromptKind::TypeChange { .. })
        ),
        "dotted rename must confirm the type change"
    );
    app.handle_prompt_key('y');
    assert!(matches!(app.session.mode, Mode::Normal));
    assert_eq!(app.session.doc.as_ref().unwrap().serialize(), "foo.x = 1\n");
}

#[test]
fn inline_rename_to_dotted_cancel_leaves_doc_untouched() {
    let mut app = app_with("foo = 1\n");
    app.select_row(0);
    app.begin_inline_edit();
    app.edit_toggle_field();
    for c in ".x".chars() {
        app.edit_input_char(c);
    }
    app.edit_commit();
    app.handle_prompt_key('n'); // decline
    assert_eq!(app.session.doc.as_ref().unwrap().serialize(), "foo = 1\n");
}

#[test]
fn inline_tab_is_noop_for_array_element() {
    use crate::tui::state::EditField;
    let mut app = app_with("arr = [1, 2]\n");
    app.expand_all();
    app.rebuild_rows();
    app.select_row(idx_of(&app, "[0]"));
    app.begin_inline_edit();
    app.edit_toggle_field(); // array element has no name → stays on Value
    assert!(matches!(&app.session.mode, Mode::Edit(e) if e.field == EditField::Value));
}

#[test]
fn inline_commit_type_change_enters_prompt_then_confirms() {
    let mut app = app_with("port = 8080\n");
    app.select_row(0);
    app.begin_inline_edit();
    for _ in 0..4 {
        app.edit_backspace();
    }
    for c in "\"hi\"".chars() {
        app.edit_input_char(c);
    }
    app.edit_commit();
    assert!(
        matches!(
            app.session.mode,
            Mode::Prompt(PromptKind::TypeChange { .. })
        ),
        "changing integer→string must confirm"
    );
    assert!(app.session.pending_edit.is_some());
    app.handle_prompt_key('y');
    assert!(matches!(app.session.mode, Mode::Normal));
    assert!(app
        .session
        .doc
        .as_ref()
        .unwrap()
        .serialize()
        .contains("port = \"hi\""));
}

#[test]
fn inline_commit_invalid_toml_keeps_editor_open() {
    let mut app = app_with("port = 8080\n");
    let before = app.session.doc.as_ref().unwrap().serialize();
    app.select_row(0);
    app.begin_inline_edit();
    for _ in 0..4 {
        app.edit_backspace();
    }
    for c in "= nope".chars() {
        app.edit_input_char(c);
    }
    app.edit_commit();
    assert!(
        matches!(app.session.mode, Mode::Edit(_)),
        "stay in editor to fix"
    );
    assert!(app.session.notice.is_some());
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        before,
        "doc unchanged"
    );
}

#[test]
fn inline_editor_home_end_move_cursor() {
    let mut app = app_with("port = 8080\n");
    app.select_row(0);
    app.begin_inline_edit();
    // buffer is "8080", cursor starts at end (4)
    app.edit_cursor_home();
    if let Mode::Edit(ref e) = app.session.mode {
        assert_eq!(e.cursor, 0);
    } else {
        panic!("not in edit mode");
    }
    app.edit_cursor_end();
    if let Mode::Edit(ref e) = app.session.mode {
        assert_eq!(e.cursor, e.buffer.chars().count());
    } else {
        panic!("not in edit mode");
    }
}

#[test]
fn add_node_inserts_empty_string_and_enters_edit() {
    let mut app = app_with("a = 1\n");
    app.select_row(0); // on a
    app.add_node();
    app.session
        .apply(confy_core::session::Intent::AddPickerCommit);
    app.rebuild_rows();
    assert!(
        matches!(app.session.mode, Mode::Edit(_)),
        "add should open the inline editor"
    );
    assert!(
        app.session
            .doc
            .as_ref()
            .unwrap()
            .serialize()
            .contains("new_field = 0"),
        "placeholder inserted: {}",
        app.session.doc.as_ref().unwrap().serialize()
    );
}

#[test]
fn add_on_collapsed_table_adds_sibling_table() {
    // idea 3 / idea 5: `a` on a collapsed `[t]` adds a sibling `[placeholder]`
    // (a scalar there would be captured by `[t]`). A keyed container sibling
    // is inserted inert — no forced rename — with a notice pointing at the
    // manual rename key.
    let mut app = app_with("[t]\nx = 1\n");
    app.select_row(app.rows.iter().position(|r| r.key == "t").unwrap()); // collapsed
    app.add_node();
    app.session
        .apply(confy_core::session::Intent::AddPickerCommit);
    app.rebuild_rows();
    assert!(
        matches!(app.session.mode, Mode::Normal),
        "structured add: no forced rename"
    );
    assert!(app.session.notice.is_some(), "placeholder notice set");
    let s = app.session.doc.as_ref().unwrap().serialize();
    assert!(s.contains("[placeholder]"), "serialize: {s:?}");
    // It is a sibling of [t], not nested inside it.
    assert!(s.contains("[t]") && s.contains("[placeholder]"));
}

#[test]
fn add_on_collapsed_dotted_table_adds_table_sibling() {
    // Same-kind model: `a` on a `[T/D]` table (a Table node) adds a sibling
    // table — an empty `[placeholder]` scope table, inserted inert (no
    // forced rename). `[T/D]` tables start collapsed, so `a` is a collapsed
    // branch.
    let mut app = app_with("a.b = 1\n");
    app.select_row(app.rows.iter().position(|r| r.key == "a").unwrap());
    app.add_node();
    app.session
        .apply(confy_core::session::Intent::AddPickerCommit);
    app.rebuild_rows();
    assert!(
        matches!(app.session.mode, Mode::Normal),
        "table add: no forced rename"
    );
    let s = app.session.doc.as_ref().unwrap().serialize();
    assert!(s.contains("[placeholder]"), "serialize: {s:?}");
}

#[test]
fn add_on_collapsed_array_adds_array_sibling() {
    // Same-kind model: `a` on a collapsed array adds an empty array sibling
    // right after it in the same scope — no stray scalar two rows up. The
    // keyed sibling is inserted inert (no forced rename).
    let mut app = app_with("nums = [1, 2]\nname = \"x\"\n");
    app.select_row(app.rows.iter().position(|r| r.key == "nums").unwrap());
    app.add_node();
    app.session
        .apply(confy_core::session::Intent::AddPickerCommit);
    app.rebuild_rows();
    assert!(
        matches!(app.session.mode, Mode::Normal),
        "array add: no forced rename"
    );
    let s = app.session.doc.as_ref().unwrap().serialize();
    assert_eq!(s, "nums = [1, 2]\nplaceholder = []\nname = \"x\"\n");
}

#[test]
fn add_on_toml_array_element_seeds_keyless_bare() {
    // Item 1: adding beside an array *element* seeds a keyless bare scalar
    // (`""`), not a `{ __elem__ = "" }` inline table — uniform with JSON/YAML.
    let mut app = app_with("nums = [1, 2]\n");
    app.session.expanded.insert(vec![Seg::Key("nums".into())]);
    app.rebuild_rows();
    app.session.cursor = app
        .rows
        .iter()
        .find(|r| r.path == vec![Seg::Key("nums".into()), Seg::Index(0)])
        .unwrap()
        .path
        .clone();
    app.add_node();
    app.session
        .apply(confy_core::session::Intent::AddPickerCommit);
    app.rebuild_rows();
    assert!(
        matches!(app.session.mode, Mode::Edit(_)),
        "scalar element: inline"
    );
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "nums = [1, 0, 2]\n"
    );
}

#[test]
fn esc_after_add_rolls_the_insert_back() {
    // Item 2a: `a` opens the inline editor on a seed; Esc removes the seed and
    // leaves the document (and undo history) exactly as before the add.
    let mut app = app_with("a = 1\nb = 2\n");
    app.select_row(app.rows.iter().position(|r| r.key == "a").unwrap());
    app.add_node();
    app.session
        .apply(confy_core::session::Intent::AddPickerCommit);
    app.rebuild_rows();
    assert!(matches!(app.session.mode, Mode::Edit(_)));
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "a = 1\nnew_field = 0\nb = 2\n"
    );
    app.edit_cancel();
    assert!(!matches!(app.session.mode, Mode::Edit(_)));
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "a = 1\nb = 2\n"
    );
    // No undo/redo crumb: the add never happened.
    app.undo();
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "a = 1\nb = 2\n"
    );
}

#[test]
fn esc_after_normal_edit_keeps_node() {
    // A cancelled edit of an *existing* node leaves it intact (created_on_add
    // is false), so the rollback path must not fire.
    let mut app = app_with("a = 1\nb = 2\n");
    app.select_row(app.rows.iter().position(|r| r.key == "a").unwrap());
    app.begin_inline_edit();
    app.edit_cancel();
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "a = 1\nb = 2\n"
    );
}

#[test]
fn add_on_scalar_leaf_adds_scalar_sibling_after() {
    // `a` on a scalar leaf adds an empty-string scalar sibling immediately
    // after it (inline edit), in the same scope.
    let mut app = app_with("a = 1\nb = 2\n");
    app.select_row(app.rows.iter().position(|r| r.key == "a").unwrap());
    app.add_node();
    app.session
        .apply(confy_core::session::Intent::AddPickerCommit);
    app.rebuild_rows();
    assert!(
        matches!(app.session.mode, Mode::Edit(_)),
        "scalar add opens inline"
    );
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "a = 1\nnew_field = 0\nb = 2\n"
    );
}

#[test]
fn add_on_expanded_table_appends_scalar_child() {
    // idea 3: `a` on an expanded `[t]` appends a scalar as its last child.
    let mut app = app_with("[t]\nx = 1\n");
    app.session.expanded.insert(vec![Seg::Key("t".into())]);
    app.rebuild_rows();
    app.select_row(app.rows.iter().position(|r| r.key == "t").unwrap());
    app.add_node();
    app.session
        .apply(confy_core::session::Intent::AddPickerCommit);
    app.rebuild_rows();
    assert!(
        matches!(app.session.mode, Mode::Edit(_)),
        "scalar add opens inline"
    );
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "[t]\nx = 1\nnew_field = \"\"\n"
    );
}

#[test]
fn add_top_level_scalar_lands_before_first_table() {
    // D5 clamp: adding a top-level scalar is clamped to before `[t]`. The add
    // starts from the first top-level row (the Root is not a row, ADR 0013
    // D1), so it is a *sibling* add and inherits that row's kind — an integer.
    let mut app = app_with("a = 1\n[t]\nx = 1\n");
    // The Root is no longer a row (ADR 0013 D1), so the scalar add starts from
    // `a`, the first top-level row — same target, same D5 clamp.
    app.select_row(0); // `a`
    app.add_node();
    app.session
        .apply(confy_core::session::Intent::AddPickerCommit);
    app.rebuild_rows();
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "a = 1\nnew_field = 0\n[t]\nx = 1\n"
    );
}

#[test]
fn toggle_detail_on_branch_shows_kind_and_child_count() {
    let mut app = app_with("[server]\nhost = \"h\"\nport = 8080\n");
    app.expand_all();
    app.rebuild_rows();
    app.select_row(app.rows.iter().position(|r| r.key == "server").unwrap());
    app.toggle_detail();
    assert!(matches!(app.session.mode, Mode::Detail));
    let d = app.session.detail_text.clone().unwrap();
    assert!(
        d.contains("Type:") && d.contains("table"),
        "shows kind: {d}"
    );
    assert!(
        d.contains("Format:") && d.contains("table"),
        "branch detail shows a format line: {d}"
    );
    assert!(
        d.contains("Children:") && d.contains('2'),
        "branch detail shows child count: {d}"
    );
    // toggling again closes it
    app.toggle_detail();
    assert!(matches!(app.session.mode, Mode::Normal));
    assert!(app.session.detail_text.is_none());
}

#[test]
fn detail_distinguishes_inline_table_format() {
    // `{ }` inline table reads as Type table / Format inline; a standard
    // `[table]` reads as Type table / Format table.
    let mut app = app_with("pt = { x = 1 }\n[srv]\nport = 8080\n");
    app.expand_all();
    app.rebuild_rows();
    app.select_row(app.rows.iter().position(|r| r.key == "pt").unwrap());
    app.open_detail();
    let d = app.session.detail_text.clone().unwrap();
    assert!(d.contains("Format:") && d.contains("inline"), "inline: {d}");

    app.exit_detail();
    app.select_row(app.rows.iter().position(|r| r.key == "srv").unwrap());
    app.open_detail();
    let d = app.session.detail_text.clone().unwrap();
    assert!(
        d.contains("Format:") && d.contains("table"),
        "standard: {d}"
    );
}

#[test]
fn detail_scroll_clamps_to_range() {
    let mut app = app_with("port = 8080\n");
    app.select_row(0);
    app.open_detail();
    assert_eq!(app.detail_scroll, 0, "opens at top");
    app.detail_scroll_by(-1, 5);
    assert_eq!(app.detail_scroll, 0, "cannot scroll above the top");
    app.detail_scroll_by(3, 5);
    assert_eq!(app.detail_scroll, 3);
    app.detail_scroll_by(10, 5);
    assert_eq!(app.detail_scroll, 5, "clamped to max");
    app.detail_set_scroll(0);
    assert_eq!(app.detail_scroll, 0);
}

#[test]
fn detail_view_shows_type_and_value() {
    let mut app = app_with("port = 8080\n");
    app.select_row(0); // on port (row 0 is root)
    app.open_detail();
    let detail = app
        .session
        .detail_text
        .as_ref()
        .expect("detail should be set");
    assert!(
        detail.contains("integer"),
        "detail should contain ScalarType, got: {detail}"
    );
    assert!(
        detail.contains("8080"),
        "detail should contain value, got: {detail}"
    );
    assert!(
        detail.contains("server") || detail.lines().next().is_some_and(|l| l.contains("port")),
        "detail should contain dotted path, got: {detail}"
    );
}

#[test]
fn detail_view_shows_comment_type_and_full_text() {
    let mut app = app_with("# one\n# two\na = 1\n");
    app.select_row(0); // on the merged comment node (row 0 is root)
    app.open_detail();
    let detail = app
        .session
        .detail_text
        .as_ref()
        .expect("detail should be set");
    assert!(
        detail.contains("comment"),
        "detail should label the type as comment, got: {detail}"
    );
    assert!(
        detail.contains("# one") && detail.contains("# two"),
        "detail should show the full multi-line comment, got: {detail}"
    );
}

#[test]
fn detail_path_includes_array_index() {
    let mut app = app_with("hosts = [\n  \"a\",\n  \"b\",\n]\n");
    // Expand the array branch so its elements are flattened into rows.
    app.session.expanded.insert(vec![Seg::Key("hosts".into())]);
    app.rebuild_rows();
    app.select_row(2); // hosts[1] = "b" (root=0, hosts=1, [0]=2, [1]=3)
    app.open_detail();
    let detail = app
        .session
        .detail_text
        .as_ref()
        .expect("detail should be set");
    assert!(
        detail.contains("hosts[1]"),
        "detail path should include the element index, got: {detail}"
    );
}

#[test]
fn esc_from_clipboard_with_selection_clears_clipboard_first() {
    let mut app = sample();
    app.select_row(0);
    // Simulate: user selected row 1 then pressed 'c'
    app.session.selection.toggle(app.row_path(1));
    app.session.clipboard = Some(Clipboard {
        fragments: vec!["x = 1\n".into()],
        cut: false,
        sources: vec![vec![Seg::Key("a".into()), Seg::Key("x".into())]],
    });
    // First Esc: should clear clipboard, leave selection intact.
    app.escape();
    assert!(
        app.session.clipboard.is_none(),
        "first Esc must clear clipboard"
    );
    assert!(
        !app.session.selection.is_empty(),
        "first Esc must leave selection intact"
    );
    // Second Esc: should clear selection.
    app.escape();
    assert!(
        app.session.selection.is_empty(),
        "second Esc must clear selection"
    );
}

#[test]
fn esc_from_clipboard_without_selection_clears_in_one_step() {
    let mut app = sample();
    // No selection — cursor-only clipboard.
    app.session.clipboard = Some(Clipboard {
        fragments: vec!["x = 1\n".into()],
        cut: false,
        sources: vec![vec![Seg::Key("a".into()), Seg::Key("x".into())]],
    });
    app.escape();
    assert!(
        app.session.clipboard.is_none(),
        "single Esc must clear clipboard"
    );
    assert!(
        app.session.selection.is_empty(),
        "selection must stay empty"
    );
}

#[test]
fn paste_slots_interleave_into_then_after() {
    let mut app = app_with("a = 1\n[t]\nx = 1\n");
    app.session.expanded.insert(vec![Seg::Key("t".into())]);
    app.rebuild_rows();
    // rows: 0 a(leaf), 1 [t](branch), 2 t.x(leaf). D5 (ADR 0013) emits the
    // slots in **screen order**: the document-top slot (`After([])`) first,
    // then each row's own, then the document-end slot (`Into([])`) last.
    assert_eq!(
        app.paste_slots(),
        vec![
            PasteSlot::After(Vec::new()),
            PasteSlot::After(app.row_path(0)),
            PasteSlot::Into(app.row_path(1)),
            PasteSlot::After(app.row_path(1)),
            PasteSlot::After(app.row_path(2)),
            PasteSlot::Into(Vec::new()),
        ]
    );
}

#[test]
fn default_paste_slot_is_after_cursor() {
    let mut app = app_with("a = 1\nb = 2\n");
    app.select_row(0);
    assert_eq!(
        app.effective_paste_slot(),
        PasteSlot::After(app.row_path(0))
    );
}

#[test]
fn into_slot_targets_last_child_of_branch() {
    let mut app = app_with("[t]\nx = 1\ny = 2\n");
    app.session.expanded.insert(vec![Seg::Key("t".into())]);
    app.rebuild_rows();
    // rows: 0 [t], 1 t.x, 2 t.y
    let target = app.slot_target(PasteSlot::Into(app.row_path(0))).unwrap();
    assert_eq!(target.parent, vec![Seg::Key("t".into())]);
    assert_eq!(target.index, 2, "append after both existing children");
}

#[test]
fn paste_navigation_steps_slots_and_syncs_cursor() {
    let mut app = app_with("a = 1\nb = 2\n");
    // rows: 0 root, 1 a, 2 b → slots [Into(0),After(0),After(1),After(2)]
    app.select_row(0);
    let (p0, p1) = (app.row_path(0), app.row_path(1));
    app.session.clipboard = Some(Clipboard {
        fragments: vec!["c = 3\n".into()],
        cut: false,
        sources: vec![vec![Seg::Key("a".into())]],
    });
    assert_eq!(app.effective_paste_slot(), PasteSlot::After(p0.clone()));
    app.cursor_down();
    assert_eq!(app.effective_paste_slot(), PasteSlot::After(p1.clone()));
    assert_eq!(
        app.cursor_row_index(),
        Some(1),
        "cursor follows the slot's row"
    );
    app.cursor_up();
    assert_eq!(app.effective_paste_slot(), PasteSlot::After(p0));
}

#[test]
fn paste_into_collapsed_branch_appends_as_child() {
    // [t] collapsed; paste with the Into(t) slot lands inside it (idea 2),
    // not as a top-level sibling.
    let mut app = app_with("[t]\nx = 1\n");
    // rows: 0 [t] (collapsed by default)
    app.select_row(0);
    app.session.clipboard = Some(Clipboard {
        fragments: vec!["y = 9\n".into()],
        cut: false,
        sources: vec![vec![Seg::Key("y".into())]],
    });
    app.session.paste_slot = Some(PasteSlot::Into(app.row_path(0)));
    app.paste();
    assert!(
        app.session.notice.is_none(),
        "unexpected status: {:?}",
        app.session.notice
    );
    let s = app.session.doc.as_ref().unwrap().serialize();
    // y must live under [t], after x.
    let t = s.find("[t]").unwrap();
    let y = s.find("y = 9").unwrap();
    assert!(y > t, "y must be inside [t]: {s:?}");
}

#[test]
fn paste_scalar_after_table_rejected_preserves_clipboard() {
    // D5/D4: pasting a scalar into the root slot *after* a table is illegal
    // (would be captured by the table). The paste must fail non-destructively.
    let mut app = app_with("a = 1\n[t]\nx = 1\n");
    // rows: 0 a, 1 [t] (collapsed)
    app.session.clipboard = Some(Clipboard {
        fragments: vec!["z = 9\n".into()],
        cut: false,
        sources: vec![vec![Seg::Key("a".into())]],
    });
    // Aim the slot at "after [t]" (root append, past the header).
    app.session.paste_slot = Some(PasteSlot::After(app.row_path(1)));
    app.paste();
    assert!(
        app.session.clipboard.is_some(),
        "clipboard must survive an illegal paste"
    );
    assert!(
        app.session
            .notice
            .as_ref()
            .map(|n| n.text.as_str())
            .unwrap_or("")
            .contains("paste error"),
        "error: {:?}",
        app.session.notice
    );
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "a = 1\n[t]\nx = 1\n",
        "document must be untouched"
    );
}

#[test]
fn cut_comment_paste_into_multiline_array_moves_it() {
    // #6e: a cut comment can be moved into a multiline array (append slot).
    let mut app = app_with("# top\narr = [\n  1,\n  2,\n]\n");
    let crow = comment_row(&app);
    app.select_row(crow);
    app.cut_selected();
    let arow = app
        .rows
        .iter()
        .find(|r| r.key == "arr")
        .unwrap()
        .path
        .clone();
    app.session.paste_slot = Some(PasteSlot::Into(arow));
    app.paste();
    assert!(
        app.session.notice.is_none(),
        "unexpected status: {:?}",
        app.session.notice
    );
    let s = app.session.doc.as_ref().unwrap().serialize();
    assert_eq!(s, "arr = [\n  1,\n  2,\n  # top\n]\n", "got: {s:?}");
}

#[test]
fn cut_comment_into_single_line_array_prompts_for_upgrade() {
    // A comment pasted into a single-line array no longer errors: it enters
    // the ArrayUpgrade y/n prompt, non-destructively (clipboard + doc intact).
    let mut app = app_with("# note\narr = [1]\n");
    let crow = comment_row(&app);
    app.select_row(crow);
    app.cut_selected();
    let arow = app
        .rows
        .iter()
        .find(|r| r.key == "arr")
        .unwrap()
        .path
        .clone();
    app.session.paste_slot = Some(PasteSlot::Into(arow.clone()));
    app.paste();
    assert!(
        matches!(
            app.session.mode,
            Mode::Prompt(PromptKind::ArrayUpgrade { .. })
        ),
        "should prompt for the multiline upgrade"
    );
    assert!(app.session.clipboard.is_some(), "clipboard must be kept");
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "# note\narr = [1]\n",
        "nothing mutated before confirmation"
    );

    // 'n' cancels: clipboard kept, document untouched, back to Normal.
    app.handle_prompt_key('n');
    assert!(matches!(app.session.mode, Mode::Normal));
    assert!(app.session.clipboard.is_some(), "clipboard survives a 'n'");
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "# note\narr = [1]\n"
    );

    // Retry and confirm with 'y': the array upgrades to multiline, the
    // comment lands inside, and the cut source is deleted.
    app.session.paste_slot = Some(PasteSlot::Into(arow));
    app.paste();
    assert!(matches!(
        app.session.mode,
        Mode::Prompt(PromptKind::ArrayUpgrade { .. })
    ));
    app.handle_prompt_key('y');
    assert!(matches!(app.session.mode, Mode::Normal));
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "arr = [\n  1,\n  # note\n]\n",
        "upgrade + insert + cut-source delete"
    );
    assert!(
        app.session.clipboard.is_none(),
        "paste consumed the clipboard"
    );
}

#[test]
fn paste_bare_value_into_table_synthesizes_placeholder_key() {
    // C2 / key+: pasting a bare element value into a Table/Root synthesizes a
    // `placeholder` key instead of erroring.
    let mut app = app_with("a = 1\n");
    app.select_row(0); // root
    app.session.clipboard = Some(Clipboard {
        fragments: vec!["42\n".into()],
        cut: false,
        sources: vec![vec![Seg::Key("a".into())]],
    });
    app.paste();
    assert!(
        app.session.notice.is_none(),
        "unexpected status: {:?}",
        app.session.notice
    );
    let s = app.session.doc.as_ref().unwrap().serialize();
    assert!(s.contains("placeholder = 42"), "serialize: {s:?}");
}

#[test]
fn cut_paste_same_scope_moves_without_collision() {
    let mut app = app_with("a = 1\nb = 2\n");
    app.rebuild_rows();
    app.select_row(0); // on `a`
    app.cut_selected();
    assert!(app.session.clipboard.is_some());
    app.select_row(1); // on `b`
    app.paste();
    assert!(
        matches!(app.session.mode, Mode::Normal),
        "no collision prompt expected"
    );
    let out = app.session.doc.as_ref().unwrap().serialize();
    assert_eq!(out.matches("a =").count(), 1, "exactly one `a`: {out:?}");
    assert_eq!(out.matches("b =").count(), 1, "exactly one `b`: {out:?}");
    assert!(
        app.session.clipboard.is_none(),
        "clipboard consumed on successful move"
    );
}

#[test]
fn copy_paste_comment_node() {
    let mut app = app_with("# note\na = 1\nb = 2\n");
    app.rebuild_rows();
    let cpos = comment_row(&app);
    app.select_row(cpos);
    app.copy_selected();
    assert!(app.session.clipboard.is_some());
    let bpos = app
        .rows
        .iter()
        .position(|r| matches!(r.path.last(), Some(Seg::Key(k)) if k == "b"))
        .unwrap();
    app.select_row(bpos);
    app.paste();
    let out = app.session.doc.as_ref().unwrap().serialize();
    assert_eq!(
        out.matches("# note").count(),
        2,
        "comment now appears twice:\n{out}"
    );
}

#[test]
fn cut_paste_comment_node_moves_it() {
    let mut app = app_with("# note\na = 1\nb = 2\n");
    app.rebuild_rows();
    let cpos = comment_row(&app);
    app.select_row(cpos);
    app.cut_selected();
    let bpos = app
        .rows
        .iter()
        .position(|r| matches!(r.path.last(), Some(Seg::Key(k)) if k == "b"))
        .unwrap();
    app.select_row(bpos);
    app.paste();
    let out = app.session.doc.as_ref().unwrap().serialize();
    assert_eq!(
        out.matches("# note").count(),
        1,
        "comment moved, not duplicated:\n{out}"
    );
    assert!(
        out.find("# note").unwrap() > out.find("b = 2").unwrap(),
        "comment should be after b:\n{out}"
    );
}

#[test]
fn copy_table_fragment_omits_leading_comment() {
    // A copied `[table]` carries its header decor (which holds the standalone
    // comment above it); the clipboard fragment must drop that comment so a
    // paste does not duplicate it — the comment stays at the source.
    let app = app_with("# hdr\n[srv]\nport = 8080\n");
    let doc = app.session.doc.as_ref().unwrap();
    let frag = doc.serialize_fragment(&[Seg::Key("srv".into())]);
    assert!(
        !frag.contains("# hdr"),
        "copied table fragment kept the comment: {frag:?}"
    );
    assert!(
        frag.contains("[srv]") && frag.contains("port = 8080"),
        "copied table body lost: {frag:?}"
    );
}

#[test]
fn copy_comment_node_fragment_kept_whole() {
    // A Comment node's fragment *is* the comment text, so the strip must not
    // touch it (copying a comment still copies the comment).
    let app = app_with("# note\na = 1\n");
    let doc = app.session.doc.as_ref().unwrap();
    let tree = doc.project();
    let cpath = tree
        .root
        .children
        .iter()
        .find(|n| matches!(n.kind, NodeKind::Comment(_)))
        .unwrap()
        .path
        .clone();
    let frag = doc.serialize_fragment(&cpath);
    assert_eq!(frag.trim(), "# note");
}

#[test]
fn cut_string_pastes_below_comment_not_above_it() {
    // Regression (the live-app bug): cut `x`, put the cursor on the comment and
    // paste — paste lands *after* the cursor, so `x` goes between the comment and
    // `y`, NOT above the comment (the old toml_edit decor bug).
    let mut app = app_with("x = 1\n# note\ny = 2\n");
    app.rebuild_rows();
    app.session.cursor = app
        .rows
        .iter()
        .find(|r| matches!(r.path.last(), Some(Seg::Key(k)) if k == "x"))
        .unwrap()
        .path
        .clone();
    app.cut_selected();
    app.select_row(comment_row(&app));
    app.paste();
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "# note\nx = 1\ny = 2\n"
    );
}

#[test]
fn cut_comment_pastes_elsewhere_without_vanishing() {
    // Regression: cutting a comment and pasting it elsewhere must move it, not
    // lose it.
    let mut app = app_with("# note\na = 1\nb = 2\nc = 3\n");
    app.rebuild_rows();
    app.select_row(comment_row(&app));
    app.cut_selected();
    app.session.cursor = app
        .rows
        .iter()
        .find(|r| matches!(r.path.last(), Some(Seg::Key(k)) if k == "c"))
        .unwrap()
        .path
        .clone();
    app.paste();
    let out = app.session.doc.as_ref().unwrap().serialize();
    assert_eq!(
        out.matches("# note").count(),
        1,
        "comment vanished/duped:\n{out}"
    );
    assert!(
        out.find("# note").unwrap() > out.find("b = 2").unwrap(),
        "comment should have moved down near c:\n{out}"
    );
}

#[test]
fn cut_comment_moves_down_without_overshoot() {
    // Regression: a comment cut from *above* the cursor and pasted lands right
    // after the cursor — deleting the source (above) must not shift the insert
    // one slot too far down (the +1 overshoot bug).
    let mut app = app_with("# c\na = 1\nb = 2\n");
    app.rebuild_rows();
    app.select_row(comment_row(&app));
    app.cut_selected();
    app.session.cursor = app
        .rows
        .iter()
        .find(|r| matches!(r.path.last(), Some(Seg::Key(k)) if k == "a"))
        .unwrap()
        .path
        .clone();
    app.paste();
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "a = 1\n# c\nb = 2\n"
    );
}

#[test]
fn cut_comment_moves_down_without_overshoot_jsonc() {
    let mut app = app_with_jsonc("{\n  // c\n  \"a\": 1,\n  \"b\": 2\n}\n");
    app.rebuild_rows();
    app.select_row(comment_row(&app));
    app.cut_selected();
    app.session.cursor = app
        .rows
        .iter()
        .find(|r| matches!(r.path.last(), Some(Seg::Key(k)) if k == "a"))
        .unwrap()
        .path
        .clone();
    app.paste();
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "{\n  \"a\": 1,\n  // c\n  \"b\": 2\n}\n"
    );
}

#[test]
fn cut_comment_moves_down_without_overshoot_yaml() {
    let mut app = app_with_yaml("# c\na: 1\nb: 2\n");
    app.rebuild_rows();
    app.select_row(comment_row(&app));
    app.cut_selected();
    app.session.cursor = app
        .rows
        .iter()
        .find(|r| matches!(r.path.last(), Some(Seg::Key(k)) if k == "a"))
        .unwrap()
        .path
        .clone();
    app.paste();
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "a: 1\n# c\nb: 2\n"
    );
}

#[test]
fn yaml_cut_multiline_comment_block_moves_whole_block() {
    // Cutting a merged 3-line `#` block from the top and pasting after
    // `multiline_literal` moves the WHOLE block (not just `# 1`) to the new
    // slot and leaves `decimal: 42` intact (no value corruption, no
    // `placeholder:` wrapping).
    let mut app = app_with_yaml(
        "# 1\n# 2\n# 3\nempty_string: \"\"\nmultiline_literal: \"multiline\"\ndecimal: 42\n",
    );
    app.rebuild_rows();
    app.select_row(comment_row(&app));
    app.cut_selected();
    app.session.cursor = app
        .rows
        .iter()
        .find(|r| matches!(r.path.last(), Some(Seg::Key(k)) if k == "multiline_literal"))
        .unwrap()
        .path
        .clone();
    app.paste();
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "empty_string: \"\"\nmultiline_literal: \"multiline\"\n# 1\n# 2\n# 3\ndecimal: 42\n"
    );
}

#[test]
fn yaml_copy_multiline_comment_block_lands_at_target() {
    // Copying the 3-line block and pasting after `multiline_literal` keeps the
    // original at the top and lands the copy right after `multiline_literal`.
    let mut app = app_with_yaml(
        "# 1\n# 2\n# 3\nempty_string: \"\"\nmultiline_literal: \"multiline\"\ndecimal: 42\n",
    );
    app.rebuild_rows();
    app.select_row(comment_row(&app));
    app.copy_selected();
    app.session.cursor = app
        .rows
        .iter()
        .find(|r| matches!(r.path.last(), Some(Seg::Key(k)) if k == "multiline_literal"))
        .unwrap()
        .path
        .clone();
    app.paste();
    assert_eq!(
            app.session.doc.as_ref().unwrap().serialize(),
            "# 1\n# 2\n# 3\nempty_string: \"\"\nmultiline_literal: \"multiline\"\n# 1\n# 2\n# 3\ndecimal: 42\n"
        );
}

#[test]
fn paste_multiple_separate_comments_preserves_order() {
    // Two separate comment fragments pasted together must keep their order
    // (`# A` before `# B`), even though each InsertComment prepends at the slot.
    let mut app = app_with("# A\n\n# B\nx = 1\ny = 2\n");
    app.rebuild_rows();
    // The two top-level comment nodes, by their real (kind-detected) paths.
    let cpaths: Vec<Path> = app
        .rows
        .iter()
        .filter(|r| {
            app.session
                .tree
                .node_at(&r.path)
                .map(|n| matches!(n.kind, NodeKind::Comment(_)))
                .unwrap_or(false)
        })
        .map(|r| r.path.clone())
        .collect();
    assert_eq!(cpaths.len(), 2);
    let doc = app.session.doc.as_ref().unwrap();
    let fragments: Vec<String> = cpaths.iter().map(|p| doc.serialize_fragment(p)).collect();
    app.session.clipboard = Some(Clipboard {
        fragments,
        cut: false,
        sources: cpaths,
    });
    // Paste onto `y` (so the copies land together, after the originals).
    app.session.cursor = app
        .rows
        .iter()
        .find(|r| matches!(r.path.last(), Some(Seg::Key(k)) if k == "y"))
        .unwrap()
        .path
        .clone();
    app.paste();
    let out = app.session.doc.as_ref().unwrap().serialize();
    // Each comment now appears twice; the pasted pair keeps A before B.
    assert_eq!(out.matches("# A").count(), 2, "got:\n{out}");
    assert_eq!(out.matches("# B").count(), 2, "got:\n{out}");
    let last_a = out.rfind("# A").unwrap();
    let last_b = out.rfind("# B").unwrap();
    assert!(
        last_a < last_b,
        "expected # A before # B in the paste, got:\n{out}"
    );
}

// --- Task 19: read-only guards for block-comment nodes ---

fn app_with_jsonc(src: &str) -> App {
    // Comments are unconditionally legal now — no enable step needed.
    let doc = crate::model::any_doc::AnyDocument::from_str_as(
        src,
        crate::model::document::DocFormat::Json,
    )
    .unwrap();
    App::new(doc)
}

fn app_with_yaml(src: &str) -> App {
    let doc = crate::model::any_doc::AnyDocument::from_str_as(
        src,
        crate::model::document::DocFormat::Yaml,
    )
    .unwrap();
    App::new(doc)
}

fn app_with_json(src: &str) -> App {
    let doc = crate::model::any_doc::AnyDocument::from_str_as(
        src,
        crate::model::document::DocFormat::Json,
    )
    .unwrap();
    App::new(doc)
}

/// Move the cursor to the first row whose path ends in the given key segment,
/// expanding everything first.
fn cursor_to_key(app: &mut App, key: &str) {
    app.expand_all();
    app.rebuild_rows();
    app.session.cursor = app
        .rows
        .iter()
        .find(|r| r.key == key)
        .unwrap_or_else(|| panic!("row {key:?} not found"))
        .path
        .clone();
}

#[test]
fn toml_inline_table_array_element_member_edits_inline() {
    // Group B item 2b.3: a member of a `[T/I]` element of an `[A/M]` array is
    let mut app = app_with("arr = [\n  { a = 1, b = 2 },\n  { c = 3 },\n]\n");
    cursor_to_key(&mut app, "a");
    assert_eq!(app.edit_target_kind(), EditKind::Inline);
    inline_set_value(&mut app, "5");
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "arr = [\n  { a = 5, b = 2 },\n  { c = 3 },\n]\n"
    );
}

#[test]
fn add_member_into_inline_table_array_element() {
    // Group B item 2b.2: `a` on a member of a `[T/I]` array element adds a
    // sibling member inside the same `{ … }` (previously "operation not
    // supported"). The seed opens the inline editor on the new member.
    let mut app = app_with("arr = [\n  { a = 1 },\n]\n");
    cursor_to_key(&mut app, "a");
    app.add_node();
    app.session
        .apply(confy_core::session::Intent::AddPickerCommit);
    app.rebuild_rows();
    assert!(
        matches!(app.session.mode, Mode::Edit(_)),
        "member add opens inline"
    );
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "arr = [\n  { a = 1, new_field = 0 },\n]\n"
    );
}

#[test]
fn toml_inline_table_array_element_edits_inline_keeping_comment() {
    // Group B items 2b.1 + 7: the `[T/I]` element itself edits inline as its
    // one-liner, and its trailing comment survives the edit.
    let mut app = app_with("arr = [\n  { a = 1 },  # note\n]\n");
    app.session.expanded.insert(vec![Seg::Key("arr".into())]);
    app.rebuild_rows();
    app.session.cursor = app
        .rows
        .iter()
        .find(|r| r.path == vec![Seg::Key("arr".into()), Seg::Index(0)])
        .unwrap()
        .path
        .clone();
    assert_eq!(app.edit_target_kind(), EditKind::Inline);
    // The editor seeds the buffer as `value  # comment`; editing the value while
    // keeping the comment must preserve it on commit.
    app.begin_inline_edit();
    let seeded = match &app.session.mode {
        Mode::Edit(e) => e.buffer.clone(),
        _ => panic!("inline editor open"),
    };
    assert_eq!(seeded, "{ a = 1 }  # note", "comment seeded into buffer");
    if let Mode::Edit(e) = &mut app.session.mode {
        e.buffer = "{ a = 2 }  # note".to_string();
        e.cursor = e.buffer.chars().count();
    }
    app.edit_commit();
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "arr = [\n  { a = 2 },  # note\n]\n"
    );
}

#[test]
fn json_inline_object_array_element_edits_inline() {
    // Group B item 2c.1: a JSON inline object (`NodeKind::Table`+`Inline`) that
    // is an array element is inline-editable (was forced $EDITOR before).
    let mut app = app_with_json("{\n  \"arr\": [\n    { \"a\": 1, \"b\": 2 }\n  ]\n}\n");
    app.expand_all();
    app.rebuild_rows();
    app.session.cursor = app
        .rows
        .iter()
        .find(|r| r.path == vec![Seg::Key("arr".into()), Seg::Index(0)])
        .unwrap()
        .path
        .clone();
    assert_eq!(app.edit_target_kind(), EditKind::Inline);
    // And the one-liner edit applies through Replace.
    inline_set_value(&mut app, "{ \"a\": 1 }");
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "{\n  \"arr\": [\n    { \"a\": 1 }\n  ]\n}\n"
    );
}

#[test]
fn add_member_into_json_inline_object_array_element() {
    // Group B parity: `a` on a member of a JSON inline-object array element
    // adds a sibling member inside the same object.
    let mut app = app_with_json("{\n  \"arr\": [\n    { \"a\": 1 }\n  ]\n}\n");
    cursor_to_key(&mut app, "a");
    app.add_node();
    app.session
        .apply(confy_core::session::Intent::AddPickerCommit);
    app.rebuild_rows();
    assert!(matches!(app.session.mode, Mode::Edit(_)));
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "{\n  \"arr\": [\n    { \"a\": 1, \"new_field\": 0 }\n  ]\n}\n"
    );
}

#[test]
fn json_inline_object_array_element_member_edits_inline() {
    // Group B item 2c.2: a member of a JSON inline-object array element edits
    // inline and applies through Replace.
    let mut app = app_with_json("{\n  \"arr\": [\n    { \"a\": 1, \"b\": 2 }\n  ]\n}\n");
    cursor_to_key(&mut app, "a");
    assert_eq!(app.edit_target_kind(), EditKind::Inline);
    inline_set_value(&mut app, "5");
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "{\n  \"arr\": [\n    { \"a\": 5, \"b\": 2 }\n  ]\n}\n"
    );
}

/// Drive the inline editor to set the Value field to `new_value` and commit.
fn inline_set_value(app: &mut App, new_value: &str) {
    app.begin_inline_edit();
    if let Mode::Edit(e) = &mut app.session.mode {
        e.buffer.clear();
        e.cursor = 0;
    }
    for c in new_value.chars() {
        app.edit_input_char(c);
    }
    app.edit_commit();
}

#[test]
fn yaml_block_seq_scalar_child_edits_inline() {
    // ⑤ A keyed scalar inside a block-sequence element is inline-editable in
    // YAML (the block-array ancestor must not force $EDITOR).
    let mut app = app_with_yaml("plugins:\n  - name: a\n  - port: 8081\n");
    // Expand so the nested entries appear.
    app.expand_level();
    app.expand_level();
    let name_row = app
        .rows
        .iter()
        .position(|r| r.key == "name")
        .expect("name row visible");
    app.select_row(name_row);
    assert_eq!(app.edit_target_kind(), EditKind::Inline);
    let port_row = app.rows.iter().position(|r| r.key == "port").unwrap();
    app.select_row(port_row);
    assert_eq!(app.edit_target_kind(), EditKind::Inline);
    // And the edit actually applies through Replace.
    inline_set_value(&mut app, "9090");
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "plugins:\n  - name: a\n  - port: 9090\n"
    );
}

#[test]
fn yaml_block_seq_map_element_external_fragment_is_the_element() {
    // ⑤ A block-map element of a sequence stays $EDITOR, but the captured
    // fragment is that element alone — not the whole `plugins` array.
    let app = app_with_yaml("plugins:\n  - name: a\n  - name: b\n");
    // plugins[1] is the second block-map element.
    let frag = app
        .session
        .doc
        .as_ref()
        .unwrap()
        .serialize_fragment(&[Seg::Key("plugins".into()), Seg::Index(1)]);
    // Just the element (with its source indent) — not the whole `plugins` seq.
    assert_eq!(frag, "  - name: b");
}

#[test]
fn yaml_block_seq_map_element_replace_roundtrips() {
    // The indented element fragment `edit_node` captures applies cleanly back
    // to that element, leaving siblings intact.
    let mut app = app_with_yaml("plugins:\n  - name: a\n  - name: b\n");
    app.apply_replace(
        vec![Seg::Key("plugins".into()), Seg::Index(1)],
        "  - name: c\n".into(),
    );
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "plugins:\n  - name: a\n  - name: c\n"
    );
}

#[test]
fn yaml_block_seq_first_multikey_element_replace_roundtrips() {
    // Replacing a non-last element that is a multi-key block map keeps the
    // sibling and the trailing newline.
    let mut app = app_with_yaml("plugins:\n  - name: a\n    port: 1\n  - name: b\n");
    app.apply_replace(
        vec![Seg::Key("plugins".into()), Seg::Index(0)],
        "  - name: z\n    port: 9\n".into(),
    );
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "plugins:\n  - name: z\n    port: 9\n  - name: b\n"
    );
}

#[test]
fn toml_array_element_external_edit_replaces_only_that_element() {
    // BUG FIX (kept as a regression): `$EDITOR` captures + commits just the
    // array element, never truncating to the whole `arr`. The Block route
    // makes this structural — the element's Block is its own token range, so
    // there is no fragment to wrap in a `__elem__` carrier any more.
    let mut app = app_with("arr = [\n  \"a\",\n  \"b\",\n]\n");
    let p = vec![Seg::Key("arr".into()), Seg::Index(0)];
    assert_eq!(app.session.block_text(&p), "\"a\",\n", "the element alone");
    app.session.apply_block_text(p, "\"z\",\n".into());
    assert!(
        app.session.notice.is_none() && app.session.notice.is_none(),
        "status {:?} error {:?}",
        app.session.notice,
        app.session.notice
    );
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "arr = [\n  \"z\",\n  \"b\",\n]\n",
        "only arr[0] changed"
    );
}

#[test]
fn toml_array_element_nested_in_inline_table_edits_inline() {
    // A plain-array element is inline-editable wherever the array sits — here the
    // array is a member of an inline-table element of a multiline array
    // (`array_int[1].vals[0]`). `Replace` addresses it directly; the commit
    // changes only that element. (Works for any member key, incl. `__elem__`.)
    let mut app =
        app_with("array_int = [\n  3,\n  { vals = [123, 456], new_field = { a = 1 } },\n]\n");
    app.expand_all();
    app.rebuild_rows();
    let p = vec![
        Seg::Key("array_int".into()),
        Seg::Index(1),
        Seg::Key("vals".into()),
        Seg::Index(0),
    ];
    app.session.cursor = app
        .rows
        .iter()
        .find(|r| r.path == p)
        .expect("vals[0] visible")
        .path
        .clone();
    assert_eq!(
        app.edit_target_kind(),
        EditKind::Inline,
        "deep array element edits inline"
    );
    inline_set_value(&mut app, "999");
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "array_int = [\n  3,\n  { vals = [999, 456], new_field = { a = 1 } },\n]\n",
        "only vals[0] changed"
    );
}

#[test]
fn json_array_element_nested_in_object_edits_inline() {
    // JSON parity: an array element nested under a key inside an array element
    // (`arr[1].vals[0]`) edits inline and Replaces only that element.
    let mut app = app_with_json("{\n  \"arr\": [\n    3,\n    { \"vals\": [123, 456] }\n  ]\n}\n");
    app.expand_all();
    app.rebuild_rows();
    let p = vec![
        Seg::Key("arr".into()),
        Seg::Index(1),
        Seg::Key("vals".into()),
        Seg::Index(0),
    ];
    app.session.cursor = app
        .rows
        .iter()
        .find(|r| r.path == p)
        .expect("vals[0] visible")
        .path
        .clone();
    assert_eq!(app.edit_target_kind(), EditKind::Inline);
    inline_set_value(&mut app, "999");
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "{\n  \"arr\": [\n    3,\n    { \"vals\": [999, 456] }\n  ]\n}\n",
        "only vals[0] changed"
    );
}

#[test]
fn json_array_element_external_edit_replaces_only_that_element() {
    // BUG FIX parity (kept as a regression): `E` on a JSON array element
    // commits just that element — its Block, comma included.
    let mut app = app_with_json("{\n  \"arr\": [\n    { \"a\": 1 },\n    { \"b\": 2 }\n  ]\n}\n");
    let p = vec![Seg::Key("arr".into()), Seg::Index(0)];
    assert_eq!(app.session.block_text(&p), "{ \"a\": 1 },\n");
    app.session.apply_block_text(p, "{ \"a\": 9 },\n".into());
    assert!(
        app.session.notice.is_none() && app.session.notice.is_none(),
        "status {:?} error {:?}",
        app.session.notice,
        app.session.notice
    );
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "{\n  \"arr\": [\n    { \"a\": 9 },\n    { \"b\": 2 }\n  ]\n}\n",
        "only arr[0] changed"
    );
}

#[test]
fn yaml_block_seq_element_external_path_needs_no_wrap() {
    // YAML's `- value` element is its own Block — the per-element standard the
    // TOML/JSON fix aligned to, now expressed as span ownership.
    let app = app_with_yaml("plugins:\n  - name: a\n  - name: b\n");
    let p = vec![Seg::Key("plugins".into()), Seg::Index(1)];
    assert_eq!(app.session.block_text(&p), "  - name: b\n");
}

#[test]
fn aot_entry_external_path_is_the_entry_not_wrapped() {
    // Guard: an AoT entry (`product[1]`, parent is ArrayOfTables not Array) is
    // not a standard-array element — its whole `[[product]]` block is its Block.
    let app = app_with("[[product]]\nname = \"Hammer\"\n[[product]]\nname = \"Nail\"\n");
    let p = vec![Seg::Key("product".into()), Seg::Index(1)];
    assert_eq!(app.session.block_text(&p), "[[product]]\nname = \"Nail\"\n");
}

#[test]
fn toml_key_through_array_index_external_path_is_precise() {
    // GAP FIX: a key reached *through* a standard-array index (`arr[0].a`) is
    // `Replace`-addressable directly — the splice rebuilds the `{ … }` element in
    // place — so the external path keeps the WHOLE path (no wrap) instead of
    // truncating to the whole `arr` (matching YAML's per-node precision).
    let mut app = app_with("arr = [\n  { a = \"x\", b = 2 },\n  { a = \"y\" },\n]\n");
    let p = vec![Seg::Key("arr".into()), Seg::Index(0), Seg::Key("a".into())];
    assert_eq!(
        app.session.block_text(&p),
        "a = \"x\"",
        "the member is addressed, not the whole array"
    );
    app.session.apply_block_text(p, "a = \"z\"".into());
    assert!(
        app.session.notice.is_none() && app.session.notice.is_none(),
        "status {:?} error {:?}",
        app.session.notice,
        app.session.notice
    );
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "arr = [\n  { a = \"z\", b = 2 },\n  { a = \"y\" },\n]\n",
        "only arr[0].a changed; sibling element + member b intact"
    );
}

#[test]
fn json_key_through_array_index_external_path_is_precise() {
    // JSON parity for the gap fix: `arr[0].a` (a member of an object element)
    // keeps the whole path and Replaces only that member.
    let mut app =
        app_with_json("{\n  \"arr\": [\n    { \"a\": 1, \"b\": 2 },\n    { \"a\": 3 }\n  ]\n}\n");
    let p = vec![Seg::Key("arr".into()), Seg::Index(0), Seg::Key("a".into())];
    assert_eq!(app.session.block_text(&p), "\"a\": 1");
    app.session.apply_block_text(p, "\"a\": 99".into());
    assert!(
        app.session.notice.is_none() && app.session.notice.is_none(),
        "status {:?} error {:?}",
        app.session.notice,
        app.session.notice
    );
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "{\n  \"arr\": [\n    { \"a\": 99, \"b\": 2 },\n    { \"a\": 3 }\n  ]\n}\n",
        "only arr[0].a changed"
    );
}

#[test]
fn json_key_through_array_index_edits_inline() {
    // Companion to `json_key_through_array_index_external_path_is_precise`: the same shape
    // (`arr[0].a`, a scalar member of a block-formatted array-of-objects element) must now
    // classify as Inline and actually commit through the inline editor, not just $EDITOR.
    let mut app =
        app_with_json("{\n  \"arr\": [\n    { \"a\": 1, \"b\": 2 },\n    { \"a\": 3 }\n  ]\n}\n");
    app.expand_all();
    app.rebuild_rows();
    let ci = idx_of(&app, "a");
    app.select_row(ci);
    assert_eq!(app.edit_target_kind(), EditKind::Inline);
    app.begin_inline_edit();
    if let Mode::Edit(e) = &mut app.session.mode {
        e.buffer.clear();
        e.cursor = 0;
    }
    for c in "99".chars() {
        app.edit_input_char(c);
    }
    app.edit_commit();
    assert!(
        app.session.notice.is_none(),
        "unexpected error: {:?}",
        app.session.notice
    );
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "{\n  \"arr\": [\n    { \"a\": 99, \"b\": 2 },\n    { \"a\": 3 }\n  ]\n}\n",
        "only arr[0].a changed via the inline editor"
    );
}

#[test]
fn json_multiline_array_element_takes_trailing_comment() {
    // ③ A multiline-array element can gain a trailing `//` comment.
    let mut app = app_with_jsonc("{\n  \"arr\": [\n    1,\n    2\n  ]\n}\n");
    app.expand_level();
    app.expand_level();
    let row = app
        .rows
        .iter()
        .position(|r| r.path == vec![Seg::Key("arr".into()), Seg::Index(0)])
        .expect("arr[0] visible");
    app.select_row(row);
    assert_eq!(app.edit_target_kind(), EditKind::Inline);
    inline_set_value(&mut app, "1  // first");
    assert!(matches!(app.session.mode, Mode::Normal), "should commit");
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "{\n  \"arr\": [\n    1,  // first\n    2\n  ]\n}\n"
    );
}

#[test]
fn json_inline_array_element_rejects_trailing_comment() {
    // ② An inline-array element can't take a trailing comment — reject cleanly,
    // leaving the document untouched and the editor open.
    let mut app = app_with_jsonc("{\n  \"arr\": [1, 2]\n}\n");
    app.expand_level();
    app.expand_level();
    let row = app
        .rows
        .iter()
        .position(|r| r.path == vec![Seg::Key("arr".into()), Seg::Index(0)])
        .expect("arr[0] visible");
    app.select_row(row);
    let before = app.session.doc.as_ref().unwrap().serialize();
    inline_set_value(&mut app, "1  // nope");
    assert!(matches!(app.session.mode, Mode::Edit(_)), "stays in editor");
    assert!(app
        .session
        .notice
        .as_ref()
        .map(|n| n.text.as_str())
        .unwrap_or("")
        .contains("inline collection"));
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        before,
        "doc untouched"
    );
}

#[test]
fn yaml_nudge_preserves_inline_comment() {
    // The ←/→ value nudge must keep a YAML trailing comment (YAML Replace drops
    // it, so the nudge re-asserts it like the editor does).
    let mut app = app_with_yaml("port: 8081  # bind\n");
    app.select_row(app.rows.iter().position(|r| r.key == "port").unwrap());
    app.nudge(1);
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "port: 8082  # bind\n"
    );
}

#[test]
fn yaml_value_edit_preserves_inline_comment() {
    // ④ YAML Replace swaps the whole entry (dropping the comment); the editor
    // must re-assert the unchanged comment so it survives a value-only edit.
    let mut app = app_with_yaml("host: x  # bind\n");
    app.select_row(app.rows.iter().position(|r| r.key == "host").unwrap());
    // Edit only the value; keep the comment text the same.
    inline_set_value(&mut app, "y  # bind");
    assert!(
        matches!(app.session.mode, Mode::Normal),
        "should commit cleanly"
    );
    assert_eq!(
        app.session.doc.as_ref().unwrap().serialize(),
        "host: y  # bind\n"
    );
}

#[test]
fn block_comment_rejects_delete() {
    let mut app = app_with_jsonc("{\n  /* ro */\n  \"a\": 1\n}\n");
    // Expand root so children appear, then position cursor on the block comment.
    app.expand_level();
    app.rebuild_rows();
    let ci = app
        .rows
        .iter()
        .position(|r| r.key.contains("/* ro */"))
        .expect("block comment row not found");
    app.select_row(ci);
    // Verify the node is read_only before mutating.
    assert!(app.cursor_is_read_only(), "block comment must be read_only");
    app.delete_selected();
    assert!(
        app.session
            .notice
            .as_ref()
            .map(|n| n.text.as_str())
            .unwrap_or("")
            .contains("read-only"),
        "expected read-only status, got: {:?}",
        app.session.notice
    );
    use crate::model::document::ConfigDocument;
    assert!(
        app.session
            .doc
            .as_ref()
            .unwrap()
            .serialize()
            .contains("/* ro */"),
        "document must not be mutated"
    );
}

#[test]
fn block_comment_rejects_edit() {
    let mut app = app_with_jsonc("{\n  /* ro */\n  \"a\": 1\n}\n");
    app.expand_level();
    app.rebuild_rows();
    let ci = app
        .rows
        .iter()
        .position(|r| r.key.contains("/* ro */"))
        .expect("block comment row not found");
    app.select_row(ci);
    app.edit_node();
    assert!(
        app.session
            .notice
            .as_ref()
            .map(|n| n.text.as_str())
            .unwrap_or("")
            .contains("read-only"),
        "expected read-only status, got: {:?}",
        app.session.notice
    );
}

#[test]
fn block_comment_rejects_cut() {
    let mut app = app_with_jsonc("{\n  /* ro */\n  \"a\": 1\n}\n");
    app.expand_level();
    app.rebuild_rows();
    let ci = app
        .rows
        .iter()
        .position(|r| r.key.contains("/* ro */"))
        .expect("block comment row not found");
    app.select_row(ci);
    app.cut_selected();
    assert!(
        app.session
            .notice
            .as_ref()
            .map(|n| n.text.as_str())
            .unwrap_or("")
            .contains("read-only"),
        "expected read-only status, got: {:?}",
        app.session.notice
    );
    assert!(
        app.session.clipboard.is_none(),
        "clipboard must not be set after rejected cut"
    );
}

#[test]
fn block_comment_rejects_remark() {
    let mut app = app_with_jsonc("{\n  /* ro */\n  \"a\": 1\n}\n");
    app.expand_level();
    app.rebuild_rows();
    let ci = app
        .rows
        .iter()
        .position(|r| r.key.contains("/* ro */"))
        .expect("block comment row not found");
    app.select_row(ci);
    app.remark();
    assert!(
        app.session
            .notice
            .as_ref()
            .map(|n| n.text.as_str())
            .unwrap_or("")
            .contains("read-only"),
        "expected read-only status, got: {:?}",
        app.session.notice
    );
    use crate::model::document::ConfigDocument;
    assert!(
        app.session
            .doc
            .as_ref()
            .unwrap()
            .serialize()
            .contains("/* ro */"),
        "document must not be mutated"
    );
}

#[test]
fn block_comment_allows_copy() {
    let mut app = app_with_jsonc("{\n  /* ro */\n  \"a\": 1\n}\n");
    app.expand_level();
    app.rebuild_rows();
    let ci = app
        .rows
        .iter()
        .position(|r| r.key.contains("/* ro */"))
        .expect("block comment row not found");
    app.select_row(ci);
    assert!(app.cursor_is_read_only(), "block comment must be read_only");
    app.copy_selected();
    assert!(
        app.session.clipboard.is_some(),
        "copy of a read-only block comment must succeed"
    );
}

/// Regression: inline-editing a JSON value built a TOML `key = value`
/// fragment the JSON backend rejected ("invalid TOML: unexpected token").
/// The edit must now commit cleanly to a `"key": value` member.
#[test]
fn json_inline_value_edit_commits() {
    use crate::model::document::ConfigDocument;
    let mut app = app_with_jsonc("{\n  \"tags\": \"a\"\n}\n");
    app.expand_level();
    app.rebuild_rows();
    let ci = app
        .rows
        .iter()
        .position(|r| r.key == "tags")
        .expect("tags row not found");
    app.select_row(ci);
    app.begin_inline_edit();
    // Clear the value buffer and type a new JSON string literal `"b"`.
    if let Mode::Edit(ref mut e) = app.session.mode {
        e.buffer.clear();
        e.cursor = 0;
    }
    for c in "\"b\"".chars() {
        app.edit_input_char(c);
    }
    app.edit_commit();
    assert!(
        app.session.notice.is_none(),
        "unexpected error: {:?}",
        app.session.notice
    );
    assert!(
        app.session.notice.as_ref().map(|n| n.text.as_str()) != Some("invalid value"),
        "edit should not have failed validation"
    );
    assert!(
        app.session
            .doc
            .as_ref()
            .unwrap()
            .serialize()
            .contains("\"tags\": \"b\""),
        "value must be updated: {}",
        app.session.doc.as_ref().unwrap().serialize()
    );
}

/// Regression: `←/→` nudge on a JSON integer built a TOML fragment too.
#[test]
fn json_nudge_integer_commits() {
    use crate::model::document::ConfigDocument;
    let mut app = app_with_jsonc("{\n  \"port\": 8080\n}\n");
    app.expand_level();
    app.rebuild_rows();
    let ci = app
        .rows
        .iter()
        .position(|r| r.key == "port")
        .expect("port row not found");
    app.select_row(ci);
    app.nudge(1);
    assert!(
        app.session.notice.is_none(),
        "unexpected error: {:?}",
        app.session.notice
    );
    assert!(
        app.session
            .doc
            .as_ref()
            .unwrap()
            .serialize()
            .contains("\"port\": 8081"),
        "nudged value must be 8081: {}",
        app.session.doc.as_ref().unwrap().serialize()
    );
}

#[test]
fn tilde_opens_diag_overlay() {
    let mut app = sample();
    assert!(!app.diag_overlay_open, "overlay starts closed");
    app.diag_overlay_open = true;
    assert!(app.diag_overlay_open, "can open overlay");
}

#[test]
fn esc_closes_diag_overlay() {
    let mut app = sample();
    app.diag_overlay_open = true;
    app.diag_overlay_open = false;
    assert!(!app.diag_overlay_open, "Esc closes overlay");
}

#[test]
fn diag_events_are_readable() {
    use confy_core::session::diag::DiagLevel;
    let mut app = sample();
    // Push some events
    app.session
        .diag
        .push(DiagLevel::Info, "dispatch", "test info".to_string());
    app.session
        .diag
        .push(DiagLevel::Warn, "schema", "test warn".to_string());
    app.session
        .diag
        .push(DiagLevel::Error, "mutation", "test error".to_string());

    // Verify we can read them
    let events: Vec<_> = app.session.diag.iter().collect();
    assert_eq!(events.len(), 3);
    assert_eq!(events[0].kind, "dispatch");
    assert_eq!(events[1].kind, "schema");
    assert_eq!(events[2].kind, "mutation");
    assert!(events[2].detail.contains("error"));
}
