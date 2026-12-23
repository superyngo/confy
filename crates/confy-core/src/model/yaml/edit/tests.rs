use super::block::*;
use super::*;

use super::resolve::*;
use crate::model::document::{MutateError, Mutation, OnCollision};
use crate::model::node::Seg;

#[test]
fn move_node_past_root_leading_comment_lands_at_projection_slot() {
    // A leading ROOT-level `#` comment is projected as a root child but lives
    // OUTSIDE the top mapping, so the projection index space is one ahead of
    // the mapping's slot space. Moving `multiline_literal` (proj 1) to just
    // before the inter-entry `# section` (proj index 3) must land it there,
    // not after the comment (the offset must be applied).
    let src = "# 1\nmultiline_literal: \"x\"\nempty_string: \"\"\n# section\ndecimal: 42\n";
    let t = SyntaxNode::new_root(crate::model::yaml::parse::parse(src).unwrap());
    let out = super::apply(
        &t,
        Mutation::Move {
            sources: vec![vec![Seg::Key("multiline_literal".into())]],
            target: crate::model::document::Target {
                parent: vec![],
                index: 3,
            },
            on_collision: OnCollision::Cancel,
        },
    )
    .unwrap()
    .1;
    assert_eq!(
        out,
        "# 1\nempty_string: \"\"\nmultiline_literal: \"x\"\n# section\ndecimal: 42\n"
    );
}

#[test]
fn delete_removes_whole_merged_comment_block() {
    // A merged multi-line `#` block is ONE node — deleting it removes every
    // line, not just the first.
    let src = "# 1\n# 2\n# 3\nk: 1\n";
    let t = SyntaxNode::new_root(crate::model::yaml::parse::parse(src).unwrap());
    let out = super::apply(
        &t,
        Mutation::Delete {
            path: vec![Seg::Index(0)],
        },
    )
    .unwrap()
    .1;
    assert_eq!(out, "k: 1\n");
}

// ── Indent engine tests ───────────────────────────────────────────────────

#[test]
fn reindent_shifts_every_line() {
    assert_eq!(
        reindent("a: 1\nb:\n  c: 2\n", 0, 4),
        "    a: 1\n    b:\n      c: 2\n"
    );
    assert_eq!(reindent("    x: 1\n", 4, 0), "x: 1\n");
}

#[test]
fn reindent_preserves_block_scalar_body_relative_indent() {
    let frag = "note: |\n  line one\n  line two\n";
    assert_eq!(
        reindent(frag, 0, 2),
        "  note: |\n    line one\n    line two\n"
    );
}

// ── key_colon / item_key_name (depth-aware `: `) ──────────────────────────

#[test]
fn key_colon_ignores_quoted_colon_space() {
    // Real keyed entries.
    assert_eq!(key_colon("a: 1"), Some(1));
    assert_eq!(key_colon("flags:"), Some(5)); // trailing-colon block value
                                              // A quoted key holding `: ` keys on the whole quoted span.
    assert_eq!(key_colon(r#""a: b": v"#), Some(6));
    // A bare quoted scalar holding `: ` is NOT keyed.
    assert_eq!(key_colon(r#""a: b""#), None);
    assert_eq!(key_colon("'a: b'"), None);
    // A double-quoted value with `: ` after a real key still keys on the key.
    assert_eq!(key_colon(r#"k: "a: b""#), Some(1));
    // A `:` inside a flow collection is that collection's own member separator,
    // so a bare flow fragment is a *value*, not a member keyed `{x`.
    assert_eq!(key_colon("{x: 1}"), None);
    assert_eq!(key_colon("[{a: 1}, 2]"), None);
    assert_eq!(key_colon("k: {x: 1}"), Some(1));
}

#[test]
fn item_key_name_uses_whole_quoted_key() {
    assert_eq!(item_key_name("a: 1").as_deref(), Some("a"));
    assert_eq!(item_key_name(r#""a: b": v"#).as_deref(), Some("a: b"));
    assert_eq!(item_key_name(r#""a: b""#), None); // bare quoted scalar, no key
}

#[test]
fn parse_map_entry_fragment_rejects_bare_quoted_scalar() {
    // A bare quoted scalar holding `: ` must not parse as a keyed entry.
    assert!(parse_map_entry_fragment(r#""a: b""#).is_none());
    // A real entry whose value holds `: ` still parses.
    assert!(parse_map_entry_fragment(r#"k: "a: b""#).is_some());
}

// ── Quoted-key resolution (insert/delete/collision through quoted keys) ───

#[test]
fn insert_under_quoted_key_parent() {
    // `find_container` must descend through a quoted parent key.
    let src = "\"a b\":\n  x: 1\n";
    let out = apply_str(
        src,
        Mutation::Insert {
            target: crate::model::document::Target {
                parent: vec![Seg::Key("a b".into())],
                index: 1,
            },
            fragment: "y: 2".into(),
            on_collision: OnCollision::Cancel,
            suggested_key: None,
        },
    )
    .expect("insert under quoted-key parent");
    assert_eq!(out, "\"a b\":\n  x: 1\n  y: 2\n");
}

#[test]
fn insert_colliding_quoted_key_is_collision() {
    // `existing_map_keys` must see the decoded form of a quoted sibling key.
    let src = "\"a b\": 1\n";
    let res = apply_str(
        src,
        Mutation::Insert {
            target: crate::model::document::Target {
                parent: vec![],
                index: 1,
            },
            fragment: "\"a b\": 2".into(),
            on_collision: OnCollision::Cancel,
            suggested_key: None,
        },
    );
    assert!(matches!(res, Err(MutateError::Collision(_))));
}

#[test]
fn rename_onto_quoted_sibling_is_collision() {
    // The rename sibling check must compare decoded keys.
    let src = "\"a b\": 1\nc: 2\n";
    let res = apply_str(
        src,
        Mutation::Rename {
            path: vec![Seg::Key("c".into())],
            new_key: "a b".into(),
        },
    );
    assert!(matches!(res, Err(MutateError::Collision(_))));
}

// ── Opaque rejection test ─────────────────────────────────────────────────

#[test]
fn mutations_on_opaque_are_unsupported() {
    let src = "ref: *anchor\nk: 1\n";
    let s = parse_syntax(src);
    let m = Mutation::Delete {
        path: vec![Seg::Key("ref".into())],
    };
    assert!(matches!(apply(&s, m), Err(MutateError::Unsupported)));
}

// ── serialize_fragment tests ─────────────────────────────────────────────

#[test]
fn fragment_of_map_entry() {
    let s = parse_syntax("a: 1\nb: hello\n");
    assert_eq!(serialize_fragment(&s, &[Seg::Key("a".into())]), "a: 1");
    assert_eq!(serialize_fragment(&s, &[Seg::Key("b".into())]), "b: hello");
}

#[test]
fn fragment_of_seq_entry() {
    let s = parse_syntax("- 10\n- 20\n- 30\n");
    assert_eq!(serialize_fragment(&s, &[Seg::Index(1)]), "- 20");
}

#[test]
fn fragment_of_comment() {
    let s = parse_syntax("# hello\na: 1\n");
    // Comment is at index 0.
    assert_eq!(serialize_fragment(&s, &[Seg::Index(0)]), "# hello");
}

#[test]
fn fragment_of_flow_seq_element_is_the_element_not_the_collection() {
    // A flow-seq scalar element's `Target` is the whole FLOW_SEQ (every edit
    // needs the collection + an ordinal), so the fragment used to be the entire
    // `[ … ]` — a multiline edit of one element then nested the collection into
    // itself (`g: [[ 1, 2, 3 ], 2, 3 ]`), and copy over-captured the same way.
    let s = parse_syntax("g: [ 1, two, \"3 \" ]\n");
    let g = |i: usize| serialize_fragment(&s, &[Seg::Key("g".into()), Seg::Index(i)]);
    assert_eq!(g(0), "1");
    assert_eq!(g(1), "two", "the padding before `]` is not part of it");
    assert_eq!(g(2), "\"3 \"", "a quoted element keeps its inner space");
    assert_eq!(g(3), "", "out of range");
    // The collection itself still serializes whole.
    assert_eq!(
        serialize_fragment(&s, &[Seg::Key("g".into())]),
        "g: [ 1, two, \"3 \" ]"
    );
}

#[test]
fn fragment_of_flow_map_member_is_the_member() {
    let s = parse_syntax("f: { a: 1, b: 2 }\n");
    assert_eq!(
        serialize_fragment(&s, &[Seg::Key("f".into()), Seg::Key("b".into())]),
        "b: 2"
    );
}

#[test]
fn move_a_flow_seq_element_carries_only_that_element() {
    // `Move` captures its sources through the same `fragment_of`, so it used to
    // re-insert the whole `[ … ]` in the element's place.
    let out = apply_str(
        "g: [ 1, 2 ]\nh:\n  k: v\n",
        Mutation::Move {
            sources: vec![vec![Seg::Key("g".into()), Seg::Index(0)]],
            target: crate::model::document::Target {
                parent: vec![Seg::Key("h".into())],
                index: 1,
            },
            on_collision: OnCollision::Cancel,
        },
    )
    .expect("move a flow-seq element out into a block map");
    assert_eq!(out, "g: [ 2 ]\nh:\n  k: v\n  g_0: 1\n");
}

#[test]
fn a_nested_flow_collection_as_a_seq_element_is_addressable() {
    // A nested `{…}`/`[…]` used as a flow-seq element is an item like any
    // other: its target is the whole FLOW_SEQ and the path's trailing ordinal
    // names it (`flow_item_spans` counts nested collections in the same order
    // the projection does). Until the registration landed, the projection
    // indexed no target for it at all, so its fragment was empty and every
    // mutation returned NotFound.
    for (src, replaced, deleted) in [
        ("g: [ {x: 1}, 2 ]\n", "g: [ {x: 9}, 2 ]\n", "g: [ 2 ]\n"),
        ("g: [ [1, 2], 3 ]\n", "g: [ {x: 9}, 3 ]\n", "g: [ 3 ]\n"),
    ] {
        let s = parse_syntax(src);
        let p = vec![Seg::Key("g".into()), Seg::Index(0)];
        let frag = serialize_fragment(&s, &p);
        assert!(
            frag == "{x: 1}" || frag == "[1, 2]",
            "fragment for {src:?} should be the nested collection, got {frag:?}"
        );
        assert_eq!(
            apply_str(
                src,
                Mutation::Replace {
                    path: p.clone(),
                    fragment: "{x: 9}".into(),
                },
            )
            .expect("replace a nested flow element"),
            replaced
        );
        assert_eq!(
            apply_str(src, Mutation::Delete { path: p.clone() }).expect("delete it"),
            deleted
        );
        // A member reached *through* it stays precise.
        // (only the flow-map fixture has one)
        if frag.starts_with('{') {
            let mut inner = p.clone();
            inner.push(Seg::Key("x".into()));
            assert_eq!(
                apply_str(
                    src,
                    Mutation::Replace {
                        path: inner,
                        fragment: "x: 5".into(),
                    },
                )
                .expect("replace the nested member"),
                "g: [ {x: 5}, 2 ]\n"
            );
        }
        // The collection as a whole shares that target, so a kind switch on the
        // item must not retarget the parent sequence.
        let r = apply_str(
            src,
            Mutation::ConvertKind {
                path: p,
                target: crate::model::document::KindTarget::Block,
            },
        );
        assert!(
            matches!(r, Err(MutateError::Unsupported)),
            "block-expanding an in-flow item expected Unsupported, got {r:?}"
        );
    }
}

#[test]
fn fragment_of_unknown_path_is_empty() {
    let s = parse_syntax("a: 1\n");
    assert_eq!(serialize_fragment(&s, &[Seg::Key("nope".into())]), "");
}

// ── 5f: Rename ───────────────────────────────────────────────────────────

#[test]
fn rename_key_token_in_place() {
    let out = apply_str(
        "a: 1\n",
        Mutation::Rename {
            path: vec![Seg::Key("a".into())],
            new_key: "c".into(),
        },
    )
    .expect("rename should succeed");
    assert_eq!(out, "c: 1\n");
}

#[test]
fn rename_onto_existing_sibling_is_collision() {
    let r = apply_str(
        "a: 1\nb: 2\n",
        Mutation::Rename {
            path: vec![Seg::Key("a".into())],
            new_key: "b".into(),
        },
    );
    assert!(
        matches!(r, Err(MutateError::Collision(_))),
        "rename onto sibling expected Collision, got {r:?}"
    );
}

#[test]
fn rename_non_key_is_illegal() {
    let r = apply_str(
        "- 1\n- 2\n",
        Mutation::Rename {
            path: vec![Seg::Index(0)],
            new_key: "x".into(),
        },
    );
    assert!(
        matches!(r, Err(MutateError::Illegal(_))),
        "rename of seq element expected Illegal, got {r:?}"
    );
}

// ── 5g: Remark ───────────────────────────────────────────────────────────

#[test]
fn remark_entry_to_comment() {
    let out = apply_str(
        "a: 1\n",
        Mutation::Remark {
            path: vec![Seg::Key("a".into())],
        },
    )
    .expect("remark entry should succeed");
    assert_eq!(out, "# a: 1\n");
}

#[test]
fn remark_comment_to_entry() {
    let out = apply_str(
        "# a: 1\n",
        Mutation::Remark {
            path: vec![Seg::Index(0)],
        },
    )
    .expect("remark comment should succeed");
    assert_eq!(out, "a: 1\n");
}

#[test]
fn remark_two_entries_merge_then_uncomment_restores_both() {
    // Remarking consecutive entries merges their `#` lines into ONE
    // Comment node; un-remarking that node must restore BOTH entries.
    let out = apply_str(
        "a: 1\nb: 2\nc: 3\n",
        Mutation::Remark {
            path: vec![Seg::Key("b".into())],
        },
    )
    .unwrap();
    assert_eq!(out, "a: 1\n# b: 2\nc: 3\n");
    let out = apply_str(
        &out,
        Mutation::Remark {
            path: vec![Seg::Key("c".into())],
        },
    )
    .unwrap();
    assert_eq!(out, "a: 1\n# b: 2\n# c: 3\n");
    let back = apply_str(
        &out,
        Mutation::Remark {
            path: vec![Seg::Index(1)],
        },
    )
    .expect("merged comment block should un-comment");
    assert_eq!(back, "a: 1\nb: 2\nc: 3\n");
}

#[test]
fn remark_nested_pair_merge_then_uncomment_restores_both() {
    let out = apply_str(
        "srv:\n  host: a\n  port: 1\n",
        Mutation::Remark {
            path: vec![Seg::Key("srv".into()), Seg::Key("host".into())],
        },
    )
    .unwrap();
    assert_eq!(out, "srv:\n  # host: a\n  port: 1\n");
    let out = apply_str(
        &out,
        Mutation::Remark {
            path: vec![Seg::Key("srv".into()), Seg::Key("port".into())],
        },
    )
    .unwrap();
    assert_eq!(out, "srv:\n  # host: a\n  # port: 1\n");
    let back = apply_str(
        &out,
        Mutation::Remark {
            path: vec![Seg::Key("srv".into()), Seg::Index(0)],
        },
    )
    .expect("merged nested comment block should un-comment");
    assert_eq!(back, "srv:\n  host: a\n  port: 1\n");
}

#[test]
fn remark_seq_pair_merge_then_uncomment_restores_both() {
    let out = apply_str(
        "- a\n- b\n- c\n",
        Mutation::Remark {
            path: vec![Seg::Index(0)],
        },
    )
    .unwrap();
    assert_eq!(out, "# - a\n- b\n- c\n");
    let out = apply_str(
        &out,
        Mutation::Remark {
            path: vec![Seg::Index(1)],
        },
    )
    .unwrap();
    assert_eq!(out, "# - a\n# - b\n- c\n");
    let back = apply_str(
        &out,
        Mutation::Remark {
            path: vec![Seg::Index(0)],
        },
    )
    .expect("merged seq comment block should un-comment");
    assert_eq!(back, "- a\n- b\n- c\n");
}

#[test]
fn remark_nested_entry_preserves_indent() {
    let src = "srv:\n  host: a\n  port: 80\n";
    let out = apply_str(
        src,
        Mutation::Remark {
            path: vec![Seg::Key("srv".into()), Seg::Key("host".into())],
        },
    )
    .expect("remark nested entry");
    assert_eq!(out, "srv:\n  # host: a\n  port: 80\n");
}

#[test]
fn remark_duplicate_sequence_element_targets_the_right_one() {
    // Two identical elements: remarking index 2 must comment the THIRD,
    // not the first (identity-based position, not text match).
    let src = "- x\n- y\n- x\n";
    let out = apply_str(
        src,
        Mutation::Remark {
            path: vec![Seg::Index(2)],
        },
    )
    .expect("remark dup element");
    assert_eq!(out, "- x\n- y\n# - x\n");
}

#[test]
fn edit_comment_duplicate_first_line_targets_the_right_block() {
    // Two comment blocks share the first line `# TODO`; a blank line breaks
    // them into two projected Comment nodes (Index 0 and 1). Editing the
    // SECOND must rewrite that block, leaving the first untouched.
    let src = "# TODO\n# a\n\n# TODO\n# b\nk: 1\n";
    let out = apply_str(
        src,
        Mutation::EditComment {
            path: vec![Seg::Index(1)],
            text: "# DONE".into(),
        },
    )
    .expect("edit second dup-first-line block");
    assert!(
        out.starts_with("# TODO\n# a\n") && out.contains("# DONE") && !out.contains("# b"),
        "expected first block intact and second→# DONE, got {out:?}"
    );
}

// ── 5h: EditComment ──────────────────────────────────────────────────────

#[test]
fn edit_comment_rewrites_block() {
    let out = apply_str(
        "# old\n",
        Mutation::EditComment {
            path: vec![Seg::Index(0)],
            text: "# new".into(),
        },
    )
    .expect("edit comment should succeed");
    assert_eq!(out, "# new\n");
}

#[test]
fn edit_leading_comment_preserves_body() {
    // Regression: a leading comment is a direct ROOT child sitting beside the
    // top MAPPING. The old slot-item rebuild overwrote ROOT's whole span and
    // dropped the mapping (total data loss). The body must survive.
    let src = "# header\ntitle: demo\nport: 8080\n";
    let out = apply_str(
        src,
        Mutation::EditComment {
            path: vec![Seg::Index(0)],
            text: "# header EDITED".into(),
        },
    )
    .expect("edit leading comment should succeed");
    assert_eq!(out, "# header EDITED\ntitle: demo\nport: 8080\n");
}

#[test]
fn remark_leading_comment_preserves_body() {
    // Same ROOT-sibling hazard for the remark (comment→entry) path.
    let src = "# title: old\nport: 8080\n";
    let out = apply_str(
        src,
        Mutation::Remark {
            path: vec![Seg::Index(0)],
        },
    )
    .expect("remark leading comment should succeed");
    assert_eq!(out, "title: old\nport: 8080\n");
}

#[test]
fn edit_comment_non_hash_rejected() {
    let r = apply_str(
        "# old\n",
        Mutation::EditComment {
            path: vec![Seg::Index(0)],
            text: "not a comment".into(),
        },
    );
    assert!(
        matches!(r, Err(MutateError::Fragment(_))),
        "non-# text expected Fragment, got {r:?}"
    );
}

// ── 5i: InsertComment ────────────────────────────────────────────────────

#[test]
fn insert_comment_at_front() {
    use crate::model::document::Target;
    let out = apply_str(
        "a: 1\n",
        Mutation::InsertComment {
            target: Target {
                parent: vec![],
                index: 0,
            },
            text: "# note".into(),
        },
    )
    .expect("insert comment should succeed");
    assert_eq!(out, "# note\na: 1\n");
}

#[test]
fn insert_member_after_leading_comment_is_not_mangled() {
    // A pre-existing standalone comment must keep its newline through the
    // edit (regression for run-together lines).
    use crate::model::document::{OnCollision, Target};
    let out = apply_str(
        "# header\na: 1\n",
        Mutation::Insert {
            target: Target {
                parent: vec![],
                index: 2,
            },
            fragment: "b: 2\n".into(),
            on_collision: OnCollision::Cancel,
            suggested_key: None,
        },
    )
    .expect("insert after leading comment");
    assert_eq!(out, "# header\na: 1\nb: 2\n");
}

#[test]
fn insert_comment_non_hash_rejected() {
    use crate::model::document::Target;
    let r = apply_str(
        "a: 1\n",
        Mutation::InsertComment {
            target: Target {
                parent: vec![],
                index: 0,
            },
            text: "nope".into(),
        },
    );
    assert!(
        matches!(r, Err(MutateError::Fragment(_))),
        "non-# text expected Fragment, got {r:?}"
    );
}

#[test]
fn insert_comment_into_a_flow_collection_is_rejected() {
    // A one-line flow collection holds no standalone comment. Before this
    // guard the rebuild emitted the comment *instead of* the collection and
    // reported success -- `g: [ 1, 2 ]` became `g: # c` (data loss).
    use crate::model::document::Target;
    for (src, parent) in [
        ("g: [ 1, 2 ]\nz: 3\n", vec![Seg::Key("g".into())]),
        ("g: { a: 1, b: 2 }\nz: 3\n", vec![Seg::Key("g".into())]),
        (
            "g: [ {x: 1}, 2 ]\n",
            vec![Seg::Key("g".into()), Seg::Index(0)],
        ),
    ] {
        let r = apply_str(
            src,
            Mutation::InsertComment {
                target: Target {
                    parent: parent.clone(),
                    index: 1,
                },
                text: "# c".into(),
            },
        );
        assert!(
            matches!(r, Err(MutateError::Unsupported)),
            "{src} expected Unsupported, got {r:?}"
        );
    }
    // A *block* sequence still takes one.
    let out = apply_str(
        "g:\n  - 1\n  - 2\n",
        Mutation::InsertComment {
            target: Target {
                parent: vec![Seg::Key("g".into())],
                index: 1,
            },
            text: "# c".into(),
        },
    )
    .expect("block seq holds a comment");
    assert_eq!(out, "g:\n  - 1\n  # c\n  - 2\n");
}

// ── 5c: Replace ─────────────────────────────────────────────────────────

#[test]
fn replace_inline_scalar_value() {
    let out = apply_str(
        "k: 1\n",
        Mutation::Replace {
            path: vec![Seg::Key("k".into())],
            fragment: "k: 2".into(),
        },
    )
    .expect("replace should succeed");
    assert_eq!(out, "k: 2\n");
}

#[test]
fn replace_map_entry_applies_edited_trailing_comment() {
    // YAML's whole-entry Replace already carries through an edited
    // comment (unlike TOML/JSON's value-only splice) — this guards that
    // existing correct behavior against regression.
    let out = apply_str(
        "port: 8080  # http\n",
        Mutation::Replace {
            path: vec![Seg::Key("port".into())],
            fragment: "port: 9090  # https".into(),
        },
    )
    .expect("replace should succeed");
    assert!(out.contains("# https"), "edited comment applied: {out}");
    assert!(!out.contains("# http\n"), "old comment replaced: {out}");
}

#[test]
fn replace_block_mapping_value() {
    // Replace `host: a` inside `srv:` with `host: b`.
    let src = "srv:\n  host: a\n  port: 80\n";
    let out = apply_str(
        src,
        Mutation::Replace {
            path: vec![Seg::Key("srv".into()), Seg::Key("host".into())],
            fragment: "host: b".into(),
        },
    )
    .expect("replace should succeed");
    assert_eq!(out, "srv:\n  host: b\n  port: 80\n");
}

#[test]
fn replace_block_seq_entry_with_own_fragment() {
    // Regression ($EDITOR on a block sequence): the entry's serialized
    // fragment is `flags:\n  - a\n  - b` — its first line ends with `:`
    // (no `: `), which the old keyed-fragment guard missed, sending it down
    // the bare-value path and failing to reparse. Re-applying it must be a
    // lossless no-op and keep the trailing sibling.
    let src = "flags:\n  - a\n  - b\nafter: 1\n";
    let out = apply_str(
        src,
        Mutation::Replace {
            path: vec![Seg::Key("flags".into())],
            fragment: "flags:\n  - a\n  - b".into(),
        },
    )
    .expect("block-seq replace should succeed");
    assert_eq!(out, src);
}

#[test]
fn replace_block_map_entry_with_own_fragment() {
    let src = "server:\n  host: a\n  port: 1\nafter: 1\n";
    let out = apply_str(
        src,
        Mutation::Replace {
            path: vec![Seg::Key("server".into())],
            fragment: "server:\n  host: a\n  port: 1".into(),
        },
    )
    .expect("block-map replace should succeed");
    assert_eq!(out, src);
}

#[test]
fn replace_whole_document_valid() {
    let out = apply_str(
        "a: 1\n",
        Mutation::Replace {
            path: vec![],
            fragment: "b: 2\n".into(),
        },
    )
    .expect("whole-doc replace should succeed");
    assert_eq!(out, "b: 2\n");
}

#[test]
fn replace_whole_document_multi_doc_rejected() {
    let r = apply_str(
        "a: 1\n",
        Mutation::Replace {
            path: vec![],
            fragment: "---\na: 1\n---\nb: 2\n".into(),
        },
    );
    assert!(
        matches!(r, Err(MutateError::Fragment(_))),
        "multi-doc replace should be Fragment error, got {r:?}"
    );
}

#[test]
fn replace_over_opaque_value_is_unsupported() {
    // `ref: *anchor` projects as a read-only MapEntry (opaque value);
    // Replace must reject it, leaving the doc untouched.
    let r = apply_str(
        "ref: *anchor\nk: 1\n",
        Mutation::Replace {
            path: vec![Seg::Key("ref".into())],
            fragment: "ref: 5".into(),
        },
    );
    assert!(
        matches!(r, Err(MutateError::Unsupported)),
        "replace over opaque value expected Unsupported, got {r:?}"
    );
}

// ── 5d: Delete ─────────────────────────────────────────────────────────

#[test]
fn delete_middle_element_of_sequence() {
    let src = "- 10\n- 20\n- 30\n";
    let out = apply_str(
        src,
        Mutation::Delete {
            path: vec![Seg::Index(1)],
        },
    )
    .expect("delete middle element should succeed");
    assert_eq!(out, "- 10\n- 30\n");
}

#[test]
fn delete_flow_seq_element_keeps_siblings() {
    // Regression (#2): deleting one element of a `[A/F]` flow seq must keep the
    // other elements and the key, not wipe the whole sequence to null.
    let out = apply_str(
        "a: [1, 2, 3]\nb: 9\n",
        Mutation::Delete {
            path: vec![Seg::Key("a".into()), Seg::Index(1)],
        },
    )
    .expect("delete flow-seq element should succeed");
    assert_eq!(out, "a: [1, 3]\nb: 9\n");
}

#[test]
fn delete_only_flow_seq_element_leaves_empty_seq() {
    let out = apply_str(
        "a: [1]\n",
        Mutation::Delete {
            path: vec![Seg::Key("a".into()), Seg::Index(0)],
        },
    )
    .expect("delete last flow-seq element should succeed");
    assert_eq!(out, "a: []\n");
}

#[test]
fn insert_member_into_flow_map_nested_in_flow_seq() {
    // Item 2d.2: a `[T/F]` inside an `[A/F]` is addressable; inserting a member
    // descends through the flow seq by index and rebuilds the `{…}` inline.
    use crate::model::document::{OnCollision, Target};
    let out = apply_str(
        "a: [{x: 1}, {y: 2}]\n",
        Mutation::Insert {
            target: Target {
                parent: vec![Seg::Key("a".into()), Seg::Index(0)],
                index: 1,
            },
            fragment: "z: 9\n".into(),
            on_collision: OnCollision::Cancel,
            suggested_key: None,
        },
    )
    .expect("insert into flow-map nested in flow-seq should succeed");
    assert_eq!(out, "a: [{x: 1, z: 9}, {y: 2}]\n");
}

#[test]
fn replace_flow_seq_element_inline() {
    let out = apply_str(
        "a: [1, 2, 3]\n",
        Mutation::Replace {
            path: vec![Seg::Key("a".into()), Seg::Index(1)],
            fragment: "20".into(),
        },
    )
    .expect("replace flow-seq element should succeed");
    assert_eq!(out, "a: [1, 20, 3]\n");
}

#[test]
fn delete_map_entry_with_nested_children() {
    let src = "srv:\n  host: a\n  port: 80\nother: x\n";
    let out = apply_str(
        src,
        Mutation::Delete {
            path: vec![Seg::Key("srv".into())],
        },
    )
    .expect("delete entry with nested children");
    assert_eq!(out, "other: x\n");
}

#[test]
fn delete_standalone_comment() {
    let src = "# hello\na: 1\n";
    let out = apply_str(
        src,
        Mutation::Delete {
            path: vec![Seg::Index(0)],
        },
    )
    .expect("delete comment should succeed");
    assert_eq!(out, "a: 1\n");
}

// ── 5e: Insert ─────────────────────────────────────────────────────────

#[test]
fn insert_member_at_end_of_mapping() {
    use crate::model::document::{OnCollision, Target};
    let out = apply_str(
        "a: 1\n",
        Mutation::Insert {
            target: Target {
                parent: vec![],
                index: 1,
            },
            fragment: "b: 2\n".into(),
            on_collision: OnCollision::Cancel,
            suggested_key: None,
        },
    )
    .expect("insert member at end");
    assert_eq!(out, "a: 1\nb: 2\n");
}

#[test]
fn insert_member_into_truly_empty_document_synthesizes_a_root_mapping() {
    // No top-level MAPPING/SEQUENCE exists yet for `find_container` to find
    // (regression: this used to fail the whole insert with `NotFound`,
    // surfacing as "path not found" on Add for a blank YAML file).
    use crate::model::document::{OnCollision, Target};
    let out = apply_str(
        "",
        Mutation::Insert {
            target: Target {
                parent: vec![],
                index: 0,
            },
            fragment: "new_field: \"\"\n".into(),
            on_collision: OnCollision::Cancel,
            suggested_key: None,
        },
    )
    .expect("insert into an empty document");
    assert_eq!(out, "new_field: \"\"\n");
}

#[test]
fn insert_member_into_comment_only_document_keeps_the_comment() {
    use crate::model::document::{OnCollision, Target};
    let out = apply_str(
        "# just a comment\n",
        Mutation::Insert {
            target: Target {
                parent: vec![],
                index: 0,
            },
            fragment: "new_field: \"\"\n".into(),
            on_collision: OnCollision::Cancel,
            suggested_key: None,
        },
    )
    .expect("insert into a comment-only document");
    assert_eq!(out, "# just a comment\nnew_field: \"\"\n");
}

#[test]
fn insert_sequence_element_into_empty_document_synthesizes_a_root_sequence() {
    use crate::model::document::{OnCollision, Target};
    let out = apply_str(
        "",
        Mutation::Insert {
            target: Target {
                parent: vec![],
                index: 0,
            },
            fragment: "- 1\n".into(),
            on_collision: OnCollision::Cancel,
            suggested_key: None,
        },
    )
    .expect("insert seq element into an empty document");
    assert_eq!(out, "- 1\n");
}

#[test]
fn insert_at_a_nonexistent_nested_parent_in_an_empty_document_still_errors() {
    // Only the *root* parent gets the empty-document synthesis fallback —
    // a deeper path with nothing to walk into must still report NotFound.
    use crate::model::document::{OnCollision, Target};
    let res = apply_str(
        "",
        Mutation::Insert {
            target: Target {
                parent: vec![Seg::Key("missing".into())],
                index: 0,
            },
            fragment: "x: 1\n".into(),
            on_collision: OnCollision::Cancel,
            suggested_key: None,
        },
    );
    assert!(matches!(res, Err(MutateError::NotFound)));
}

#[test]
fn insert_keyed_fragment_into_sequence() {
    use crate::model::document::{OnCollision, Target};
    let out = apply_str(
        "- 1\n- 2\n",
        Mutation::Insert {
            target: Target {
                parent: vec![],
                index: 1,
            },
            fragment: "b: 2\n".into(),
            on_collision: OnCollision::Cancel,
            suggested_key: None,
        },
    )
    .expect("insert keyed fragment into sequence");
    // Keyed fragment into a sequence → becomes a sequence element `- b: 2`
    assert!(
        out.contains("- b: 2"),
        "expected '- b: 2' in output: {out:?}"
    );
}

#[test]
fn insert_bare_value_into_mapping_gets_placeholder_key() {
    use crate::model::document::{OnCollision, Target};
    let out = apply_str(
        "a: 1\n",
        Mutation::Insert {
            target: Target {
                parent: vec![],
                index: 1,
            },
            fragment: "5".into(),
            on_collision: OnCollision::Cancel,
            suggested_key: None,
        },
    )
    .expect("insert bare value into mapping");
    assert!(
        out.contains("placeholder"),
        "expected 'placeholder' key in output: {out:?}"
    );
}

#[test]
fn insert_bare_value_into_mapping_with_suggested_key() {
    // Copy-paste path: an explicit suggested key names the synthesized
    // entry instead of the generic `placeholder` (block mapping).
    use crate::model::document::{OnCollision, Target};
    let out = apply_str(
        "a: 1\n",
        Mutation::Insert {
            target: Target {
                parent: vec![],
                index: 1,
            },
            fragment: "5".into(),
            on_collision: OnCollision::Cancel,
            suggested_key: Some("num".into()),
        },
    )
    .expect("insert bare value with suggested key");
    assert_eq!(out, "a: 1\nnum: 5\n");
}

#[test]
fn insert_bare_value_into_flow_map_with_suggested_key() {
    // Same via an inline flow map — `insert_flow`'s bare-value synthesis
    // honors the suggestion too, not just the block-mapping one.
    use crate::model::document::{OnCollision, Target};
    let out = apply_str(
        "pt: {x: 1}\n",
        Mutation::Insert {
            target: Target {
                parent: vec![Seg::Key("pt".into())],
                index: 1,
            },
            fragment: "9".into(),
            on_collision: OnCollision::Cancel,
            suggested_key: Some("arr_1".into()),
        },
    )
    .expect("insert bare value into flow map with suggested key");
    assert_eq!(out, "pt: {x: 1, arr_1: 9}\n");
}

// ── 5j: Move ─────────────────────────────────────────────────────────────

#[test]
fn move_block_entry_between_mappings_reindents() {
    // Move `a.x` into `b` (depth 2). It should reindent under `b` and be
    // gone from `a`.
    let src = "a:\n  x: 1\nb:\n  y: 2\n";
    let out = apply_str(
        src,
        Mutation::Move {
            sources: vec![vec![Seg::Key("a".into()), Seg::Key("x".into())]],
            target: crate::model::document::Target {
                parent: vec![Seg::Key("b".into())],
                index: 1,
            },
            on_collision: OnCollision::Cancel,
        },
    )
    .expect("move block entry between mappings");
    assert_eq!(out, "a:\nb:\n  y: 2\n  x: 1\n");
}

#[test]
fn move_entry_down_before_trailing_comment() {
    // `a` moved to just after `b` must land BEFORE the trailing `# c`
    // comment (slot index 2), not after it.
    let src = "a: 1\nb: 2\n# c\n";
    let out = apply_str(
        src,
        Mutation::Move {
            sources: vec![vec![Seg::Key("a".into())]],
            target: crate::model::document::Target {
                parent: vec![],
                index: 2,
            },
            on_collision: OnCollision::Cancel,
        },
    )
    .expect("move entry before trailing comment");
    assert_eq!(out, "b: 2\na: 1\n# c\n");
}

#[test]
fn move_sequence_element() {
    // Move index 0 to the end. target.index is a pre-deletion ordinal, so
    // "after the last (index-2) element" is ordinal 3; after deleting index
    // 0 the decrement + min(len) clamp lands it at the tail.
    let src = "- 1\n- 2\n- 3\n";
    let out = apply_str(
        src,
        Mutation::Move {
            sources: vec![vec![Seg::Index(0)]],
            target: crate::model::document::Target {
                parent: vec![],
                index: 3,
            },
            on_collision: OnCollision::Cancel,
        },
    )
    .expect("move sequence element to end");
    assert_eq!(out, "- 2\n- 3\n- 1\n");
}

#[test]
fn move_sequence_element_low_to_middle_ordinal() {
    // target.index is a pre-deletion ordinal: move index 0 to ordinal 2
    // ("after the original index-1 element"). After deleting index 0 the
    // slots shift down, so the moved element must land at post-deletion
    // index 1 — between the survivors, not appended.
    let src = "- 10\n- 20\n- 30\n- 40\n";
    let out = apply_str(
        src,
        Mutation::Move {
            sources: vec![vec![Seg::Index(0)]],
            target: crate::model::document::Target {
                parent: vec![],
                index: 2,
            },
            on_collision: OnCollision::Cancel,
        },
    )
    .expect("move low index to middle ordinal");
    assert_eq!(out, "- 20\n- 10\n- 30\n- 40\n");
}

#[test]
fn move_array_scalar_into_mapping_synthesizes_array_key() {
    // A bare scalar leaving a keyed array carries no key of its own; the
    // synthesized mapping key is source-derived `<arrayKey>_<index>`
    // instead of the generic `placeholder`.
    let src = "arr:\n  - 10\n  - 20\n  - 30\ndest:\n  x: 1\n";
    let out = apply_str(
        src,
        Mutation::Move {
            sources: vec![vec![Seg::Key("arr".into()), Seg::Index(1)]],
            target: crate::model::document::Target {
                parent: vec![Seg::Key("dest".into())],
                index: 1,
            },
            on_collision: OnCollision::Cancel,
        },
    )
    .expect("move array scalar into mapping");
    assert_eq!(out, "arr:\n  - 10\n  - 30\ndest:\n  x: 1\n  arr_1: 20\n");
}

#[test]
fn move_array_scalar_onto_colliding_key_auto_renames() {
    // `<arrayKey>_<index>` follows the placeholder collision policy: a
    // taken name silently auto-suffixes (`arr_1_2`), never prompts.
    let src = "arr:\n  - 10\n  - 20\ndest:\n  arr_1: existing\n";
    let out = apply_str(
        src,
        Mutation::Move {
            sources: vec![vec![Seg::Key("arr".into()), Seg::Index(1)]],
            target: crate::model::document::Target {
                parent: vec![Seg::Key("dest".into())],
                index: 1,
            },
            on_collision: OnCollision::Rename,
        },
    )
    .expect("move array scalar onto colliding key");
    assert_eq!(
        out,
        "arr:\n  - 10\ndest:\n  arr_1: existing\n  arr_1_2: 20\n"
    );
}

#[test]
fn move_nested_unkeyed_array_scalar_keeps_placeholder() {
    // An element of a nested array has no array key to derive a
    // suggestion from — the generic `placeholder` is kept.
    let src = "data:\n  - - 1\n    - 2\ndest:\n  x: 1\n";
    let out = apply_str(
        src,
        Mutation::Move {
            sources: vec![vec![Seg::Key("data".into()), Seg::Index(0), Seg::Index(1)]],
            target: crate::model::document::Target {
                parent: vec![Seg::Key("dest".into())],
                index: 1,
            },
            on_collision: OnCollision::Cancel,
        },
    )
    .expect("move nested array scalar into mapping");
    assert_eq!(out, "data:\n  - - 1\ndest:\n  x: 1\n  placeholder: 2\n");
}

#[test]
fn move_array_mapping_element_unpacks_and_keeps_own_key() {
    // An array-of-mappings element is keyed once its `- ` is stripped, so
    // the suggested `<arrayKey>_<index>` must be ignored — the fragment's
    // own key wins (regression: seq→mapping unpacking is unchanged).
    let src = "arr:\n  - k: v\ndest:\n  x: 1\n";
    let out = apply_str(
        src,
        Mutation::Move {
            sources: vec![vec![Seg::Key("arr".into()), Seg::Index(0)]],
            target: crate::model::document::Target {
                parent: vec![Seg::Key("dest".into())],
                index: 1,
            },
            on_collision: OnCollision::Cancel,
        },
    )
    .expect("move array mapping element into mapping");
    assert_eq!(out, "arr:\ndest:\n  x: 1\n  k: v\n");
}

#[test]
fn move_source_opaque_is_unsupported() {
    // `ref: *anchor` is a read-only (opaque-valued) entry; moving it rejects
    // and leaves the doc untouched.
    let r = apply_str(
        "ref: *anchor\nk: 1\n",
        Mutation::Move {
            sources: vec![vec![Seg::Key("ref".into())]],
            target: crate::model::document::Target {
                parent: vec![],
                index: 2,
            },
            on_collision: OnCollision::Cancel,
        },
    );
    assert!(
        matches!(r, Err(MutateError::Unsupported)),
        "move of opaque-valued entry expected Unsupported, got {r:?}"
    );
}

#[test]
fn move_empty_sources_is_noop() {
    let out = apply_str(
        "a: 1\n",
        Mutation::Move {
            sources: vec![],
            target: crate::model::document::Target {
                parent: vec![],
                index: 0,
            },
            on_collision: OnCollision::Cancel,
        },
    )
    .expect("empty move is a no-op");
    assert_eq!(out, "a: 1\n");
}

// ── 6: ConvertKind ───────────────────────────────────────────────────────

use crate::model::document::KindTarget;

fn convert(src: &str, path: Vec<Seg>, target: KindTarget) -> Result<String, MutateError> {
    apply_str(src, Mutation::ConvertKind { path, target })
}

#[test]
fn convert_block_map_to_flow() {
    let out = convert(
        "a:\n  x: 1\n  y: 2\n",
        vec![Seg::Key("a".into())],
        KindTarget::Flow,
    )
    .expect("block→flow");
    assert_eq!(out, "a: {x: 1, y: 2}\n");
}

// A plain block-style value containing a flow indicator (`,{}[]`) can't be
// silently collapsed into `{…}`/`[…]` — unquoted, YAML's flow grammar
// treats the comma as a member separator, which would silently truncate
// the value and spawn a bogus sibling key from the remainder on reparse.
// Reject the whole conversion instead of quietly reformatting the member
// to a quoted style behind the user's back; they quote it first and retry.
#[test]
fn convert_block_map_to_flow_rejects_plain_value_with_comma() {
    let err = convert(
        "about:\n  name: confy\n  pitch: Three dialects, one tree\n",
        vec![Seg::Key("about".into())],
        KindTarget::Flow,
    )
    .expect_err("block→flow with an unquoted comma must be rejected");
    assert!(
        matches!(&err, MutateError::Illegal(msg) if msg.contains("pitch") && msg.contains("quote it first")),
        "unexpected error: {err:?}"
    );
}

#[test]
fn convert_block_seq_to_flow_rejects_plain_element_with_comma() {
    let err = convert(
        "a:\n  - one, two\n  - three\n",
        vec![Seg::Key("a".into())],
        KindTarget::Flow,
    )
    .expect_err("block seq→flow with an unquoted comma must be rejected");
    assert!(
        matches!(&err, MutateError::Illegal(msg) if msg.contains("quote it first")),
        "unexpected error: {err:?}"
    );
}

#[test]
fn convert_block_map_to_flow_rejects_plain_value_with_braces() {
    // A leading `{` is real flow-map syntax even in block context (handled
    // by the existing nested-flow-collection path); this covers a brace
    // *inside* an otherwise-plain string, which block context allows but
    // flow context does not.
    let err = convert(
        "a:\n  x: has {curly} braces\n",
        vec![Seg::Key("a".into())],
        KindTarget::Flow,
    )
    .expect_err("block→flow with an unquoted brace must be rejected");
    assert!(
        matches!(&err, MutateError::Illegal(msg) if msg.contains("quote it first")),
        "unexpected error: {err:?}"
    );
}

#[test]
fn convert_block_map_to_flow_leaves_already_quoted_value_untouched() {
    let out = convert(
        "about:\n  pitch: \"Three dialects, one tree\"\n  ok: 1\n",
        vec![Seg::Key("about".into())],
        KindTarget::Flow,
    )
    .expect("block→flow: an already-quoted value doesn't need rejecting");
    assert_eq!(out, "about: {pitch: \"Three dialects, one tree\", ok: 1}\n");
}

#[test]
fn convert_block_to_flow_rejects_literal_block_scalar_with_specific_message() {
    let err = convert(
        "a:\n  x: |\n    line1\n    line2\n",
        vec![Seg::Key("a".into())],
        KindTarget::Flow,
    )
    .expect_err("literal block scalar can't collapse to flow");
    assert!(
        matches!(&err, MutateError::Illegal(msg) if msg.contains("literal") && msg.contains("folded")),
        "unexpected error: {err:?}"
    );
}

#[test]
fn convert_block_to_flow_rejects_folded_block_scalar_with_specific_message() {
    let err = convert(
        "a:\n  x: >\n    line1\n    line2\n",
        vec![Seg::Key("a".into())],
        KindTarget::Flow,
    )
    .expect_err("folded block scalar can't collapse to flow");
    assert!(
        matches!(&err, MutateError::Illegal(msg) if msg.contains("literal") && msg.contains("folded")),
        "unexpected error: {err:?}"
    );
}

#[test]
fn convert_block_to_flow_rejects_comment_with_specific_message() {
    let err = convert(
        "a:\n  x: 1\n  # note\n  y: 2\n",
        vec![Seg::Key("a".into())],
        KindTarget::Flow,
    )
    .expect_err("a comment can't collapse to flow");
    assert!(
        matches!(&err, MutateError::Illegal(msg) if msg.contains("comment") && !msg.contains("block scalar")),
        "unexpected error: {err:?}"
    );
}

// Item 2: a quoted string *inside* a flow collection that contains a flow
// indicator can't become Plain either — same corruption, reached via the
// per-scalar `K` switch instead of the container-level Block→Flow switch.
#[test]
fn convert_string_plain_rejects_flow_member_with_comma() {
    let err = convert(
        "about: {pitch: \"Three dialects, one tree\"}\n",
        vec![Seg::Key("about".into()), Seg::Key("pitch".into())],
        KindTarget::StringPlain,
    )
    .expect_err("flow member with a comma can't become plain");
    assert!(matches!(err, MutateError::Illegal(_)));
}

#[test]
fn kind_options_hides_plain_for_flow_member_with_comma() {
    use crate::model::document::ConfigDocument;
    let doc = crate::model::yaml::doc::YamlDocument::from_str(
        "about: {pitch: \"Three dialects, one tree\", ok: \"fine\"}\n",
    )
    .unwrap();
    let unsafe_opts = doc.kind_options(&[Seg::Key("about".into()), Seg::Key("pitch".into())]);
    assert!(
        !unsafe_opts
            .iter()
            .any(|(_, t)| *t == KindTarget::StringPlain),
        "Plain must not be offered for a flow member containing a comma: {unsafe_opts:?}"
    );
    // A flow member without a flow-unsafe character still offers Plain.
    let safe_opts = doc.kind_options(&[Seg::Key("about".into()), Seg::Key("ok".into())]);
    assert!(
        safe_opts.iter().any(|(_, t)| *t == KindTarget::StringPlain),
        "Plain should still be offered for a flow-safe quoted member: {safe_opts:?}"
    );
}

#[test]
fn convert_flow_map_to_block() {
    let out = convert(
        "a: {x: 1, y: 2}\n",
        vec![Seg::Key("a".into())],
        KindTarget::Block,
    )
    .expect("flow→block");
    assert_eq!(out, "a:\n  x: 1\n  y: 2\n");
}

#[test]
fn convert_block_seq_to_flow() {
    let out = convert(
        "a:\n  - 1\n  - 2\n",
        vec![Seg::Key("a".into())],
        KindTarget::Flow,
    )
    .expect("block seq→flow");
    assert_eq!(out, "a: [1, 2]\n");
}

#[test]
fn convert_flow_seq_to_block() {
    let out = convert("a: [1, 2]\n", vec![Seg::Key("a".into())], KindTarget::Block)
        .expect("flow seq→block");
    assert_eq!(out, "a:\n  - 1\n  - 2\n");
}

#[test]
fn convert_flow_seq_of_flow_maps_to_block() {
    // Item 2d.1: an `[A/F]` nested with `[T/F]` elements expands to block,
    // keeping each inner flow map verbatim (symmetric with the forward path).
    let out = convert(
        "a: [{x: 1}, {y: 2}]\n",
        vec![Seg::Key("a".into())],
        KindTarget::Block,
    )
    .expect("flow seq of flow maps → block");
    assert_eq!(out, "a:\n  - {x: 1}\n  - {y: 2}\n");
}

#[test]
fn convert_block_seq_of_flow_maps_to_flow_roundtrips() {
    // The inverse direction already worked; together they round-trip.
    let out = convert(
        "a:\n  - {x: 1}\n  - {y: 2}\n",
        vec![Seg::Key("a".into())],
        KindTarget::Flow,
    )
    .expect("block seq of flow maps → flow");
    assert_eq!(out, "a: [{x: 1}, {y: 2}]\n");
}

#[test]
fn set_trailing_comment_add_change_clear() {
    let p = || vec![Seg::Key("host".into())];
    let set = |c: Option<&str>| Mutation::SetTrailingComment {
        path: p(),
        comment: c.map(str::to_string),
    };
    // add
    assert_eq!(
        apply_str("host: x\n", set(Some("# bind"))).unwrap(),
        "host: x  # bind\n"
    );
    // change
    assert_eq!(
        apply_str("host: x  # old\n", set(Some("# new"))).unwrap(),
        "host: x  # new\n"
    );
    // clear
    assert_eq!(
        apply_str("host: x  # old\n", set(None)).unwrap(),
        "host: x\n"
    );
    // a `#` inside a quoted string is not the trailing comment
    assert_eq!(
        apply_str("host: \"a # b\"\n", set(Some("# note"))).unwrap(),
        "host: \"a # b\"  # note\n"
    );
}

#[test]
fn set_trailing_comment_on_block_seq_scalar_element() {
    // A block-sequence scalar element can gain/clear a trailing comment.
    let set = |src: &str, c: Option<&str>| {
        apply_str(
            src,
            Mutation::SetTrailingComment {
                path: vec![Seg::Key("flags".into()), Seg::Index(1)],
                comment: c.map(str::to_string),
            },
        )
    };
    assert_eq!(
        set("flags:\n  - a\n  - b\n", Some("# second")).unwrap(),
        "flags:\n  - a\n  - b  # second\n"
    );
    assert_eq!(
        set("flags:\n  - a\n  - b  # old\n", None).unwrap(),
        "flags:\n  - a\n  - b\n"
    );
}

#[test]
fn set_trailing_comment_on_block_map_parent() {
    // A branch (block-map parent key) gains/changes/clears a trailing comment
    // on its own `key:` line, leaving the nested block untouched.
    let set = |src: &str, c: Option<&str>| {
        apply_str(
            src,
            Mutation::SetTrailingComment {
                path: vec![Seg::Key("host".into())],
                comment: c.map(str::to_string),
            },
        )
    };
    assert_eq!(
        set("host:\n  x: 1\n", Some("# the host")).unwrap(),
        "host:  # the host\n  x: 1\n"
    );
    assert_eq!(
        set("host:  # old\n  x: 1\n", Some("# new")).unwrap(),
        "host:  # new\n  x: 1\n"
    );
    assert_eq!(
        set("host:  # old\n  x: 1\n", None).unwrap(),
        "host:\n  x: 1\n"
    );
    // A block sequence parent works too.
    assert_eq!(
        apply_str(
            "host:\n  - a\n",
            Mutation::SetTrailingComment {
                path: vec![Seg::Key("host".into())],
                comment: Some("# list".into()),
            },
        )
        .unwrap(),
        "host:  # list\n  - a\n"
    );
}

#[test]
fn set_trailing_comment_rejects_block_scalar() {
    // A multi-line block scalar (`|`) has no first-line comment slot.
    let r = apply_str(
        "doc: |\n  hello\n  world\n",
        Mutation::SetTrailingComment {
            path: vec![Seg::Key("doc".into())],
            comment: Some("# c".into()),
        },
    );
    assert!(matches!(r, Err(MutateError::Unsupported)), "got {r:?}");
}

#[test]
fn convert_flow_map_seq_element_to_block_is_compact() {
    // A seq element holding a flow map expands to the compact `- key: v`
    // form (first member on the dash line), not `-\n  key: v` which reads
    // as a stray blank line. (R5)
    let out = convert(
        "items:\n  - {name: a, age: 5}\n",
        vec![Seg::Key("items".into()), Seg::Index(0)],
        KindTarget::Block,
    )
    .expect("flow-map seq element→block");
    assert_eq!(out, "items:\n  - name: a\n    age: 5\n");
}

#[test]
fn convert_block_to_flow_with_comment_rejected() {
    let r = convert(
        "a:\n  # note\n  x: 1\n",
        vec![Seg::Key("a".into())],
        KindTarget::Flow,
    );
    assert!(
        matches!(r, Err(MutateError::Illegal(_))),
        "block→flow with comment expected Illegal, got {r:?}"
    );
}

#[test]
fn convert_string_single_to_double() {
    let out = convert(
        "k: 'hi'\n",
        vec![Seg::Key("k".into())],
        KindTarget::StringDouble,
    )
    .expect("single→double");
    assert_eq!(out, "k: \"hi\"\n");
}

#[test]
fn convert_string_double_to_single() {
    let out = convert(
        "k: \"hi\"\n",
        vec![Seg::Key("k".into())],
        KindTarget::StringSingle,
    )
    .expect("double→single");
    assert_eq!(out, "k: 'hi'\n");
}

#[test]
fn convert_string_single_to_plain() {
    let out = convert(
        "k: 'hi'\n",
        vec![Seg::Key("k".into())],
        KindTarget::StringPlain,
    )
    .expect("single→plain");
    assert_eq!(out, "k: hi\n");
}

#[test]
fn convert_string_plain_target_rejects_unsafe_content() {
    let r = convert(
        "k: ': bad'\n",
        vec![Seg::Key("k".into())],
        KindTarget::StringPlain,
    );
    assert!(
        matches!(r, Err(MutateError::Illegal(_))),
        "unsafe plain target expected Illegal, got {r:?}"
    );
}

#[test]
fn convert_string_single_quote_doubling() {
    let out = convert(
        "k: \"it's\"\n",
        vec![Seg::Key("k".into())],
        KindTarget::StringSingle,
    )
    .expect("double→single with apostrophe");
    assert_eq!(out, "k: 'it''s'\n");
}

#[test]
fn convert_string_to_literal_block() {
    let out = convert(
        "k: 'hi'\n",
        vec![Seg::Key("k".into())],
        KindTarget::StringLiteralBlock,
    )
    .expect("→literal block");
    assert_eq!(out, "k: |-\n  hi\n");
}

#[test]
fn convert_literal_block_to_double() {
    let out = convert(
        "k: |\n  hi\n",
        vec![Seg::Key("k".into())],
        KindTarget::StringDouble,
    )
    .expect("literal→double");
    assert_eq!(out, "k: \"hi\\n\"\n");
}

#[test]
fn convert_int_dec_to_hex() {
    let out = convert("k: 255\n", vec![Seg::Key("k".into())], KindTarget::IntHex).expect("dec→hex");
    assert_eq!(out, "k: 0xff\n");
}

#[test]
fn convert_int_hex_to_dec() {
    let out = convert(
        "k: 0xff\n",
        vec![Seg::Key("k".into())],
        KindTarget::IntDecimal,
    )
    .expect("hex→dec");
    assert_eq!(out, "k: 255\n");
}

#[test]
fn convert_int_dec_to_octal() {
    let out = convert("k: 8\n", vec![Seg::Key("k".into())], KindTarget::IntOctal).expect("dec→oct");
    assert_eq!(out, "k: 0o10\n");
}

#[test]
fn convert_int_negative_to_hex_rejected() {
    let r = convert("k: -5\n", vec![Seg::Key("k".into())], KindTarget::IntHex);
    assert!(
        matches!(r, Err(MutateError::Illegal(_))),
        "negative→hex expected Illegal, got {r:?}"
    );
}

#[test]
fn convert_float_plain_to_exponent_and_back() {
    let out = convert(
        "k: 1500.0\n",
        vec![Seg::Key("k".into())],
        KindTarget::FloatExponent,
    )
    .expect("plain→exp");
    assert!(out.contains("e3"), "expected exponent form, got {out:?}");
    let back =
        convert(&out, vec![Seg::Key("k".into())], KindTarget::FloatPlain).expect("exp→plain");
    // Must stay a float: a whole value keeps its `.0` so it doesn't
    // re-classify as an integer.
    assert_eq!(back, "k: 1500.0\n");
}

#[test]
fn convert_float_plain_target_keeps_float_type() {
    // 2.0 → plain must not collapse to `2` (which YAML reads as Integer).
    let out = convert(
        "k: 2.0\n",
        vec![Seg::Key("k".into())],
        KindTarget::FloatPlain,
    );
    // already plain → no conversion offered; exercise exp→plain instead.
    let _ = out;
    let exp = convert(
        "k: 2.0\n",
        vec![Seg::Key("k".into())],
        KindTarget::FloatExponent,
    )
    .expect("plain→exp");
    let plain =
        convert(&exp, vec![Seg::Key("k".into())], KindTarget::FloatPlain).expect("exp→plain");
    assert_eq!(plain, "k: 2.0\n");
}

#[test]
fn convert_seq_element_int_radix() {
    let out = convert("- 255\n- 2\n", vec![Seg::Index(0)], KindTarget::IntHex)
        .expect("seq element dec→hex");
    assert_eq!(out, "- 0xff\n- 2\n");
}

#[test]
fn convert_kind_on_opaque_unsupported() {
    let r = convert(
        "ref: *anchor\n",
        vec![Seg::Key("ref".into())],
        KindTarget::StringDouble,
    );
    assert!(
        matches!(r, Err(MutateError::Unsupported)),
        "convert on opaque expected Unsupported, got {r:?}"
    );
}

// ── Flow-collection member edits (R4) ─────────────────────────────────────

#[test]
fn replace_flow_map_member_stays_inline() {
    // R4: editing a flow-map member must keep the `{…}` on one line.
    let out = apply_str(
        "ratio: {x: 1.5, y: 2.5}\n",
        Mutation::Replace {
            path: vec![Seg::Key("ratio".into()), Seg::Key("x".into())],
            fragment: "x: 9.9".into(),
        },
    )
    .expect("replace flow member");
    assert_eq!(out, "ratio: {x: 9.9, y: 2.5}\n");
}

#[test]
fn flow_map_keeps_its_padding_through_a_member_edit() {
    // A plain scalar token swallows the spaces before the `}` — `b: 2 ` is the
    // last member's own range — so splicing over it used to eat the closing
    // padding (`{ a: 1, b: 2}`). An untouched member must round-trip.
    let src = "f: { a: 1, b: 2 }\nz: 3\n";
    let out = apply_str(
        src,
        Mutation::Replace {
            path: vec![Seg::Key("f".into()), Seg::Key("b".into())],
            fragment: "b: 2".into(),
        },
    )
    .expect("replace the last flow member with itself");
    assert_eq!(out, src, "a no-op member edit must be byte-identical");
    let out = apply_str(
        src,
        Mutation::Replace {
            path: vec![Seg::Key("f".into()), Seg::Key("b".into())],
            fragment: "b: 9".into(),
        },
    )
    .expect("replace the last flow member's value");
    assert_eq!(out, "f: { a: 1, b: 9 }\nz: 3\n");
}

#[test]
fn flow_seq_keeps_its_padding_and_separators_through_an_element_edit() {
    // The element replace used to rebuild the whole `[…]`, normalizing the
    // author's padding and separators (`[ 1,2 ]` → `[1, 2 ]`). It is an
    // in-place splice over the element's own span instead.
    for src in ["g: [ 1, 2, 3 ]\n", "g: [ 1,2 ]\n", "g: [1, 2]\n"] {
        let out = apply_str(
            src,
            Mutation::Replace {
                path: vec![Seg::Key("g".into()), Seg::Index(0)],
                fragment: "1".into(),
            },
        )
        .expect("replace a flow-seq element with itself");
        assert_eq!(out, src, "a no-op element edit must be byte-identical");
    }
}

#[test]
fn a_flow_rebuild_re_emits_the_authors_own_spacing() {
    // Delete/insert rebuild the collection from member texts; the padding after
    // `{`, before `}`, and the separator style all come from the source.
    use crate::model::document::{OnCollision, Target};
    let out = apply_str(
        "f: { a: 1, b: 2 }\n",
        Mutation::Delete {
            path: vec![Seg::Key("f".into()), Seg::Key("b".into())],
        },
    )
    .expect("delete the last flow member");
    assert_eq!(out, "f: { a: 1 }\n");
    let out = apply_str(
        "f: { a: 1, b: 2 }\n",
        Mutation::Insert {
            target: Target {
                parent: vec![Seg::Key("f".into())],
                index: 2,
            },
            fragment: "c: 3".into(),
            on_collision: OnCollision::Cancel,
            suggested_key: None,
        },
    )
    .expect("append a flow member");
    assert_eq!(out, "f: { a: 1, b: 2, c: 3 }\n");
    // A tight collection stays tight, separator included.
    let out = apply_str(
        "f: {a: 1,b: 2}\n",
        Mutation::Insert {
            target: Target {
                parent: vec![Seg::Key("f".into())],
                index: 2,
            },
            fragment: "c: 3".into(),
            on_collision: OnCollision::Cancel,
            suggested_key: None,
        },
    )
    .expect("append a member to a tight flow map");
    assert_eq!(out, "f: {a: 1,b: 2,c: 3}\n");
    // Emptying a collection invents no padding.
    let out = apply_str(
        "f: { a: 1 }\n",
        Mutation::Delete {
            path: vec![Seg::Key("f".into()), Seg::Key("a".into())],
        },
    )
    .expect("delete the only flow member");
    assert_eq!(out, "f: {}\n");
}

#[test]
fn convert_flow_map_member_int_radix() {
    // R4: kind-switch on a flow-map member (the reported `ratio: {x: …}` case).
    let out = convert(
        "n: {a: 255, b: 2}\n",
        vec![Seg::Key("n".into()), Seg::Key("a".into())],
        KindTarget::IntHex,
    )
    .expect("convert flow member dec→hex");
    assert_eq!(out, "n: {a: 0xff, b: 2}\n");
}

#[test]
fn add_child_into_flow_map() {
    use crate::model::document::{OnCollision, Target};
    let out = apply_str(
        "pt: {x: 1, y: 2}\n",
        Mutation::Insert {
            target: Target {
                parent: vec![Seg::Key("pt".into())],
                index: 2,
            },
            fragment: "z: 3\n".into(),
            on_collision: OnCollision::Cancel,
            suggested_key: None,
        },
    )
    .expect("insert into flow map");
    assert_eq!(out, "pt: {x: 1, y: 2, z: 3}\n");
}

#[test]
fn add_child_into_flow_map_front() {
    use crate::model::document::{OnCollision, Target};
    let out = apply_str(
        "pt: {y: 2}\n",
        Mutation::Insert {
            target: Target {
                parent: vec![Seg::Key("pt".into())],
                index: 0,
            },
            fragment: "x: 1\n".into(),
            on_collision: OnCollision::Cancel,
            suggested_key: None,
        },
    )
    .expect("insert at front of flow map");
    assert_eq!(out, "pt: {x: 1, y: 2}\n");
}

#[test]
fn add_child_into_flow_map_collision_cancels() {
    use crate::model::document::{OnCollision, Target};
    let r = apply_str(
        "pt: {x: 1}\n",
        Mutation::Insert {
            target: Target {
                parent: vec![Seg::Key("pt".into())],
                index: 1,
            },
            fragment: "x: 9\n".into(),
            on_collision: OnCollision::Cancel,
            suggested_key: None,
        },
    );
    assert!(
        matches!(r, Err(MutateError::Collision(_))),
        "duplicate flow key expected Collision, got {r:?}"
    );
}

#[test]
fn delete_flow_map_member_fixes_separator() {
    let out = apply_str(
        "pt: {x: 1, y: 2, z: 3}\n",
        Mutation::Delete {
            path: vec![Seg::Key("pt".into()), Seg::Key("y".into())],
        },
    )
    .expect("delete flow member");
    assert_eq!(out, "pt: {x: 1, z: 3}\n");
}

#[test]
fn rename_flow_map_member() {
    let out = apply_str(
        "pt: {x: 1, y: 2}\n",
        Mutation::Rename {
            path: vec![Seg::Key("pt".into()), Seg::Key("x".into())],
            new_key: "w".into(),
        },
    )
    .expect("rename flow member");
    assert_eq!(out, "pt: {w: 1, y: 2}\n");
}

#[test]
fn a_double_quoted_control_character_switches_only_to_double() {
    use crate::model::document::KindTarget as KT;
    let switch = |src, target| convert(src, vec![Seg::Key("a".into())], target);
    for src in ["a: \"x\\0y\"\n", "a: \"x\\ry\"\n", "a: \"x\\Ny\"\n"] {
        for to in [
            KT::StringPlain,
            KT::StringSingle,
            KT::StringLiteralBlock,
            KT::StringFolded,
        ] {
            assert!(
                matches!(switch(src, to), Err(MutateError::Illegal(_))),
                "{src:?}"
            );
        }
    }
    // An escape with a printable meaning switches as that character.
    assert_eq!(
        switch("a: \"q\\/r\"\n", KT::StringSingle).unwrap(),
        "a: 'q/r'\n"
    );
}

#[test]
fn convert_flow_member_to_block_scalar_rejected() {
    let r = convert(
        "s: {a: hi}\n",
        vec![Seg::Key("s".into()), Seg::Key("a".into())],
        KindTarget::StringLiteralBlock,
    );
    assert!(
        matches!(r, Err(MutateError::Illegal(_))),
        "block scalar inside flow expected Illegal, got {r:?}"
    );
}

#[test]
fn add_element_into_flow_seq() {
    use crate::model::document::{OnCollision, Target};
    let out = apply_str(
        "ls: [a, b]\n",
        Mutation::Insert {
            target: Target {
                parent: vec![Seg::Key("ls".into())],
                index: 2,
            },
            fragment: "c\n".into(),
            on_collision: OnCollision::Cancel,
            suggested_key: None,
        },
    )
    .expect("insert into flow seq");
    assert_eq!(out, "ls: [a, b, c]\n");
}

#[test]
fn insert_into_nested_block_mapping() {
    use crate::model::document::{OnCollision, Target};
    let src = "srv:\n  host: a\n";
    let out = apply_str(
        src,
        Mutation::Insert {
            target: Target {
                parent: vec![Seg::Key("srv".into())],
                index: 1,
            },
            fragment: "port: 80\n".into(),
            on_collision: OnCollision::Cancel,
            suggested_key: None,
        },
    )
    .expect("insert into nested block mapping");
    assert_eq!(out, "srv:\n  host: a\n  port: 80\n");
}
#[test]
fn remark_nested_block_unremark_preserves_inner_indent() {
    // Remarking a nested block entry then un-remarking it must restore the
    // original per-line indentation (`error:` under `subscribers:` under `t:`),
    // not flatten every line to the block's first-line indent.
    let src = "t:\n  subscribers:\n    error:\n      - w@x.com\n";
    let remarked = apply_str(
        src,
        Mutation::Remark {
            path: vec![Seg::Key("t".into()), Seg::Key("subscribers".into())],
        },
    )
    .unwrap();
    assert_eq!(
        remarked,
        "t:\n  # subscribers:\n    # error:\n      # - w@x.com\n"
    );
    let restored = apply_str(
        &remarked,
        Mutation::Remark {
            path: vec![Seg::Key("t".into()), Seg::Index(0)],
        },
    )
    .unwrap();
    assert_eq!(restored, src);
}
#[test]
fn remark_real_tasks_yaml_subscribers_roundtrip() {
    // End-to-end check against the real reported file: remark the
    // `put_in_key.subscribers` subtree and un-remark it back byte-exact.
    let Ok(src) = std::fs::read_to_string("/tmp/verify-test/tasks.yaml") else {
        return; // fixture not present on this machine
    };
    let path = vec![
        Seg::Key("put_in_key".into()),
        Seg::Key("subscribers".into()),
    ];
    let remarked = apply_str(&src, Mutation::Remark { path: path.clone() }).unwrap();
    assert!(
        remarked.contains("  # subscribers:\n    # error:\n      # - wenyang@cht.com.tw"),
        "remarked with indents: {remarked:?}"
    );
    // `subscribers` is the 8th (last) key of put_in_key → Index(7).
    let restored = apply_str(
        &remarked,
        Mutation::Remark {
            path: vec![Seg::Key("put_in_key".into()), Seg::Index(7)],
        },
    )
    .unwrap();
    assert_eq!(restored, src, "roundtrip must be byte-exact");
}

#[test]
fn set_trailing_blank_lines_on_a_map_entry() {
    let set = |src: &str, path: Vec<Seg>, n: usize| {
        apply_str(src, Mutation::SetTrailingBlankLines { path, n })
    };
    assert_eq!(
        set("a: 1\nb: 2\n", vec![Seg::Key("a".into())], 1).unwrap(),
        "a: 1\n\nb: 2\n"
    );
    assert_eq!(
        set("a: 1\n\n\nb: 2\n", vec![Seg::Key("a".into())], 0).unwrap(),
        "a: 1\nb: 2\n"
    );
}

#[test]
fn set_trailing_blank_lines_on_a_nested_block_map_spans_its_children() {
    let out = apply_str(
        "o:\n  x: 1\n  y: 2\nb: 3\n",
        Mutation::SetTrailingBlankLines {
            path: vec![Seg::Key("o".into())],
            n: 1,
        },
    )
    .unwrap();
    assert_eq!(out, "o:\n  x: 1\n  y: 2\n\nb: 3\n");
}

#[test]
fn set_trailing_blank_lines_on_a_block_seq_element() {
    let out = apply_str(
        "xs:\n  - a\n  - b\n",
        Mutation::SetTrailingBlankLines {
            path: vec![Seg::Key("xs".into()), Seg::Index(0)],
            n: 1,
        },
    )
    .unwrap();
    assert_eq!(out, "xs:\n  - a\n\n  - b\n");
}

#[test]
fn set_trailing_blank_lines_rejects_an_opaque_node() {
    // Every mutation on or into an opaque span returns Unsupported and leaves
    // the document untouched (AGENTS.md, YAML subset backend).
    let r = apply_str(
        "base: &b\n  x: 1\nuse: *b\n",
        Mutation::SetTrailingBlankLines {
            path: vec![Seg::Key("use".into())],
            n: 1,
        },
    );
    assert!(
        matches!(r, Err(MutateError::Unsupported)),
        "an opaque value must reject as Unsupported: {r:?}"
    );
}

#[test]
fn set_trailing_blank_lines_rejects_a_flow_member() {
    // A flow member has no line of its own to trail.
    let r = apply_str(
        "m: {a: 1, b: 2}\n",
        Mutation::SetTrailingBlankLines {
            path: vec![Seg::Key("m".into()), Seg::Key("a".into())],
            n: 1,
        },
    );
    assert!(
        matches!(r, Err(MutateError::Unsupported)),
        "a flow member must reject as Unsupported: {r:?}"
    );
}

// A trailing comment is not part of the scalar: style and notation switches
// must leave it, and its spacing, alone.
#[test]
fn convert_scalar_keeps_trailing_comment() {
    use KindTarget as KT;
    let cases = [
        ("h: x  # bind\n", KT::StringDouble, "h: \"x\"  # bind\n"),
        ("h: x  # bind\n", KT::StringSingle, "h: 'x'  # bind\n"),
        ("h: 'x' # bind\n", KT::StringPlain, "h: x # bind\n"),
        ("h: 255  # keep\n", KT::IntOctal, "h: 0o377  # keep\n"),
        ("h: 0xff  # keep\n", KT::IntDecimal, "h: 255  # keep\n"),
        (
            "h: 1500.0  # keep\n",
            KT::FloatExponent,
            "h: 1.5e3  # keep\n",
        ),
        // No newline at EOF, and no comment at all.
        ("h: x  # bind", KT::StringDouble, "h: \"x\"  # bind"),
        ("h: x\n", KT::StringDouble, "h: \"x\"\n"),
        // Block forms hold the comment on the header line, both ways.
        (
            "h: x  # bind\nk: 1\n",
            KT::StringFolded,
            "h: >-  # bind\n  x\nk: 1\n",
        ),
        ("h: 'x' # bind", KT::StringLiteralBlock, "h: |- # bind\n  x"),
        (
            "h: |  # bind\n  x\nk: 1\n",
            KT::StringDouble,
            "h: \"x\\n\"  # bind\nk: 1\n",
        ),
        (
            "h: |  # bind\n  x\nk: 1\n",
            KT::StringFolded,
            "h: >  # bind\n  x\nk: 1\n",
        ),
        ("h: |\n  x\nk: 1\n", KT::StringDouble, "h: \"x\\n\"\nk: 1\n"),
    ];
    for (src, target, want) in cases {
        let out = convert(src, vec![Seg::Key("h".into())], target)
            .unwrap_or_else(|e| panic!("{src:?}: {e:?}"));
        assert_eq!(out, want, "from {src:?}");
    }
    let out = convert(
        "l:\n  - x  # c\n",
        vec![Seg::Key("l".into()), Seg::Index(0)],
        KT::StringDouble,
    )
    .unwrap();
    assert_eq!(out, "l:\n  - \"x\"  # c\n");
    let out = convert(
        "m: {a: x , b: 2}  # c\n",
        vec![Seg::Key("m".into()), Seg::Key("a".into())],
        KT::StringDouble,
    )
    .unwrap();
    assert_eq!(out, "m: {a: \"x\" , b: 2}  # c\n");
}
