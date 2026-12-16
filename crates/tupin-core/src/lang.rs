//! Linguagem de um arquivo: gramática, LSP e comentário de linha.

use crate::config::Config;
use crate::process::which;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lang {
    /// Chave usada em `[lsp.servers.<id>]`.
    pub id: &'static str,
    pub name: &'static str,
    /// Nome da gramática tree-sitter.
    pub grammar: &'static str,
    pub comment: Option<&'static str>,
}

const fn l(id: &'static str, name: &'static str, grammar: &'static str, comment: Option<&'static str>) -> Lang {
    Lang { id, name, grammar, comment }
}

pub fn detect(path: &Path) -> Lang {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_lowercase();
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
    let slashes = Some("//");
    let hash = Some("#");
    match name.as_str() {
        "makefile" => return l("make", "Makefile", "make", hash),
        "dockerfile" => return l("docker", "Dockerfile", "bash", hash),
        ".forceignore" | ".gitignore" | ".shopifyignore" => return l("text", "Ignore", "text", hash),
        _ => {}
    }
    match ext {
        "ts" | "mts" | "cts" => l("typescript", "TypeScript", "typescript", slashes),
        "tsx" => l("typescript", "TSX", "tsx", slashes),
        // a gramática TSX cobre JSX por completo
        "jsx" => l("typescript", "JSX", "tsx", slashes),
        "js" | "mjs" | "cjs" => l("typescript", "JavaScript", "javascript", slashes),
        // Apex é próximo o bastante de Java para o highlight
        "cls" | "trigger" | "apex" => l("apex", "Apex", "java", slashes),
        "soql" => l("soql", "SOQL", "sql", None),
        "cmp" | "app" | "page" | "component" | "auradoc" => l("html", "Salesforce Markup", "html", None),
        "liquid" => l("liquid", "Liquid", "html", None),
        "php" | "phtml" => l("php", "PHP", "php", slashes),
        "html" | "htm" => l("html", "HTML", "html", None),
        "xml" | "svg" => l("xml", "XML", "html", None),
        "vue" => l("vue", "Vue", "html", slashes),
        "svelte" => l("svelte", "Svelte", "svelte", slashes),
        "astro" => l("astro", "Astro", "astro", slashes),
        "css" => l("css", "CSS", "css", None),
        "scss" | "sass" | "less" => l("css", "SCSS", "css", slashes),
        "json" | "jsonc" | "webmanifest" => l("json", "JSON", "json", None),
        "graphql" | "gql" => l("graphql", "GraphQL", "graphql", hash),
        "md" | "mdx" | "markdown" => l("markdown", "Markdown", "markdown", None),
        "yml" | "yaml" => l("yaml", "YAML", "yaml", hash),
        "toml" => l("toml", "TOML", "toml", hash),
        "sh" | "bash" | "zsh" | "env" => l("bash", "Shell", "bash", hash),
        "py" => l("python", "Python", "python", hash),
        "rs" => l("rust", "Rust", "rust", slashes),
        "go" => l("go", "Go", "go", slashes),
        "java" => l("java", "Java", "java", slashes),
        "rb" => l("ruby", "Ruby", "ruby", hash),
        "c" | "h" => l("c", "C", "c", slashes),
        "cpp" | "cc" | "hpp" => l("cpp", "C++", "cpp", slashes),
        "sql" => l("sql", "SQL", "sql", Some("--")),
        "lua" => l("lua", "Lua", "lua", Some("--")),
        "diff" | "patch" => l("diff", "Diff", "diff", None),
        _ => l("text", "Texto", "text", None),
    }
}

/// `languageId` do protocolo LSP.
pub fn lsp_language_id(path: &Path) -> &'static str {
    let lang = detect(path);
    match (lang.id, lang.name) {
        ("typescript", "JavaScript") => "javascript",
        ("typescript", "JSX") => "javascriptreact",
        ("typescript", "TSX") => "typescriptreact",
        ("css", "SCSS") => "scss",
        ("bash", _) => "shellscript",
        (id, _) => id,
    }
}

/// Comando do servidor, se configurado ou instalado.
pub fn server_command(id: &str, config: &Config) -> Option<Vec<String>> {
    if let Some(s) = config.lsp.servers.get(id) {
        return (!s.command.is_empty()).then(|| s.command.clone());
    }
    let candidates: &[&[&str]] = match id {
        "typescript" => &[&["vtsls", "--stdio"], &["typescript-language-server", "--stdio"]],
        "php" => &[&["intelephense", "--stdio"], &["phpactor", "language-server"]],
        "liquid" => &[&["shopify", "theme", "language-server"]],
        "css" => &[&["vscode-css-language-server", "--stdio"]],
        "html" => &[&["vscode-html-language-server", "--stdio"]],
        "json" => &[&["vscode-json-language-server", "--stdio"]],
        "svelte" => &[&["svelteserver", "--stdio"]],
        "astro" => &[&["astro-ls", "--stdio"]],
        "graphql" => &[&["graphql-lsp", "server", "-m", "stream"]],
        "yaml" => &[&["yaml-language-server", "--stdio"]],
        "bash" => &[&["bash-language-server", "start"]],
        "python" => &[&["pyright-langserver", "--stdio"], &["pylsp"]],
        "rust" => &[&["rust-analyzer"]],
        "go" => &[&["gopls"]],
        "apex" => return apex_server(),
        _ => &[],
    };
    candidates
        .iter()
        .find(|c| which(c[0]).is_some())
        .map(|c| c.iter().map(|s| s.to_string()).collect())
}

/// O servidor de Apex vem dentro da extensão oficial do VS Code; reaproveita se existir.
fn apex_server() -> Option<Vec<String>> {
    let java = which("java")?;
    let home = dirs::home_dir()?;
    let jar = [".vscode/extensions", ".vscode-oss/extensions", ".cursor/extensions"]
        .iter()
        .filter_map(|d| std::fs::read_dir(home.join(d)).ok())
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("salesforce.salesforcedx-vscode-apex-"))
        .flat_map(|e| ["dist/apex-jorje-lsp.jar", "out/apex-jorje-lsp.jar"].map(|p| e.path().join(p)))
        .filter(|p| p.is_file())
        .max()?;
    Some(vec![
        java.to_string_lossy().into(),
        "-cp".into(),
        jar.to_string_lossy().into(),
        "-Ddebug.internal.errors=true".into(),
        "-Ddebug.semantic.errors=false".into(),
        "apex.jorje.lsp.ApexLanguageServerLauncher".into(),
    ])
}
