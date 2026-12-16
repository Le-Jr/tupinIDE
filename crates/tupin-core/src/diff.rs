//! Comparação de dois textos: blocos iguais e alterados, com destaque por palavra.

use similar::{Algorithm, ChangeTag, DiffOp, TextDiff};
use std::collections::HashMap;
use std::ops::Range;
use std::time::{Duration, Instant};

/// Linha maior que isto é cortada na tela.
const MAX_LINE: usize = 2_000;

#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub changed: bool,
    /// Linhas, base 0.
    pub old: Range<usize>,
    pub new: Range<usize>,
}

/// Trechos alterados dentro de uma linha, em bytes.
pub type Marks = HashMap<usize, Vec<Range<usize>>>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Diff {
    /// Linhas prontas para desenhar: tabs viram espaços.
    pub old: Vec<String>,
    pub new: Vec<String>,
    pub blocks: Vec<Block>,
    pub old_marks: Marks,
    pub new_marks: Marks,
    pub added: usize,
    pub removed: usize,
}

impl Diff {
    pub fn new(old: &str, new: &str, tab: usize) -> Diff {
        let (a, b): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
        let end = Instant::now() + Duration::from_secs(2);
        let ops = similar::capture_diff_slices_deadline(Algorithm::Patience, &a, &b, Some(end));
        let mut d = Diff {
            old: a.iter().map(|l| show(l, tab)).collect(),
            new: b.iter().map(|l| show(l, tab)).collect(),
            ..Default::default()
        };
        for op in ops {
            let (old, new) = (op.old_range(), op.new_range());
            let changed = !matches!(op, DiffOp::Equal { .. });
            if changed {
                d.removed += old.len();
                d.added += new.len();
                for (i, j) in old.clone().zip(new.clone()) {
                    if let Some((x, y)) = words(&d.old[i], &d.new[j]) {
                        d.old_marks.insert(i, x);
                        d.new_marks.insert(j, y);
                    }
                }
            }
            match d.blocks.last_mut() {
                Some(b) if b.changed == changed => {
                    b.old.end = old.end;
                    b.new.end = new.end;
                }
                _ => d.blocks.push(Block { changed, old, new }),
            }
        }
        d
    }

    pub fn changes(&self) -> usize {
        self.blocks.iter().filter(|b| b.changed).count()
    }
}

fn show(line: &str, tab: usize) -> String {
    let mut out = String::with_capacity(line.len());
    let mut col = 0;
    for c in line.chars().take(MAX_LINE) {
        if c == '\t' {
            let n = tab.max(1) - col % tab.max(1);
            out.extend(std::iter::repeat_n(' ', n));
            col += n;
        } else {
            out.push(c);
            col += 1;
        }
    }
    out
}

type Spans = Vec<Range<usize>>;

/// O que mudou entre duas linhas parecidas; `None` quando são diferentes demais.
fn words(a: &str, b: &str) -> Option<(Spans, Spans)> {
    let d = TextDiff::configure().timeout(Duration::from_millis(20)).diff_unicode_words(a, b);
    if d.ratio() < 0.4 {
        return None;
    }
    let (mut x, mut y) = (vec![], vec![]);
    let (mut i, mut j) = (0, 0);
    let push = |v: &mut Vec<Range<usize>>, r: Range<usize>| match v.last_mut() {
        Some(l) if l.end == r.start => l.end = r.end,
        _ => v.push(r),
    };
    for c in d.iter_all_changes() {
        let n = c.value().len();
        match c.tag() {
            ChangeTag::Equal => (i, j) = (i + n, j + n),
            ChangeTag::Delete => {
                push(&mut x, i..i + n);
                i += n;
            }
            ChangeTag::Insert => {
                push(&mut y, j..j + n);
                j += n;
            }
        }
    }
    Some((x, y))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_blocks_and_changed_words() {
        let d = Diff::new("a\nfn add(id, qty = 1) {\nc\n", "a\nfn add(id, qty = 2) {\nc\nd\n", 2);
        assert_eq!((d.added, d.removed, d.changes()), (2, 1, 2));
        assert_eq!(d.blocks[1], Block { changed: true, old: 1..2, new: 1..2 });
        assert_eq!(&d.old[1][d.old_marks[&1][0].clone()], "1");
        assert_eq!(&d.new[1][d.new_marks[&1][0].clone()], "2");
        assert_eq!(d.blocks[3], Block { changed: true, old: 3..3, new: 3..4 });
    }

    #[test]
    fn handles_tabs_empty_sides_and_accents() {
        let d = Diff::new("", "\tolá\n", 4);
        assert_eq!((d.new[0].as_str(), d.added, d.removed), ("    olá", 1, 0));
        assert!(Diff::new("", "", 2).blocks.is_empty());
        assert_eq!(Diff::new("a\n", "a\n", 2).changes(), 0);
        let d = Diff::new("preço é um\n", "preço é dois\n", 2);
        assert_eq!(&d.new[0][d.new_marks[&0][0].clone()], "dois");
        // troca total não ganha destaque por palavra
        assert!(Diff::new("abc def\n", "xyz 123 qwe\n", 2).new_marks.is_empty());
    }
}
