//! Projeto: tipo, tarefas, listagem e busca.

use ignore::WalkBuilder;
use regex::RegexBuilder;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Salesforce,
    ShopifyTheme,
    ShopifyApp,
    WordPress,
    Web,
    Rust,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Salesforce => "Salesforce",
            Kind::ShopifyTheme => "Shopify Theme",
            Kind::ShopifyApp => "Shopify App",
            Kind::WordPress => "WordPress",
            Kind::Web => "Web",
            Kind::Rust => "Rust",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TaskDef {
    pub group: &'static str,
    pub label: String,
    pub command: String,
    /// Altera um ambiente remoto ou dados: vai para o terminal sem Enter, quem confirma é o usuário.
    pub remote: bool,
}

pub fn detect(root: &Path) -> Vec<Kind> {
    let has = |p: &str| root.join(p).exists();
    let mut kinds = vec![];
    if has("sfdx-project.json") {
        kinds.push(Kind::Salesforce);
    }
    if has("layout/theme.liquid") || (has("sections") && has("config/settings_schema.json")) {
        kinds.push(Kind::ShopifyTheme);
    }
    if files_with_ext(root, "toml").iter().any(|p| file_name(p).starts_with("shopify.app")) {
        kinds.push(Kind::ShopifyApp);
    }
    if has("wp-config.php")
        || has("wp-content")
        || has("wp-config-sample.php")
        || head(&root.join("style.css")).contains("Theme Name:")
        || files_with_ext(root, "php").iter().any(|p| head(p).contains("Plugin Name:"))
    {
        kinds.push(Kind::WordPress);
    }
    if has("package.json") {
        kinds.push(Kind::Web);
    }
    if has("Cargo.toml") {
        kinds.push(Kind::Rust);
    }
    kinds
}

fn head(p: &Path) -> String {
    use std::io::Read;
    let mut buf = vec![];
    if let Ok(f) = std::fs::File::open(p) {
        let _ = f.take(8192).read_to_end(&mut buf);
    }
    String::from_utf8_lossy(&buf).into_owned()
}

fn file_name(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn files_with_ext(root: &Path, ext: &str) -> Vec<PathBuf> {
    std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == ext) && p.is_file())
        .collect()
}

pub fn tasks(root: &Path, kinds: &[Kind]) -> Vec<TaskDef> {
    let mut out = vec![];
    let mut add = |group, list: &[(&str, &str, bool)]| {
        out.extend(list.iter().map(|(label, command, remote)| TaskDef {
            group,
            label: label.to_string(),
            command: command.to_string(),
            remote: *remote,
        }));
    };
    for kind in kinds {
        match kind {
            Kind::Salesforce => add(
                "Salesforce",
                &[
                    ("Abrir org", "sf org open", false),
                    ("Listar orgs", "sf org list", false),
                    ("Diferenças com a org", "sf project retrieve preview", false),
                    ("Baixar mudanças", "sf project retrieve start", true),
                    ("Simular deploy", "sf project deploy start --dry-run", true),
                    ("Deploy", "sf project deploy start", true),
                    ("Testes Apex", "sf apex run test --code-coverage --result-format human --wait 20", true),
                    ("Logs ao vivo", "sf apex tail log --color", false),
                ],
            ),
            Kind::ShopifyTheme => add(
                "Shopify Theme",
                &[
                    ("Desenvolver", "shopify theme dev", false),
                    ("Verificar (theme check)", "shopify theme check", false),
                    ("Listar temas", "shopify theme list", false),
                    ("Baixar tema", "shopify theme pull", true),
                    ("Enviar tema", "shopify theme push", true),
                ],
            ),
            Kind::ShopifyApp => add(
                "Shopify App",
                &[
                    ("Desenvolver", "shopify app dev", false),
                    ("Informações", "shopify app info", false),
                    ("Gerar extensão", "shopify app generate extension", true),
                    ("Deploy", "shopify app deploy", true),
                ],
            ),
            Kind::WordPress => add(
                "WordPress",
                &[
                    ("Servidor local", "wp server", false),
                    ("Plugins", "wp plugin list", false),
                    ("Limpar cache", "wp cache flush", true),
                    ("Exportar banco", "wp db export", true),
                ],
            ),
            Kind::Rust => add(
                "Rust",
                &[
                    ("Executar", "cargo run", false),
                    ("Testes", "cargo test", false),
                    ("Clippy", "cargo clippy --all-targets", false),
                ],
            ),
            Kind::Web => {}
        }
    }
    out.extend(scripts(root));
    out
}

fn scripts(root: &Path) -> Vec<TaskDef> {
    let has = |p: &str| root.join(p).exists();
    let pm = if has("pnpm-lock.yaml") {
        "pnpm"
    } else if has("yarn.lock") {
        "yarn"
    } else if has("bun.lock") || has("bun.lockb") {
        "bun"
    } else {
        "npm"
    };
    let json: serde_json::Value = std::fs::read_to_string(root.join("package.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let risky = ["deploy", "publish", "release", "push", "prod", "migrate"];
    json["scripts"]
        .as_object()
        .into_iter()
        .flatten()
        // o nome vira linha de shell: só aceita nomes simples
        .filter(|(n, _)| {
            !n.starts_with('-') && n.chars().all(|c| c.is_ascii_alphanumeric() || ":-_./@".contains(c))
        })
        .map(|(name, body)| TaskDef {
            group: "Scripts",
            label: name.clone(),
            command: format!("{pm} run {name}"),
            remote: risky.iter().any(|r| name.contains(r) || body.as_str().unwrap_or("").contains(r)),
        })
        .collect()
}

/// Arquivos do projeto, relativos à raiz, respeitando `.gitignore`.
pub fn files(root: &Path, limit: usize) -> Vec<PathBuf> {
    WalkBuilder::new(root)
        .hidden(false)
        .filter_entry(|e| !matches!(e.file_name().to_str(), Some(".git" | "node_modules" | ".sfdx" | ".sf")))
        .build()
        .flatten()
        .filter(|e| e.file_type().is_some_and(|t| t.is_file()))
        .filter_map(|e| e.path().strip_prefix(root).ok().map(Path::to_path_buf))
        .take(limit)
        .collect()
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub dir: bool,
}

/// Conteúdo de uma pasta: pastas primeiro, ordem alfabética.
pub fn list(dir: &Path) -> Vec<Entry> {
    let mut v: Vec<Entry> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| Entry {
            name: e.file_name().to_string_lossy().into_owned(),
            dir: e.path().is_dir(),
            path: e.path(),
        })
        .filter(|e| e.name != ".git")
        .collect();
    v.sort_by_cached_key(|e| (!e.dir, e.name.to_lowercase()));
    v
}

#[derive(Clone, Debug)]
pub struct Hit {
    pub path: PathBuf,
    pub line: usize,
    /// Intervalo do trecho encontrado, em bytes dentro de `text`.
    pub start: usize,
    pub end: usize,
    pub text: String,
}

pub fn search(root: &Path, query: &str, regex: bool, limit: usize) -> Result<Vec<Hit>, String> {
    if query.is_empty() {
        return Ok(vec![]);
    }
    let pattern = if regex { query.to_string() } else { regex::escape(query) };
    let re = RegexBuilder::new(&pattern)
        .case_insensitive(!query.chars().any(char::is_uppercase))
        .build()
        .map_err(|_| "expressão inválida".to_string())?;
    let mut hits = vec![];
    for rel in files(root, usize::MAX) {
        let path = root.join(&rel);
        if path.metadata().is_ok_and(|m| m.len() > 2_000_000) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        for (line, l) in text.lines().enumerate() {
            let Some(m) = re.find(l) else { continue };
            // linhas minificadas: mostra só a vizinhança
            let mut from = m.start().saturating_sub(60);
            while !l.is_char_boundary(from) {
                from -= 1;
            }
            let lead = &l[from..m.start()];
            let from = from + lead.len() - lead.trim_start().len();
            let shown: String = l[from..].chars().take(240).collect();
            let end = (m.end() - from).min(shown.len());
            let start = (m.start() - from).min(end);
            hits.push(Hit { path: rel.clone(), line, start, end, text: shown });
            if hits.len() >= limit {
                return Ok(hits);
            }
        }
    }
    Ok(hits)
}

/// Pontuação fuzzy; maior é melhor. `None` se não casar.
pub fn fuzzy(query: &str, candidate: &str) -> Option<i32> {
    let cand: Vec<char> = candidate.chars().collect();
    let base = cand.iter().rposition(|c| matches!(c, '/' | '\\')).map_or(0, |p| p + 1);
    let mut score = 0;
    // casa de trás para frente para favorecer o nome do arquivo
    let mut i = cand.len();
    let mut last = usize::MAX;
    for q in query.chars().rev().filter(|c| !c.is_whitespace()) {
        loop {
            if i == 0 {
                return None;
            }
            i -= 1;
            if cand[i].eq_ignore_ascii_case(&q) {
                break;
            }
        }
        let boundary = i == 0
            || !cand[i - 1].is_alphanumeric()
            || (cand[i].is_uppercase() && cand[i - 1].is_lowercase());
        score +=
            1 + 5 * i32::from(i + 1 == last) + 4 * i32::from(boundary) + 3 * i32::from(i >= base);
        last = i;
    }
    Some(score * 8 - cand.len() as i32 / 4)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_kinds_and_marks_remote_tasks() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        std::fs::write(p.join("sfdx-project.json"), "{}").unwrap();
        std::fs::write(p.join("shopify.app.prod.toml"), "").unwrap();
        std::fs::write(p.join("plugin.php"), "<?php /* Plugin Name: X */").unwrap();
        let pkg = r#"{"scripts":{"dev":"vite","up":"shopify app deploy","a;rm":"x"}}"#;
        std::fs::write(p.join("package.json"), pkg).unwrap();
        let k = detect(p);
        assert_eq!(k, [Kind::Salesforce, Kind::ShopifyApp, Kind::WordPress, Kind::Web]);
        let t = tasks(p, &k);
        assert!(t.iter().filter(|t| t.command.contains("deploy")).all(|t| t.remote));
        let npm: Vec<_> =
            t.iter().filter(|t| t.group == "Scripts").map(|t| (t.command.as_str(), t.remote)).collect();
        assert_eq!(npm, [("npm run dev", false), ("npm run up", true)]);
    }

    #[test]
    fn search_and_fuzzy() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("a.txt"), format!("x\n{}ação Foo", "é".repeat(50))).unwrap();
        let h = &search(d.path(), "foo", false, 10).unwrap()[0];
        assert_eq!((h.line, &h.text[h.start..h.end]), (1, "Foo"));
        assert!(search(d.path(), "Fooo", false, 10).unwrap().is_empty());
        assert!(search(d.path(), "(", true, 10).is_err());
        let best = fuzzy("main", "src/main.rs").unwrap();
        assert!(best > fuzzy("main", "src/domain/x.rs").unwrap());
        assert!(fuzzy("zz", "main").is_none());
    }
}
