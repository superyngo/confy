//! Random documents shared by the multi-row edit tests.

use confy_core::model::document::DocFormat;

use DocFormat::{Json, Toml, Yaml};

/// xorshift64: seeded, so a failure repeats.
pub struct Rng(pub u64);

impl Rng {
    pub fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
    pub fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }
}

enum Place {
    AfterDash,
    UnderKey,
}

/// Builds documents in which every scalar and comment holds a unique
/// six-digit number, so what survived an edit can be read off the text.
pub struct Gen {
    rng: Rng,
    next: usize,
    out: String,
}

impl Gen {
    pub fn document(format: DocFormat, seed: u64) -> String {
        let mut g = Gen {
            rng: Rng(seed),
            next: 100_000,
            out: String::new(),
        };
        match format {
            Json => {
                g.inline(Json, 0);
                g.out.push('\n');
            }
            Toml => g.toml(),
            Yaml => {
                g.yaml(0, 0, None);
                // Some files have no final newline.
                if g.rng.one_in(4) && !g.out.ends_with("\n\n") {
                    g.out.pop();
                }
            }
        }
        g.out
    }
    fn id(&mut self) -> usize {
        self.next += 1;
        self.next
    }
    fn comment(&mut self, pad: &str, mark: &str) {
        while self.rng.one_in(3) {
            let id = self.id();
            self.out.push_str(&format!("{pad}{mark} c{id}\n"));
        }
    }
    fn trailing(&mut self, mark: &str) {
        if self.rng.one_in(4) {
            let id = self.id();
            self.out.push_str(&format!(" {mark} t{id}"));
        }
    }

    /// `[…]` / `{…}` in JSON or TOML spelling.
    fn inline(&mut self, format: DocFormat, depth: usize) {
        let (mark, sep) = match format {
            Json => ("//", ": "),
            Toml => ("#", " = "),
            Yaml => ("#", ": "),
        };
        let table = self.rng.one_in(2);
        // TOML inline tables and YAML flow collections stay on one line.
        let multiline =
            format == Json && self.rng.one_in(2) || format == Toml && !table && self.rng.one_in(2);
        let pad = "  ".repeat(depth + 1);
        let n = self.rng.below(5);
        self.out.push(if table { '{' } else { '[' });
        if multiline {
            self.out.push('\n');
        }
        for i in 0..n {
            if multiline {
                self.comment(&pad, mark);
                self.out.push_str(&pad);
            }
            if table {
                let quote = if format == Json { "\"" } else { "" };
                self.out.push_str(&format!("{quote}k{i}{quote}{sep}"));
            }
            if depth < 3 && self.rng.one_in(3) {
                self.inline(format, depth + 1);
            } else {
                let id = self.id();
                self.out.push_str(&id.to_string());
            }
            if i + 1 < n {
                self.out.push(',');
                if !multiline {
                    self.out.push(' ');
                }
            }
            if multiline {
                self.trailing(mark);
                self.out.push('\n');
            }
        }
        if multiline {
            self.comment(&pad, mark);
            self.out.push_str(&"  ".repeat(depth));
        }
        self.out.push(if table { '}' } else { ']' });
    }

    fn toml_entries(&mut self) {
        for i in 0..self.rng.below(4) {
            self.comment("", "#");
            let dotted = ["", "d.", "d.e."][self.rng.below(3)];
            self.out.push_str(&format!("{dotted}k{i} = "));
            if self.rng.one_in(2) {
                self.inline(Toml, 0);
            } else {
                let id = self.id();
                self.out.push_str(&id.to_string());
            }
            self.trailing("#");
            self.out.push('\n');
            if self.rng.one_in(4) {
                self.out.push('\n');
            }
        }
    }

    fn toml(&mut self) {
        self.toml_entries();
        // Whether there is a `[[g]]` yet, and a `[[g.h]]` in the latest one.
        let (mut in_g, mut in_h) = (false, false);
        for i in 0..self.rng.below(7) {
            let header = match self.rng.below(8) {
                0 => format!("[s{i}]"),
                1 => format!("[p.s{i}]"),
                2 => format!("[p.t{i}]\nx = {}\n[p.t{i}.sub]", self.id()),
                4 if in_g => format!("[g.t{i}]"),
                5 if in_g => {
                    in_h = true;
                    "[[g.h]]".to_string()
                }
                6 if in_h => format!("[g.h.u{i}.v]"),
                _ => {
                    (in_g, in_h) = (true, false);
                    "[[g]]".to_string()
                }
            };
            self.out.push_str(&header);
            self.out.push('\n');
            self.toml_entries();
        }
    }

    /// A block map or list, its first entry behind the dash it belongs to when
    /// `on_dash`.
    /// A block at column `col`. `list` says that it starts right after a dash, or
    /// that it is a list lined up with its key.
    fn yaml(&mut self, depth: usize, col: usize, list: Option<Place>) {
        let pad = " ".repeat(col);
        let mut on_dash = matches!(list, Some(Place::AfterDash));
        let map = !matches!(list, Some(Place::UnderKey)) && self.rng.one_in(2);
        for i in 0..1 + self.rng.below(4) {
            if !on_dash {
                if self.rng.one_in(6) {
                    self.out.push('\n');
                }
                self.comment(&pad, "#");
                self.out.push_str(&pad);
            }
            on_dash = false;
            if map && self.rng.one_in(8) {
                let id = self.id();
                self.out.push_str(&format!("<<: *a{id}\n"));
                continue;
            }
            self.out.push_str(&match (map, self.rng.one_in(8)) {
                (true, true) => format!("\"k{i}\":"),
                (true, false) => format!("k{i}:"),
                _ => "-".into(),
            });
            match self.rng.below(if depth < 3 { 6 } else { 3 }) {
                0 => {
                    let id = self.id();
                    self.out.push_str(&format!(" {id}"));
                    self.trailing("#");
                    self.out.push('\n');
                }
                1 => {
                    self.out.push(' ');
                    self.inline(Yaml, 0);
                    self.out.push('\n');
                }
                2 => {
                    let head = ["|", ">-", "|+"][self.rng.below(3)];
                    self.out.push_str(&format!(" {head}\n"));
                    for text in ["[ {", "---", "\n", "# no comment", "\"'"] {
                        if self.rng.one_in(2) {
                            let id = self.id();
                            self.out.push_str(&match text {
                                "\n" => text.into(),
                                _ => format!("{pad}  {text} {id}\n"),
                            });
                        }
                    }
                }
                3 if !map => {
                    self.out.push(' ');
                    self.yaml(depth + 1, col + 2, Some(Place::AfterDash));
                }
                4 if map => {
                    self.out.push('\n');
                    self.yaml(depth + 1, col, Some(Place::UnderKey));
                }
                _ => {
                    self.out.push('\n');
                    self.yaml(depth + 1, col + 2, None);
                    // At the end of the block, sometimes indented a little less.
                    let pad = " ".repeat(col + 1 + self.rng.below(2));
                    if self.rng.one_in(3) {
                        self.comment(&pad, "#");
                    }
                }
            }
        }
    }
}

#[allow(dead_code)] // Not every test crate reads the numbers.
pub fn ids(text: &str) -> Vec<usize> {
    text.split(|c: char| !c.is_ascii_digit())
        .filter(|w| w.len() == 6)
        .map(|w| w.parse().unwrap())
        .collect()
}
