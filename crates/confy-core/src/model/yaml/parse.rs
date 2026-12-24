//! Lossless YAML-subset lexer + indentation-driven parser → rowan green tree.
//! Production entry point for every YAML load/mutation (`yaml/doc.rs` calls
//! `parse` on open, on fragment replacement, and when re-parsing a scalar
//! buffer for value-kind projection).
//!
//! Invariants this module maintains:
//!   1. `lex` is lossless — `lex(src).concat() == src`.
//!   2. `parse` builds a structural tree (mappings / sequences / scalars / flow)
//!      AND fences out-of-subset constructs (anchors, aliases, merge keys, tags,
//!      multi-line flow) as `OPAQUE` nodes, so `serialize() == src` byte-for-byte.
//!   3. multi-document files (`---` more than once) are rejected at load.
//!
//! Round-trip is structurally guaranteed because every token is bumped exactly
//! once and never reordered; the parser falls back to whole-line absorption for
//! anything it does not model, so losslessness never depends on perfect parsing.

use crate::model::yaml::syntax::SyntaxKind;
use rowan::{GreenNode, GreenNodeBuilder};

pub(crate) type Lexeme = (SyntaxKind, String);

/// Parse `src` into a lossless green tree, or `Err(message)`.
pub(crate) fn parse(src: &str) -> Result<GreenNode, String> {
    parse_file(src).map_err(|(_, message)| message)
}

/// [`parse`], with the 1-based line of the problem in the error.
pub(crate) fn parse_file(src: &str) -> Result<GreenNode, (usize, String)> {
    let tokens = lex(src);
    // Multi-document files are out of subset (v1): reject at load.
    let second_marker = tokens
        .iter()
        .enumerate()
        .filter(|(_, (k, t))| *k == SyntaxKind::DOC_MARKER && t == "---")
        .nth(1);
    if let Some((at, _)) = second_marker {
        return Err((
            line_of(&tokens, at),
            "multi-document YAML is not supported (found multiple `---`)".into(),
        ));
    }
    let mut p = Parser {
        tokens,
        pos: 0,
        builder: GreenNodeBuilder::new(),
        error: None,
        depth: 0,
    };
    p.builder.start_node(SyntaxKind::ROOT.into());
    p.skip_trivia_lines();
    // optional leading document marker
    if p.line_head() == Some(SyntaxKind::DOC_MARKER) {
        p.parse_marker_line();
        p.skip_trivia_lines();
    }
    if p.line_head().is_some() {
        match p.line_head() {
            Some(SyntaxKind::DASH) => p.parse_sequence(0, 0, false),
            _ => p.parse_mapping(0, 0, false),
        }
    }
    p.skip_trivia_lines();
    if p.error.is_none() && p.pos < p.tokens.len() {
        let (k, t) = &p.tokens[p.pos];
        let message = format!("unconsumed `{t}` ({k:?}) at top level");
        p.fail(message);
    }
    // Drain anything left so the tree is still lossless even on error.
    while p.pos < p.tokens.len() {
        p.bump();
    }
    p.builder.finish_node(); // ROOT
    match p.error {
        Some(e) => Err(e),
        None => Ok(p.builder.finish()),
    }
}

/// The 1-based line token `at` is on.
fn line_of(tokens: &[Lexeme], at: usize) -> usize {
    let ends = |(k, _): &&Lexeme| *k == SyntaxKind::NEWLINE;
    1 + tokens[..at].iter().filter(ends).count()
}

struct LineInfo {
    indent: usize,
    head: Option<SyntaxKind>,
    blank: bool,
    comment: bool,
}

struct Parser {
    tokens: Vec<Lexeme>,
    pos: usize,
    builder: GreenNodeBuilder<'static>,
    /// The first problem met, with its 1-based line.
    error: Option<(usize, String)>,
    /// Current container nesting (block + flow); capped at `MAX_NESTING_DEPTH`.
    depth: usize,
}

impl Parser {
    /// Record `message` for the current line, unless there is a problem already.
    fn fail(&mut self, message: String) {
        if self.error.is_none() {
            self.error = Some((line_of(&self.tokens, self.pos), message));
        }
    }
    /// Refuse the value that starts at token `from`: read on, it would lose
    /// everything after its first scalar.
    fn fail_value(&mut self, from: usize) {
        let text: String = self.tokens[from..]
            .iter()
            .take_while(|(k, _)| !matches!(k, SyntaxKind::NEWLINE | SyntaxKind::COMMENT))
            .map(|(_, t)| t.as_str())
            .collect();
        self.fail(format!(
            "`{}` is not a valid value: put it in quotes",
            text.trim_end()
        ));
    }
    /// Enter one nesting level. On overflow records the error and drains every
    /// remaining token so all enclosing loops terminate; returns `false` so the
    /// caller skips its recursion.
    fn enter(&mut self) -> bool {
        if self.depth >= crate::model::MAX_NESTING_DEPTH {
            self.fail(crate::model::nesting_error());
            while self.pos < self.tokens.len() {
                self.bump();
            }
            return false;
        }
        self.depth += 1;
        true
    }
    fn leave(&mut self) {
        self.depth -= 1;
    }
    fn get(&self, j: usize) -> Option<SyntaxKind> {
        self.tokens.get(j).map(|(k, _)| *k)
    }
    fn at(&self) -> Option<SyntaxKind> {
        self.get(self.pos)
    }
    fn bump(&mut self) {
        if let Some((k, t)) = self.tokens.get(self.pos) {
            self.builder.token((*k).into(), t);
            self.pos += 1;
        }
    }
    /// Bump tokens through the next `NEWLINE` (inclusive) or to EOF.
    fn bump_line(&mut self) {
        loop {
            match self.at() {
                None => break,
                Some(SyntaxKind::NEWLINE) => {
                    self.bump();
                    break;
                }
                _ => self.bump(),
            }
        }
    }
    /// The `---` line. The rows start below it, so content on it is refused
    /// instead of being dropped from view.
    fn parse_marker_line(&mut self) {
        use SyntaxKind::{ANCHOR, COMMENT, DOC_MARKER, INDENT, TAG, WHITESPACE};
        let content = self.tokens[self.pos..]
            .iter()
            .map(|(k, _)| *k)
            .take_while(|k| *k != SyntaxKind::NEWLINE)
            .any(|k| !matches!(k, INDENT | DOC_MARKER | WHITESPACE | COMMENT | ANCHOR | TAG));
        if content {
            self.fail("content on the same line as `---` is not supported".into());
        }
        self.bump_line();
    }
    /// Bump trailing in-line trivia: any `WHITESPACE`/`COMMENT`, then a `NEWLINE`.
    fn bump_trailing(&mut self) {
        while matches!(
            self.at(),
            Some(SyntaxKind::WHITESPACE | SyntaxKind::COMMENT)
        ) {
            self.bump();
        }
        if self.at() == Some(SyntaxKind::NEWLINE) {
            self.bump();
        }
    }

    /// Inspect the current line (does not consume): its indent width, the kind
    /// of its first content token, and whether it is blank / comment-only.
    fn peek_line(&self) -> LineInfo {
        self.line_at(self.pos)
    }
    /// The same for the line that starts at token `j`.
    fn line_at(&self, mut j: usize) -> LineInfo {
        let mut indent = 0;
        if self.get(j) == Some(SyntaxKind::INDENT) {
            indent = self.tokens[j].1.chars().count();
            j += 1;
        }
        match self.get(j) {
            None | Some(SyntaxKind::NEWLINE) => LineInfo {
                indent,
                head: None,
                blank: true,
                comment: false,
            },
            Some(SyntaxKind::COMMENT) => LineInfo {
                indent,
                head: Some(SyntaxKind::COMMENT),
                blank: false,
                comment: true,
            },
            Some(k) => LineInfo {
                indent,
                head: Some(k),
                blank: false,
                comment: false,
            },
        }
    }
    fn line_head(&self) -> Option<SyntaxKind> {
        self.peek_line().head
    }

    /// Line-info of the first content (non-blank, non-comment) line at or
    /// after the current position, scanned WITHOUT consuming; `None` at EOF.
    /// Used to decide whether a child block follows BEFORE any trivia is
    /// skipped: the child block's own loop-start `skip_trivia_lines` then
    /// floats its leading comment lines inside the child block (so projection
    /// shows them as its Comment nodes) instead of swallowing them into the
    /// parent entry, where floating trivia is invisible to projection.
    fn peek_line_after_trivia(&self) -> Option<LineInfo> {
        let mut j = self.pos;
        loop {
            let mut indent = 0;
            if self.get(j) == Some(SyntaxKind::INDENT) {
                indent = self.tokens[j].1.chars().count();
                j += 1;
            }
            match self.get(j) {
                None => return None,
                Some(SyntaxKind::NEWLINE) => j += 1,
                // Comment-only line: not content — skip past its NEWLINE.
                Some(SyntaxKind::COMMENT) => {
                    while self.get(j).is_some() && self.get(j) != Some(SyntaxKind::NEWLINE) {
                        j += 1;
                    }
                    j += 1;
                }
                Some(k) => {
                    return Some(LineInfo {
                        indent,
                        head: Some(k),
                        blank: false,
                        comment: false,
                    });
                }
            }
        }
    }

    /// Is there a comment-only line among the pending trivia (before the next
    /// content line / EOF) indented deeper than `parent_indent`? The FIRST
    /// comment line decides. Used to wrap a valueless entry's leftover trivia
    /// in a comment-only child block (so it projects as that entry's own
    /// rows) instead of floating it at the parent level.
    fn pending_deeper_comment(&self, parent_indent: usize) -> bool {
        let mut j = self.pos;
        loop {
            let mut indent = 0;
            if self.get(j) == Some(SyntaxKind::INDENT) {
                indent = self.tokens[j].1.chars().count();
                j += 1;
            }
            match self.get(j) {
                None => return false,
                Some(SyntaxKind::NEWLINE) => j += 1,
                Some(SyntaxKind::COMMENT) => return indent > parent_indent,
                Some(_) => return false,
            }
        }
    }

    /// Float leading blank / comment-only lines into the current container.
    fn skip_trivia_lines(&mut self) {
        loop {
            let li = self.peek_line();
            if self.at().is_none() {
                break;
            }
            if li.blank || li.comment {
                self.bump_line();
            } else {
                break;
            }
        }
    }

    /// Take the blank and comment-only lines before the next row of a block
    /// container (`SEQUENCE` when `seq`, else `MAPPING`) at `indent`. When no
    /// row follows, the last comments of the run that are indented less than
    /// `floor` are left for an outer container. `floor` is one past the parent's
    /// indent, so a comment lined up with the parent goes with the row below it.
    ///
    /// The elements of a sequence may line up with the parent. There, a
    /// commented-out element stays with the sequence.
    fn skip_container_trivia(&mut self, indent: usize, floor: usize, seq: bool) {
        let row_follows = self
            .peek_line_after_trivia()
            .is_some_and(|l| l.indent == indent && (l.head == Some(SyntaxKind::DASH)) == seq);
        if row_follows {
            self.skip_trivia_lines();
            return;
        }
        // Whether the comments so far are all elements, and how many lines stay.
        let mut elements = seq && indent < floor;
        let mut keep = 0;
        let mut start = self.pos;
        for n in 1.. {
            let li = self.line_at(start);
            if self.get(start).is_none() || !(li.blank || li.comment) {
                break;
            }
            if li.comment {
                let deep = li.indent >= floor;
                elements = elements && (deep || self.commented_element(start, keep > 0));
                if deep || elements {
                    keep = n;
                }
            }
            while self.get(start).is_some_and(|k| k != SyntaxKind::NEWLINE) {
                start += 1;
            }
            start += 1;
        }
        for _ in 0..keep {
            self.bump_line();
        }
        while self.at().is_some() && self.peek_line().blank {
            self.bump_line();
        }
    }

    /// Is the comment on the line at `start` a commented-out `- …` element or,
    /// `after` one, a further line of it?
    fn commented_element(&self, start: usize, after: bool) -> bool {
        let comment = self.tokens[start..]
            .iter()
            .find(|(k, _)| *k == SyntaxKind::COMMENT);
        let text = comment.map_or("", |(_, t)| t.trim_end());
        let text = text.strip_prefix('#').unwrap_or(text);
        let text = text.strip_prefix(' ').unwrap_or(text);
        text == "-" || text.starts_with("- ") || (after && text.starts_with(' '))
    }

    /// Does this line contain a top-level `COLON` before its `NEWLINE`?
    /// (Used to tell a compact mapping `- k: v` from a plain element `- v`.)
    fn line_has_colon(&self) -> bool {
        let mut j = self.pos;
        let mut depth = 0i32;
        while let Some(k) = self.get(j) {
            match k {
                SyntaxKind::NEWLINE => break,
                SyntaxKind::L_BRACE | SyntaxKind::L_BRACK => depth += 1,
                SyntaxKind::R_BRACE | SyntaxKind::R_BRACK => depth -= 1,
                SyntaxKind::COLON if depth == 0 => return true,
                _ => {}
            }
            j += 1;
        }
        false
    }

    // ---- block mapping --------------------------------------------------

    fn parse_mapping(&mut self, indent: usize, floor: usize, first_inline: bool) {
        self.builder.start_node(SyntaxKind::MAPPING.into());
        if !self.enter() {
            self.builder.finish_node();
            return;
        }
        let mut first = first_inline;
        loop {
            if !first {
                self.skip_container_trivia(indent, floor, false);
                let li = self.peek_line();
                if li.head.is_none() || li.indent != indent || li.head == Some(SyntaxKind::DASH) {
                    break;
                }
            }
            if self.line_head() == Some(SyntaxKind::MERGE) {
                self.parse_opaque_entry(indent, first);
            } else {
                self.parse_map_entry(indent, first);
            }
            first = false;
        }
        self.leave();
        self.builder.finish_node();
    }

    fn parse_map_entry(&mut self, indent: usize, inline: bool) {
        self.builder.start_node(SyntaxKind::MAP_ENTRY.into());
        if !inline && self.at() == Some(SyntaxKind::INDENT) {
            self.bump();
        }
        self.builder.start_node(SyntaxKind::KEY.into());
        // key scalar token
        if matches!(
            self.at(),
            Some(SyntaxKind::PLAIN | SyntaxKind::SINGLE | SyntaxKind::DOUBLE)
        ) {
            self.bump();
        } else if self.at() == Some(SyntaxKind::ERROR) {
            let text: String = self.tokens[self.pos..]
                .iter()
                .take_while(|(k, _)| !matches!(k, SyntaxKind::NEWLINE | SyntaxKind::COLON))
                .map(|(_, t)| t.as_str())
                .collect();
            let text = text.trim_end();
            self.fail(format!("`{text}` is not a valid key: put it in quotes"));
        } else {
            self.fail(format!("expected a mapping key, found {:?}", self.at()));
        }
        self.builder.finish_node(); // KEY
        while self.at() == Some(SyntaxKind::WHITESPACE) {
            self.bump();
        }
        if self.at() == Some(SyntaxKind::COLON) {
            self.bump();
        } else {
            self.fail(format!("expected `:`, found {:?}", self.at()));
        }
        self.parse_value(indent);
        self.builder.finish_node(); // MAP_ENTRY
    }

    /// A merge-key entry (`<<: …`) — out of subset → opaque.
    fn parse_opaque_entry(&mut self, indent: usize, inline: bool) {
        self.builder.start_node(SyntaxKind::OPAQUE.into());
        if !inline && self.at() == Some(SyntaxKind::INDENT) {
            self.bump();
        }
        self.bump_line();
        self.absorb_deeper(indent);
        self.builder.finish_node();
    }

    // ---- block sequence -------------------------------------------------

    fn parse_sequence(&mut self, indent: usize, floor: usize, first_inline: bool) {
        self.builder.start_node(SyntaxKind::SEQUENCE.into());
        if !self.enter() {
            self.builder.finish_node();
            return;
        }
        let mut first = first_inline;
        loop {
            if !first {
                self.skip_container_trivia(indent, floor, true);
                let li = self.peek_line();
                if li.head != Some(SyntaxKind::DASH) || li.indent != indent {
                    break;
                }
            }
            self.parse_seq_entry(indent, first);
            first = false;
        }
        self.leave();
        self.builder.finish_node();
    }

    fn parse_seq_entry(&mut self, indent: usize, inline: bool) {
        self.builder.start_node(SyntaxKind::SEQ_ENTRY.into());
        if !inline && self.at() == Some(SyntaxKind::INDENT) {
            self.bump();
        }
        self.bump(); // DASH
        let mut content_col = indent + 1;
        while self.at() == Some(SyntaxKind::WHITESPACE) {
            content_col += self.tokens[self.pos].1.chars().count();
            self.bump();
        }
        match self.at() {
            None | Some(SyntaxKind::NEWLINE) | Some(SyntaxKind::COMMENT) => {
                // value on following (deeper) lines, or empty. Decide via a
                // NON-consuming lookahead so leading trivia lines end up
                // inside the child block (its own comments), not this entry.
                self.bump_trailing();
                let li = self.peek_line_after_trivia();
                let deeper_dash = li
                    .as_ref()
                    .is_some_and(|l| l.head == Some(SyntaxKind::DASH) && l.indent > indent);
                let deeper_map = li.as_ref().is_some_and(|l| {
                    !l.blank && !l.comment && l.indent > indent && l.head != Some(SyntaxKind::DASH)
                });
                if deeper_dash {
                    self.parse_sequence(li.as_ref().unwrap().indent, indent + 1, false);
                } else if deeper_map {
                    self.parse_mapping(li.as_ref().unwrap().indent, indent + 1, false);
                } else if self.pending_deeper_comment(indent) {
                    // Same comment-only child wrap as `parse_value`: a `- `
                    // entry whose deeper trivia holds only comment lines
                    // (e.g. all sibling elements were remarked) keeps them
                    // visible and re-addressable as its own child block.
                    self.builder.start_node(SyntaxKind::MAPPING.into());
                    self.skip_container_trivia(indent + 1, indent + 1, false);
                    self.builder.finish_node(); // MAPPING
                }
            }
            Some(SyntaxKind::DASH) => self.parse_sequence(content_col, indent + 1, true),
            Some(SyntaxKind::BLOCK_HEADER) => self.parse_block_scalar(indent),
            Some(SyntaxKind::ANCHOR | SyntaxKind::ALIAS | SyntaxKind::TAG) => {
                self.parse_opaque_value(indent)
            }
            Some(SyntaxKind::L_BRACE) => self.parse_flow_or_opaque(SyntaxKind::FLOW_MAP),
            Some(SyntaxKind::L_BRACK) => self.parse_flow_or_opaque(SyntaxKind::FLOW_SEQ),
            _ => {
                if self.line_has_colon() {
                    self.parse_mapping(content_col, indent + 1, true);
                } else {
                    self.parse_scalar_value();
                }
            }
        }
        self.builder.finish_node(); // SEQ_ENTRY
    }

    // ---- values ---------------------------------------------------------

    fn parse_value(&mut self, parent_indent: usize) {
        while self.at() == Some(SyntaxKind::WHITESPACE) {
            self.bump();
        }
        match self.at() {
            None | Some(SyntaxKind::NEWLINE) | Some(SyntaxKind::COMMENT) => {
                // empty inline → child block on following lines (or implicit
                // null). Decide via a NON-consuming lookahead so leading
                // trivia lines end up inside the child block (its own
                // comments), not this entry.
                self.bump_trailing();
                let li = self.peek_line_after_trivia();
                let dash_child = li
                    .as_ref()
                    .is_some_and(|l| l.head == Some(SyntaxKind::DASH) && l.indent >= parent_indent);
                let map_child = li.as_ref().is_some_and(|l| {
                    !l.blank
                        && !l.comment
                        && l.indent > parent_indent
                        && l.head != Some(SyntaxKind::DASH)
                });
                if dash_child {
                    self.parse_sequence(li.as_ref().unwrap().indent, parent_indent + 1, false);
                } else if map_child {
                    self.parse_mapping(li.as_ref().unwrap().indent, parent_indent + 1, false);
                } else if self.pending_deeper_comment(parent_indent) {
                    // No live child block follows, but deeper comment-only
                    // trivia does (e.g. every entry of a nested table was
                    // remarked). Wrap it in a comment-only child MAPPING so
                    // it projects as this entry's own rows — visible and
                    // re-addressable (un-remark) — instead of being swallowed
                    // invisibly into this entry.
                    self.builder.start_node(SyntaxKind::MAPPING.into());
                    self.skip_container_trivia(parent_indent + 1, parent_indent + 1, false);
                    self.builder.finish_node(); // MAPPING
                }
            }
            Some(SyntaxKind::BLOCK_HEADER) => self.parse_block_scalar(parent_indent),
            Some(SyntaxKind::ANCHOR | SyntaxKind::ALIAS | SyntaxKind::TAG) => {
                self.parse_opaque_value(parent_indent)
            }
            Some(SyntaxKind::L_BRACE) => self.parse_flow_or_opaque(SyntaxKind::FLOW_MAP),
            Some(SyntaxKind::L_BRACK) => self.parse_flow_or_opaque(SyntaxKind::FLOW_SEQ),
            _ => self.parse_scalar_value(),
        }
    }

    /// One scalar, up to the end of the line. Anything after it is not YAML.
    fn parse_scalar_value(&mut self) {
        let from = self.pos;
        let mut to = from + usize::from(self.at().is_some_and(is_scalar));
        while self.get(to) == Some(SyntaxKind::WHITESPACE) {
            to += 1;
        }
        if to == from
            || !matches!(
                self.get(to),
                None | Some(SyntaxKind::NEWLINE | SyntaxKind::COMMENT)
            )
        {
            self.fail_value(from);
        }
        self.builder.start_node(SyntaxKind::VALUE.into());
        self.builder.start_node(SyntaxKind::SCALAR.into());
        while !matches!(
            self.at(),
            None | Some(SyntaxKind::NEWLINE) | Some(SyntaxKind::COMMENT)
        ) {
            self.bump();
        }
        self.builder.finish_node(); // SCALAR
        self.builder.finish_node(); // VALUE
        self.bump_trailing();
    }

    fn parse_block_scalar(&mut self, parent_indent: usize) {
        self.builder.start_node(SyntaxKind::VALUE.into());
        self.builder.start_node(SyntaxKind::BLOCK_SCALAR.into());
        self.bump(); // BLOCK_HEADER
        self.bump_trailing();
        loop {
            let li = self.peek_line();
            if self.at().is_none() {
                break;
            }
            if li.blank || li.indent > parent_indent {
                self.bump_line();
            } else {
                break;
            }
        }
        self.builder.finish_node(); // BLOCK_SCALAR
        self.builder.finish_node(); // VALUE
    }

    fn parse_opaque_value(&mut self, parent_indent: usize) {
        self.builder.start_node(SyntaxKind::VALUE.into());
        self.builder.start_node(SyntaxKind::OPAQUE.into());
        self.bump_line();
        self.absorb_deeper(parent_indent);
        self.builder.finish_node(); // OPAQUE
        self.builder.finish_node(); // VALUE
    }

    /// Absorb following blank / more-indented lines (the value's block extent).
    fn absorb_deeper(&mut self, parent_indent: usize) {
        loop {
            let li = self.peek_line();
            if self.at().is_none() {
                break;
            }
            if li.blank || li.indent > parent_indent {
                self.bump_line();
            } else {
                break;
            }
        }
    }

    fn parse_flow_or_opaque(&mut self, single_line_kind: SyntaxKind) {
        // In subset only if the matching close comes before any NEWLINE *and* the
        // span holds nothing `parse_flow_*_body` has no node for (an anchor, an
        // alias, a tag, a merge key, a `[k: v]` pair). Those used to float as bare
        // tokens the projection never mapped to a node: `[ &a 1, 2 ]` showed a
        // plain `1` (anchor invisible) and `[ *a, 2 ]` showed a *single* element
        // `2` (the alias gone and every later ordinal shifted). Fencing the whole
        // collection opaque keeps it displayed, copyable and read-only instead —
        // the same call the block level already makes for an anchored value.
        let in_subset = match flow_shape(&self.tokens[self.pos..]) {
            FlowShape::Modelled => true,
            FlowShape::Opaque => false,
            FlowShape::Invalid => {
                self.fail_value(self.pos);
                false
            }
        };
        self.builder.start_node(SyntaxKind::VALUE.into());
        if in_subset {
            // Recursively build nested FLOW_MAP/FLOW_SEQ + FLOW_ENTRY nodes so a
            // nested `{…}` value is a real child (not a flat token run) and each
            // map member is individually addressable.
            self.parse_flow_collection(single_line_kind);
        } else {
            // Multi-line or out-of-subset flow → opaque flat span.
            self.builder.start_node(SyntaxKind::OPAQUE.into());
            let mut depth = 0i32;
            loop {
                match self.at() {
                    None => break,
                    Some(SyntaxKind::L_BRACE | SyntaxKind::L_BRACK) => {
                        depth += 1;
                        self.bump();
                    }
                    Some(SyntaxKind::R_BRACE | SyntaxKind::R_BRACK) => {
                        depth -= 1;
                        self.bump();
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => self.bump(),
                }
            }
            self.builder.finish_node(); // OPAQUE
        }
        self.builder.finish_node(); // VALUE
        self.expect_line_end();
        self.bump_trailing();
    }

    /// Refuse anything but a comment after a closing bracket.
    fn expect_line_end(&mut self) {
        let rest = &self.tokens[self.pos..];
        let rest = &rest[usize::from(self.at() == Some(SyntaxKind::WHITESPACE))..];
        if !matches!(
            rest.first().map(|(k, _)| *k),
            None | Some(SyntaxKind::NEWLINE | SyntaxKind::COMMENT)
        ) {
            let text: String = rest
                .iter()
                .take_while(|(k, _)| *k != SyntaxKind::NEWLINE)
                .map(|(_, t)| t.as_str())
                .collect();
            self.fail(format!("`{text}` cannot follow a closing bracket"));
        }
    }

    /// Parse a single-line flow collection (`{…}` or `[…]`) into a structured
    /// node. The opening `{`/`[` is the current token. Separators (`,`) and
    /// inter-member whitespace float as direct children of the collection node.
    fn parse_flow_collection(&mut self, kind: SyntaxKind) {
        self.builder.start_node(kind.into());
        self.bump(); // L_BRACE / L_BRACK
        if self.enter() {
            if kind == SyntaxKind::FLOW_MAP {
                self.parse_flow_map_body();
            } else {
                self.parse_flow_seq_body();
            }
            self.leave();
        }
        // Closing brace/bracket.
        if matches!(self.at(), Some(SyntaxKind::R_BRACE | SyntaxKind::R_BRACK)) {
            self.bump();
        }
        self.builder.finish_node(); // kind
    }

    /// Flow map body: a run of FLOW_ENTRY members, with `,`/whitespace floating
    /// between them. Stops at the closing brace (or EOF).
    fn parse_flow_map_body(&mut self) {
        loop {
            match self.at() {
                None | Some(SyntaxKind::R_BRACE | SyntaxKind::R_BRACK) => break,
                Some(SyntaxKind::WHITESPACE | SyntaxKind::COMMA) => self.bump(),
                Some(SyntaxKind::PLAIN | SyntaxKind::SINGLE | SyntaxKind::DOUBLE) => {
                    self.parse_flow_entry()
                }
                // Defensive: anything unexpected floats (keeps the tree lossless).
                _ => self.bump(),
            }
        }
    }

    /// A flow map member: `KEY : value`. Whitespace around the colon and the
    /// value itself live inside the FLOW_ENTRY; the trailing `,` floats outside.
    fn parse_flow_entry(&mut self) {
        self.builder.start_node(SyntaxKind::FLOW_ENTRY.into());
        self.builder.start_node(SyntaxKind::KEY.into());
        self.bump(); // key scalar token
        self.builder.finish_node(); // KEY
        while self.at() == Some(SyntaxKind::WHITESPACE) {
            self.bump();
        }
        if self.at() == Some(SyntaxKind::COLON) {
            self.bump();
        }
        while self.at() == Some(SyntaxKind::WHITESPACE) {
            self.bump();
        }
        self.parse_flow_value();
        self.builder.finish_node(); // FLOW_ENTRY
    }

    /// The value of a flow map member: a nested flow collection (VALUE-wrapped,
    /// like a block value) or a scalar token, or nothing (implicit null `{x:}`).
    fn parse_flow_value(&mut self) {
        match self.at() {
            Some(SyntaxKind::L_BRACE) => {
                self.builder.start_node(SyntaxKind::VALUE.into());
                self.parse_flow_collection(SyntaxKind::FLOW_MAP);
                self.builder.finish_node();
            }
            Some(SyntaxKind::L_BRACK) => {
                self.builder.start_node(SyntaxKind::VALUE.into());
                self.parse_flow_collection(SyntaxKind::FLOW_SEQ);
                self.builder.finish_node();
            }
            Some(SyntaxKind::PLAIN | SyntaxKind::SINGLE | SyntaxKind::DOUBLE) => {
                self.builder.start_node(SyntaxKind::VALUE.into());
                self.builder.start_node(SyntaxKind::SCALAR.into());
                self.bump();
                self.builder.finish_node(); // SCALAR
                self.builder.finish_node(); // VALUE
            }
            _ => {} // implicit null
        }
    }

    /// Flow seq body: scalar elements as bare tokens, nested collections as real
    /// child nodes, with `,`/whitespace floating between them.
    fn parse_flow_seq_body(&mut self) {
        loop {
            match self.at() {
                None | Some(SyntaxKind::R_BRACE | SyntaxKind::R_BRACK) => break,
                Some(SyntaxKind::WHITESPACE | SyntaxKind::COMMA) => self.bump(),
                Some(SyntaxKind::L_BRACE) => self.parse_flow_collection(SyntaxKind::FLOW_MAP),
                Some(SyntaxKind::L_BRACK) => self.parse_flow_collection(SyntaxKind::FLOW_SEQ),
                Some(SyntaxKind::PLAIN | SyntaxKind::SINGLE | SyntaxKind::DOUBLE) => self.bump(),
                _ => self.bump(),
            }
        }
    }
}

fn is_scalar(kind: SyntaxKind) -> bool {
    use SyntaxKind::{DOUBLE, PLAIN, SINGLE};
    matches!(kind, PLAIN | SINGLE | DOUBLE)
}

enum FlowShape {
    Modelled,
    /// Valid YAML, or spread over several lines: shown, but read-only.
    Opaque,
    Invalid,
}

/// What `parse_flow_or_opaque` makes of the flow collection `tokens` open with.
fn flow_shape(tokens: &[Lexeme]) -> FlowShape {
    use SyntaxKind::*;
    #[derive(PartialEq)]
    enum At {
        Start,
        Key,
        Value,
        Done,
    }
    let mut open: Vec<(SyntaxKind, At)> = Vec::new();
    let (mut multi_line, mut opaque, mut invalid) = (false, false, false);
    for (kind, _) in tokens {
        let Some((close, at)) = open.last_mut() else {
            // The first token is the opening bracket.
            open.push((if *kind == L_BRACE { R_BRACE } else { R_BRACK }, At::Start));
            continue;
        };
        let in_map = *close == R_BRACE;
        match kind {
            NEWLINE => multi_line = true,
            COMMENT => {}
            ANCHOR | ALIAS | TAG | MERGE => opaque = true,
            WHITESPACE => {}
            COMMA => {
                invalid |= *at == At::Start; // `[1,,2]`
                *at = At::Start;
            }
            COLON => {
                // A `k: v` pair in a list, or a key that is not a scalar.
                opaque |= !in_map || *at == At::Start;
                invalid |= *at == At::Value || in_map && *at == At::Done;
                *at = At::Value;
            }
            L_BRACE | L_BRACK | PLAIN | SINGLE | DOUBLE => {
                invalid |= matches!(at, At::Key | At::Done);
                opaque |= in_map && *at == At::Start && !is_scalar(*kind);
                let is_key = in_map && *at == At::Start;
                *at = if is_key { At::Key } else { At::Done };
                if !is_scalar(*kind) {
                    open.push((if *kind == L_BRACE { R_BRACE } else { R_BRACK }, At::Start));
                }
            }
            R_BRACE | R_BRACK => {
                invalid |= kind != close;
                open.pop();
                if open.is_empty() {
                    return match (multi_line || opaque, invalid) {
                        // Several lines, or an anchor: too little is known to
                        // call it invalid.
                        (true, _) => FlowShape::Opaque,
                        (_, true) => FlowShape::Invalid,
                        _ => FlowShape::Modelled,
                    };
                }
            }
            _ => invalid = true,
        }
    }
    // Never closed.
    FlowShape::Invalid
}

/// Tokenize losslessly: every byte of `src` lands in exactly one lexeme, so
/// `lex(src).map(|(_, t)| t).concat() == src`.
pub(crate) fn lex(src: &str) -> Vec<Lexeme> {
    use SyntaxKind::*;
    let b = src.as_bytes();
    let n = b.len();
    let mut i = 0;
    let mut out: Vec<Lexeme> = Vec::new();
    // `node_start`: we are at a position where a fresh node value may begin
    // (line content start, or just after `- ` / `: `). Controls whether `-`,
    // `|`/`>`, `{`/`[`, `&*!`, `<<` are structural vs plain text.
    let mut node_start = true;
    let mut line_start = true;
    let mut flow_depth = 0i32;
    // Where this line begins, and the column of its last key or dash: a block
    // scalar runs while its lines are indented past that column.
    let mut line_at = 0;
    let mut parent_col = 0;
    let mut in_block_scalar = false;

    let push = |out: &mut Vec<Lexeme>, k: SyntaxKind, s: &str| out.push((k, s.to_string()));

    while i < n {
        let start = i;
        let c = b[i];

        // newline
        if c == b'\n' {
            i += 1;
            push(&mut out, NEWLINE, &src[start..i]);
            if std::mem::take(&mut in_block_scalar) {
                i = lex_block_scalar(src, i, parent_col, &mut out);
            }
            line_at = i;
            line_start = true;
            node_start = true;
            continue;
        }
        if c == b'\r' {
            i += if b.get(i + 1) == Some(&b'\n') { 2 } else { 1 };
            push(&mut out, NEWLINE, &src[start..i]);
            if std::mem::take(&mut in_block_scalar) {
                i = lex_block_scalar(src, i, parent_col, &mut out);
            }
            line_at = i;
            line_start = true;
            node_start = true;
            continue;
        }

        // leading indent of a line
        if line_start && (c == b' ' || c == b'\t') {
            while i < n && (b[i] == b' ' || b[i] == b'\t') {
                i += 1;
            }
            push(&mut out, INDENT, &src[start..i]);
            line_start = false;
            continue;
        }
        line_start = false;

        // inter-token whitespace
        if c == b' ' || c == b'\t' {
            while i < n && (b[i] == b' ' || b[i] == b'\t') {
                i += 1;
            }
            push(&mut out, WHITESPACE, &src[start..i]);
            // whitespace does not by itself change node_start
            continue;
        }

        // comment: `#` at content start of line, or preceded by whitespace
        if c == b'#' {
            let prev = out.last().map(|(k, _)| *k);
            let comment_ok = matches!(prev, None | Some(NEWLINE) | Some(INDENT) | Some(WHITESPACE));
            if comment_ok {
                while i < n && b[i] != b'\n' && b[i] != b'\r' {
                    i += 1;
                }
                push(&mut out, COMMENT, &src[start..i]);
                continue;
            }
        }

        if node_start {
            // document markers, at column 0 only
            if i == line_at && (src[i..].starts_with("---") || src[i..].starts_with("...")) {
                let rest = &src[i + 3..];
                if rest.is_empty() || rest.starts_with([' ', '\t', '\n', '\r']) {
                    i += 3;
                    push(&mut out, DOC_MARKER, &src[start..i]);
                    continue;
                }
            }
            // block sequence indicator `- `
            if c == b'-' {
                let next = b.get(i + 1).copied();
                if matches!(
                    next,
                    None | Some(b' ') | Some(b'\t') | Some(b'\n') | Some(b'\r')
                ) {
                    i += 1;
                    push(&mut out, DASH, &src[start..i]);
                    parent_col = start - line_at;
                    // node_start stays true: `- - x`, `- key: v`
                    continue;
                }
            }
            // block scalar header
            if c == b'|' || c == b'>' {
                let mut j = i + 1;
                while j < n && matches!(b[j], b'+' | b'-' | b'0'..=b'9') {
                    j += 1;
                }
                let mut k = j;
                while k < n && (b[k] == b' ' || b[k] == b'\t') {
                    k += 1;
                }
                if k >= n || b[k] == b'\n' || b[k] == b'\r' || b[k] == b'#' {
                    i = j;
                    push(&mut out, BLOCK_HEADER, &src[start..i]);
                    in_block_scalar = flow_depth == 0;
                    node_start = false;
                    continue;
                }
            }
            // out-of-subset triggers
            if c == b'&' || c == b'*' || c == b'!' {
                i += 1;
                while i < n
                    && !matches!(b[i], b' ' | b'\t' | b'\n' | b'\r')
                    && !(flow_depth > 0 && matches!(b[i], b',' | b'[' | b']' | b'{' | b'}'))
                {
                    i += 1;
                }
                let kind = match c {
                    b'&' => ANCHOR,
                    b'*' => ALIAS,
                    _ => TAG,
                };
                push(&mut out, kind, &src[start..i]);
                // The node an anchor or tag is on starts after it.
                node_start = kind != ALIAS;
                continue;
            }
            if is_merge_key(&src[i..]) {
                i += 2;
                push(&mut out, MERGE, &src[start..i]);
                node_start = false;
                continue;
            }
        }

        // flow punctuation (open only meaningful at node_start; close/comma any time in flow)
        match c {
            b'{' if node_start => {
                i += 1;
                flow_depth += 1;
                push(&mut out, L_BRACE, &src[start..i]);
                node_start = true;
                continue;
            }
            b'[' if node_start => {
                i += 1;
                flow_depth += 1;
                push(&mut out, L_BRACK, &src[start..i]);
                node_start = true;
                continue;
            }
            b'}' if flow_depth > 0 => {
                i += 1;
                flow_depth -= 1;
                push(&mut out, R_BRACE, &src[start..i]);
                node_start = false;
                continue;
            }
            b']' if flow_depth > 0 => {
                i += 1;
                flow_depth -= 1;
                push(&mut out, R_BRACK, &src[start..i]);
                node_start = false;
                continue;
            }
            b',' if flow_depth > 0 => {
                i += 1;
                push(&mut out, COMMA, &src[start..i]);
                node_start = true;
                continue;
            }
            _ => {}
        }

        // mapping indicator `:` (followed by space / EOL, or a flow indicator in flow)
        if c == b':' {
            let next = b.get(i + 1).copied();
            let is_colon = matches!(
                next,
                None | Some(b' ') | Some(b'\t') | Some(b'\n') | Some(b'\r')
            ) || (flow_depth > 0
                && matches!(next, Some(b',') | Some(b'}') | Some(b']')))
                // JSON style: `{"a":1}`
                || (flow_depth > 0 && matches!(out.last(), Some((SINGLE | DOUBLE, _))));
            if is_colon {
                i += 1;
                push(&mut out, COLON, &src[start..i]);
                node_start = true;
                continue;
            }
        }

        if node_start && flow_depth == 0 {
            parent_col = start - line_at;
        }

        // single / double quoted (an unterminated one is an ERROR)
        let mut closed = false;
        if c == b'\'' {
            i += 1;
            while i < n {
                if b[i] == b'\'' {
                    if b.get(i + 1) == Some(&b'\'') {
                        i += 2; // escaped ''
                    } else {
                        i += 1;
                        closed = true;
                        break;
                    }
                } else if b[i] == b'\n' || b[i] == b'\r' {
                    break; // unterminated on this line
                } else {
                    i += 1;
                }
            }
            push(
                &mut out,
                if closed { SINGLE } else { ERROR },
                &src[start..i],
            );
            node_start = false;
            continue;
        }
        if c == b'"' {
            i += 1;
            while i < n {
                match b[i] {
                    b'\\' => {
                        i += 1;
                        if i < n {
                            i += 1;
                        }
                    }
                    b'"' => {
                        i += 1;
                        closed = true;
                        break;
                    }
                    b'\n' | b'\r' => break,
                    _ => i += 1,
                }
            }
            push(
                &mut out,
                if closed { DOUBLE } else { ERROR },
                &src[start..i],
            );
            node_start = false;
            continue;
        }

        // plain scalar run
        if !is_indicator(&src[i..]) {
            let scalar_start = i;
            while i < n {
                let ch = b[i];
                if ch == b'\n' || ch == b'\r' {
                    break;
                }
                // ` #` ends a plain scalar (trailing comment)
                if ch == b' ' || ch == b'\t' {
                    // peek the next non-space char
                    let mut j = i;
                    while j < n && (b[j] == b' ' || b[j] == b'\t') {
                        j += 1;
                    }
                    if j >= n || b[j] == b'\n' || b[j] == b'\r' {
                        break; // trailing whitespace → not part of scalar
                    }
                    if b[j] == b'#' {
                        break; // space then comment
                    }
                    // Nor is the space before a key's colon, or before the end
                    // of an item, part of the text.
                    if colon_ends_text(b, j, flow_depth > 0)
                        || (flow_depth > 0 && matches!(b[j], b',' | b'}' | b']'))
                    {
                        break;
                    }
                    i = j;
                    continue;
                }
                // `: ` (or `:` at EOL) ends the key/plain scalar
                if colon_ends_text(b, i, flow_depth > 0) {
                    break;
                }
                // An opening bracket inside the text is an ERROR.
                if flow_depth > 0 && matches!(ch, b',' | b'}' | b']' | b'{' | b'[') {
                    break;
                }
                i += 1;
            }
            if i > scalar_start {
                push(&mut out, PLAIN, &src[scalar_start..i]);
                node_start = false;
                continue;
            }
        }

        // anything else: a single ERROR byte (kept lossless)
        i += 1;
        push(&mut out, ERROR, &src[start..i]);
        node_start = false;
    }
    out
}

/// Is `b[i]` a `:` that ends a plain scalar: one before a space or the line end,
/// or in a flow collection before `,` or a closing bracket?
fn colon_ends_text(b: &[u8], i: usize, in_flow: bool) -> bool {
    b[i] == b':'
        && match b.get(i + 1) {
            None | Some(b' ' | b'\t' | b'\n' | b'\r') => true,
            Some(b',' | b'}' | b']') => in_flow,
            _ => false,
        }
}

/// Does `src` start with a character no plain scalar can start with? The lexer
/// has already taken those that open a node where one may begin.
fn is_indicator(src: &str) -> bool {
    match src.as_bytes()[0] {
        b'@' | b'`' | b'%' | b',' | b']' | b'}' | b'|' | b'>' | b'#' => true,
        b'?' => src[1..].is_empty() || src[1..].starts_with([' ', '\t', '\r', '\n']),
        _ => false,
    }
}

/// `<<` counts as a merge key only where a key can be: before a `:`.
fn is_merge_key(src: &str) -> bool {
    src.strip_prefix("<<")
        .and_then(|s| s.trim_start_matches([' ', '\t']).strip_prefix(':'))
        .is_some_and(|s| s.is_empty() || s.starts_with([' ', '\t', '\r', '\n']))
}

/// The body of a block scalar whose header line ends at `i`, as plain text: blank
/// lines, and lines indented past `parent_col` (the rule `parse_block_scalar`
/// goes by). Returns where the body ends.
fn lex_block_scalar(src: &str, mut i: usize, parent_col: usize, out: &mut Vec<Lexeme>) -> usize {
    while i < src.len() {
        let line = &src[i..];
        let end = line.find(['\r', '\n']).unwrap_or(line.len());
        let indent = end - line[..end].trim_start_matches([' ', '\t']).len();
        if indent < end && indent <= parent_col {
            break;
        }
        let newline = match &line[end..] {
            rest if rest.starts_with("\r\n") => 2,
            rest => usize::from(!rest.is_empty()),
        };
        for (kind, text) in [
            (SyntaxKind::INDENT, &line[..indent]),
            (SyntaxKind::PLAIN, &line[indent..end]),
            (SyntaxKind::NEWLINE, &line[end..end + newline]),
        ] {
            if !text.is_empty() {
                out.push((kind, text.to_string()));
            }
        }
        i += end + newline;
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::yaml::syntax::SyntaxNode;

    const CORPUS: &[(&str, &str)] = &[
        (
            "docker-compose",
            include_str!("../../../tests/fixtures/yaml/docker-compose.yaml"),
        ),
        (
            "github-actions",
            include_str!("../../../tests/fixtures/yaml/github-actions.yaml"),
        ),
        (
            "deployment",
            include_str!("../../../tests/fixtures/yaml/deployment.yaml"),
        ),
        (
            "helm-values",
            include_str!("../../../tests/fixtures/yaml/helm-values.yaml"),
        ),
        (
            "prometheus",
            include_str!("../../../tests/fixtures/yaml/prometheus.yaml"),
        ),
        (
            "simple-config",
            include_str!("../../../tests/fixtures/yaml/simple-config.yaml"),
        ),
        (
            "flow-style",
            include_str!("../../../tests/fixtures/yaml/flow-style.yaml"),
        ),
        (
            "scalars",
            include_str!("../../../tests/fixtures/yaml/scalars.yaml"),
        ),
        (
            "comments",
            include_str!("../../../tests/fixtures/yaml/comments.yaml"),
        ),
        (
            "tags-and-anchors",
            include_str!("../../../tests/fixtures/yaml/tags-and-anchors.yaml"),
        ),
    ];

    fn opaque_count(green: GreenNode) -> usize {
        SyntaxNode::new_root(green)
            .descendants()
            .filter(|n| n.kind() == SyntaxKind::OPAQUE)
            .count()
    }

    #[test]
    fn lex_is_lossless() {
        for (name, src) in CORPUS {
            let joined: String = lex(src).into_iter().map(|(_, t)| t).collect();
            assert_eq!(&joined, src, "lex not lossless for {name}");
        }
    }

    #[test]
    fn parse_roundtrips_byte_identical() {
        for (name, src) in CORPUS {
            let green = parse(src).unwrap_or_else(|e| panic!("parse {name} failed: {e}"));
            let got = SyntaxNode::new_root(green).to_string();
            assert_eq!(&got, src, "roundtrip mismatch for {name}");
        }
    }

    #[test]
    fn out_of_subset_is_fenced_opaque() {
        // docker-compose: x-common anchor block + two <<: merge entries  → 3 opaque
        let dc = parse(CORPUS[0].1).unwrap();
        assert!(
            opaque_count(dc) >= 3,
            "docker-compose anchors/merges not fenced"
        );
        // tags-and-anchors: anchor blocks, merge, tags, aliases → several opaque
        let ta = parse(CORPUS[9].1).unwrap();
        assert!(opaque_count(ta) >= 5, "tags/anchors/aliases not fenced");
        // a subset-only file has zero opaque nodes
        let simple = parse(CORPUS[5].1).unwrap();
        assert_eq!(
            opaque_count(simple),
            0,
            "simple-config should be fully in subset"
        );
    }

    #[test]
    fn out_of_subset_inside_a_flow_collection_fences_the_collection() {
        // `parse_flow_*_body` has no case for an anchor/alias/tag, so those used
        // to float as bare tokens no projected node ever covered: the construct
        // vanished from the tree (and an alias element shifted every later
        // ordinal). The whole collection is opaque instead.
        for src in [
            "g: [ &a 1, 2 ]\n",
            "g: [ *a, 2 ]\n",
            "g: [ !!str x, 2 ]\n",
            "g: { a: 1, b: *x }\n",
            "g: [ [1, *a], 2 ]\n",
        ] {
            let green = parse(src).unwrap();
            assert_eq!(
                opaque_count(green.clone()),
                1,
                "{src} should fence exactly one opaque span"
            );
            let root = SyntaxNode::new_root(green);
            assert!(
                !root
                    .descendants()
                    .any(|n| matches!(n.kind(), SyntaxKind::FLOW_MAP | SyntaxKind::FLOW_SEQ)),
                "{src} should yield no structured flow node"
            );
            assert_eq!(root.to_string(), src, "roundtrip {src}");
        }
        // A clean flow collection is untouched by the check.
        assert_eq!(opaque_count(parse("g: [ 1, 2 ]\n").unwrap()), 0);
    }

    #[test]
    fn multi_document_is_rejected() {
        let src = include_str!("../../../tests/fixtures/yaml/multi-doc.yaml");
        assert!(parse(src).is_err(), "multi-doc should be rejected at load");
    }

    #[test]
    fn flow_collections_parse_inline() {
        let green = parse(CORPUS[6].1).unwrap();
        let root = SyntaxNode::new_root(green);
        let has_flow = root
            .descendants()
            .any(|n| matches!(n.kind(), SyntaxKind::FLOW_MAP | SyntaxKind::FLOW_SEQ));
        assert!(has_flow, "flow-style.yaml should yield flow nodes");
        assert_eq!(opaque_count(parse(CORPUS[6].1).unwrap()), 0);
    }

    #[test]
    fn roundtrips_edge_cases() {
        for src in [
            "url: http://example.com\n",   // colon-not-indicator stays plain
            "tpl: ${{ matrix.os }}\n",     // braces mid-plain-scalar are literal
            "empty:\n",                    // implicit null value
            "nested:\n  - - 1\n  - - 2\n", // compact nested sequence
            "k: 'a''b'\n",                 // single-quote escape
            "k: \"a\\\"b\"\n",             // double-quote escape
            "- - a\n- - b\n",              // sequence of sequences
            "a:\n- x\n- y\n",              // seq at key indent (block, same column)
            "x: |-\n  no trailing nl\n",   // chomping indicator
            "  # leading-indented comment\nk: 1\n",
        ] {
            let green = parse(src).unwrap_or_else(|e| panic!("parse {src:?}: {e}"));
            assert_eq!(
                SyntaxNode::new_root(green).to_string(),
                src,
                "roundtrip {src:?}"
            );
        }
    }

    #[test]
    fn nested_flow_roundtrips_and_nests() {
        for src in [
            "server: {host: a, inner: {x: 1, y: 2}}\n",
            "items: [{a: 1}, {b: 2}]\n",
            "deep: {a: {b: {c: 1}}}\n",
            "mix: {list: [1, 2], name: x}\n",
            "trailing: {a: 1,}\n",
            "seq: [[1, 2], [3, 4]]\n",
            "empty: {}\n",
        ] {
            let green = parse(src).unwrap_or_else(|e| panic!("parse {src:?}: {e}"));
            assert_eq!(
                SyntaxNode::new_root(green).to_string(),
                src,
                "roundtrip {src:?}"
            );
        }
        // A nested flow map is a real child node, not a flat token run.
        let green = parse("server: {host: a, inner: {x: 1}}\n").unwrap();
        let root = SyntaxNode::new_root(green);
        let flow_maps = root
            .descendants()
            .filter(|n| n.kind() == SyntaxKind::FLOW_MAP)
            .count();
        assert_eq!(flow_maps, 2, "outer + nested FLOW_MAP expected");
        let flow_entries = root
            .descendants()
            .filter(|n| n.kind() == SyntaxKind::FLOW_ENTRY)
            .count();
        assert_eq!(flow_entries, 3, "host, inner, x");
    }

    #[test]
    fn smoke_small_inputs() {
        for src in [
            "key: value\n",
            "- a\n- b\n",
            "a:\n  b: 1\n  c: 2\n",
            "list:\n  - x\n  - y\n",
            "flow: {a: 1, b: 2}\n",
            "seq: [1, 2, 3]\n",
            "block: |\n  line one\n  line two\n",
            "folded: >\n  a b c\n",
            "ref: *anchor\n",
            "tagged: !!str 7\n",
            "",
            "# just a comment\n",
        ] {
            let green = parse(src).unwrap_or_else(|e| panic!("parse {src:?} failed: {e}"));
            assert_eq!(
                SyntaxNode::new_root(green).to_string(),
                src,
                "roundtrip {src:?}"
            );
        }
    }
}
