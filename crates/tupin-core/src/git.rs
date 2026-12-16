//! Git pelo executável do sistema: respeita config, hooks e credenciais do usuário.

use anyhow::{Result, bail};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub branch: String,
    pub ahead: usize,
    pub behind: usize,
    pub files: Vec<FileStatus>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FileStatus {
    /// Relativo à raiz do repositório.
    pub path: PathBuf,
    /// Nome antigo, quando foi renomeado.
    pub from: Option<PathBuf>,
    pub index: char,
    pub worktree: char,
}

impl FileStatus {
    pub fn staged(&self) -> bool {
        !matches!(self.index, ' ' | '?')
    }
    pub fn unstaged(&self) -> bool {
        self.worktree != ' '
    }
    pub fn letter(&self) -> char {
        match (self.index, self.worktree) {
            ('?', _) => 'N',
            (_, w) if w != ' ' => w,
            (i, _) => i,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Added,
    Modified,
    Deleted,
}

fn git(root: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .arg("--no-optional-locks")
        .arg("--literal-pathspecs")
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null())
        .output()?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let err = if err.is_empty() { String::from_utf8_lossy(&out.stdout).trim().to_string() } else { err };
        bail!(err);
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// `None` quando a pasta não é um repositório.
pub fn status(root: &Path) -> Option<Status> {
    git(root, &["status", "--porcelain=v1", "--branch", "-z", "--untracked-files=all", "--", "."])
        .ok()
        .map(|s| parse_status(&s))
}

fn parse_status(out: &str) -> Status {
    let mut st = Status::default();
    let mut parts = out.split('\0').filter(|p| !p.is_empty());
    while let Some(p) = parts.next() {
        if let Some(head) = p.strip_prefix("## ") {
            let head = head.strip_prefix("No commits yet on ").unwrap_or(head);
            let (names, counts) = head.split_once(" [").unwrap_or((head, ""));
            st.branch = names.split("...").next().unwrap_or_default().to_string();
            for c in counts.trim_end_matches(']').split(", ") {
                if let Some(n) = c.strip_prefix("ahead ") {
                    st.ahead = n.parse().unwrap_or(0);
                } else if let Some(n) = c.strip_prefix("behind ") {
                    st.behind = n.parse().unwrap_or(0);
                }
            }
            continue;
        }
        let mut c = p.chars();
        let (Some(index), Some(worktree), Some(path)) = (c.next(), c.next(), p.get(3..)) else { continue };
        let from = matches!(index, 'R' | 'C').then(|| parts.next()).flatten().map(PathBuf::from);
        st.files.push(FileStatus { path: path.into(), from, index, worktree });
    }
    st
}

/// Raiz do repositório: os caminhos do `status` são relativos a ela.
pub fn toplevel(root: &Path) -> Option<PathBuf> {
    git(root, &["rev-parse", "--show-toplevel"]).ok().map(|s| PathBuf::from(s.trim_end()))
}

pub fn stage(top: &Path, path: &Path) -> Result<()> {
    git(top, &["add", "-A", "--", &path.to_string_lossy()]).map(drop)
}

pub fn unstage(top: &Path, path: &Path) -> Result<()> {
    let p = path.to_string_lossy();
    if git(top, &["rev-parse", "--verify", "-q", "HEAD"]).is_ok() {
        git(top, &["reset", "-q", "HEAD", "--", &p]).map(drop)
    } else {
        git(top, &["rm", "-q", "--cached", "--", &p]).map(drop)
    }
}

pub fn commit(top: &Path, message: &str) -> Result<()> {
    git(top, &["commit", "-m", message]).map(drop)
}

pub fn stage_all(top: &Path, files: &[PathBuf]) -> Result<()> {
    let names: Vec<_> = files.iter().map(|f| f.to_string_lossy().into_owned()).collect();
    let mut args = vec!["add", "-A", "--"];
    args.extend(names.iter().map(String::as_str));
    git(top, &args).map(drop)
}

/// O arquivo no HEAD e no disco; lado que não existe vem vazio.
pub fn versions(top: &Path, file: &FileStatus) -> Result<(String, String)> {
    let name = file.from.as_ref().unwrap_or(&file.path).to_string_lossy().replace('\\', "/");
    let old = git(top, &["show", "--no-ext-diff", "--no-textconv", &format!("HEAD:{name}")]).unwrap_or_default();
    let path = top.join(&file.path);
    let new = match std::fs::symlink_metadata(&path) {
        Ok(m) if m.is_file() && m.len() > 20_000_000 => bail!("arquivo grande demais para comparar"),
        Ok(m) if m.is_file() => String::from_utf8_lossy(&std::fs::read(&path)?).into_owned(),
        _ => String::new(),
    };
    if old.contains('\0') || new.contains('\0') {
        bail!("arquivo binário: não há texto para comparar");
    }
    Ok((old, new))
}

/// Linhas somadas e removidas por arquivo, contra o HEAD.
pub fn numstat(root: &Path) -> HashMap<PathBuf, (usize, usize)> {
    git(root, &["diff", "--no-ext-diff", "--numstat", "-z", "HEAD"]).map(|s| parse_numstat(&s)).unwrap_or_default()
}

fn parse_numstat(out: &str) -> HashMap<PathBuf, (usize, usize)> {
    let mut map = HashMap::new();
    let mut parts = out.split('\0');
    while let Some(p) = parts.next() {
        let mut f = p.splitn(3, '\t');
        let (Some(a), Some(d), Some(name)) = (f.next(), f.next(), f.next()) else { continue };
        // renomeado: o nome vem vazio, seguido do antigo e do novo
        let name = if name.is_empty() { parts.nth(1).unwrap_or_default() } else { name };
        if let (Ok(a), Ok(d)) = (a.parse(), d.parse()) {
            map.insert(name.into(), (a, d));
        }
    }
    map
}

/// Linhas alteradas em relação ao HEAD (base 0), para marcar na margem.
pub fn line_changes(file: &Path) -> Vec<(usize, Change)> {
    let (Some(dir), Some(name)) = (file.parent(), file.file_name()) else { return vec![] };
    git(dir, &["diff", "--no-ext-diff", "-U0", "HEAD", "--", &name.to_string_lossy()])
        .map(|d| parse_hunks(&d))
        .unwrap_or_default()
}

fn parse_hunks(diff: &str) -> Vec<(usize, Change)> {
    let mut out = vec![];
    for line in diff.lines().filter_map(|l| l.strip_prefix("@@ -")) {
        let mut it = line.split(' ');
        let range = |s: &str| {
            let (a, b) = s.split_once(',').unwrap_or((s, "1"));
            (a.parse::<usize>().unwrap_or(0), b.parse::<usize>().unwrap_or(0))
        };
        let (_, removed) = range(it.next().unwrap_or_default());
        let (start, added) = range(it.next().unwrap_or_default().trim_start_matches('+'));
        if added == 0 {
            out.push((start.saturating_sub(1), Change::Deleted));
        } else {
            let kind = if removed == 0 { Change::Added } else { Change::Modified };
            out.extend((start..start + added).map(|l| (l.saturating_sub(1), kind)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_status_and_hunks() {
        let s = parse_status("## main...origin/main [ahead 2, behind 1]\0 M a b.rs\0R  new\0old\0?? x\0A  y\0");
        assert_eq!((s.branch.as_str(), s.ahead, s.behind, s.files.len()), ("main", 2, 1, 4));
        assert!(!s.files[0].staged() && s.files[1].staged() && !s.files[2].staged());
        assert_eq!(s.files[2].letter(), 'N');
        assert_eq!(s.files[1].from.as_deref(), Some(Path::new("old")));
        let n = parse_numstat("3\t1\ta b.rs\0-\t-\tfoto.png\x000\t2\t\0old\0new\0");
        assert_eq!((n.len(), n[Path::new("a b.rs")], n[Path::new("new")]), (2, (3, 1), (0, 2)));
        let h = parse_hunks("@@ -1,2 +1,2 @@\n@@ -5,0 +6 @@ fn\n@@ -9,3 +9,0 @@\n");
        assert_eq!(h, [(0, Change::Modified), (1, Change::Modified), (5, Change::Added), (8, Change::Deleted)]);
    }

    #[test]
    fn works_on_a_real_repository() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        assert!(status(p).is_none());
        git(p, &["init", "-q", "-b", "main"]).unwrap();
        git(p, &["config", "user.email", "t@example.com"]).unwrap();
        git(p, &["config", "user.name", "t"]).unwrap();
        git(p, &["config", "commit.gpgsign", "false"]).unwrap();
        std::fs::write(p.join("a.txt"), "1\n2\n").unwrap();
        let f = status(p).unwrap().files[0].clone();
        assert_eq!(versions(p, &f).unwrap(), (String::new(), "1\n2\n".into()));
        stage(p, &f.path).unwrap();
        unstage(p, &f.path).unwrap();
        assert!(!status(p).unwrap().files[0].staged());
        stage(p, &f.path).unwrap();
        commit(p, "um").unwrap();
        assert!(status(p).unwrap().files.is_empty());
        std::fs::write(p.join("a.txt"), "1\nx\n3\n").unwrap();
        let f = status(p).unwrap().files[0].clone();
        assert_eq!(versions(p, &f).unwrap(), ("1\n2\n".into(), "1\nx\n3\n".into()));
        assert_eq!(numstat(p)[Path::new("a.txt")], (2, 1));
        assert_eq!(line_changes(&p.join("a.txt")), [(1, Change::Modified), (2, Change::Modified)]);
    }
}
