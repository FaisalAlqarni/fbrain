//! User-level config: named brains, the default brain and repo-to-brain mapping.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub struct BrainRef {
    pub name: String,
    pub path: PathBuf,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct UserConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
    /// Minutes without a request before the resident process exits (default 30).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serve_idle_minutes: Option<u64>,
    #[serde(default, rename = "brain")]
    pub brains: Vec<BrainEntry>,
    #[serde(default, rename = "map", skip_serializing_if = "Vec::is_empty")]
    pub maps: Vec<MapEntry>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct BrainEntry {
    pub name: String,
    pub path: PathBuf,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct MapEntry {
    pub repo_prefix: PathBuf,
    pub brain: String,
}

pub fn user_config_dir() -> Result<PathBuf> {
    pick_dir(
        env_dir("FBRAIN_CONFIG_DIR"),
        dirs::config_dir(),
        "config",
        "FBRAIN_CONFIG_DIR",
    )
}

/// Embedding model id: env `FBRAIN_MODEL`, else the brain's `.fbrain.toml` `model`, else the default.
pub fn model_id(brain: Option<&crate::brain::Brain>) -> String {
    env_nonempty("FBRAIN_MODEL")
        .or_else(|| brain.and_then(|b| b.config.model.clone()))
        .unwrap_or_else(|| crate::index::embed::DEFAULT_MODEL.to_string())
}

/// Cosine similarity above which a proposal counts as a conflict with a note.
/// The default comes from the gate in ADR 0004.
pub fn conflict_threshold(brain: Option<&crate::brain::Brain>) -> f32 {
    brain
        .and_then(|b| b.config.conflict_threshold)
        .unwrap_or(DEFAULT_CONFLICT_THRESHOLD)
}

/// Share of a proposal's distinct terms a note must match to count as a conflict when no
/// embeddings are available.
pub fn conflict_overlap_min(brain: Option<&crate::brain::Brain>) -> f32 {
    brain
        .and_then(|b| b.config.conflict_overlap_min)
        .unwrap_or(0.6)
}

/// `[lint]` in `.fbrain.toml`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LintConfig {
    /// Issues `lint --strict` accepts.
    #[serde(default)]
    pub allow: Vec<LintAllow>,
}

impl LintConfig {
    pub fn is_empty(&self) -> bool {
        self.allow.is_empty()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LintAllow {
    pub rule: String,
    pub path: String,
}

/// Whether the brain's `[lint] allow` list covers this rule on this note.
pub fn lint_allows(brain: &crate::brain::Brain, rule: &str, rel_path: &str) -> bool {
    brain
        .config
        .lint
        .allow
        .iter()
        .any(|a| a.rule == rule && a.path == rel_path)
}

/// `[projects.<name>] repos = [...]` in `.fbrain.toml`, in file order.
#[derive(Debug, Clone, Default)]
pub struct ProjectMap(pub Vec<(String, Vec<String>)>);

#[derive(Serialize, Deserialize)]
struct ProjectEntry {
    #[serde(default)]
    repos: Vec<String>,
}

impl ProjectMap {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl<'de> Deserialize<'de> for ProjectMap {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = ProjectMap;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a table of projects")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut m: A,
            ) -> Result<ProjectMap, A::Error> {
                let mut out = Vec::new();
                while let Some((k, v)) = m.next_entry::<String, ProjectEntry>()? {
                    out.push((k, v.repos));
                }
                Ok(ProjectMap(out))
            }
        }
        d.deserialize_map(V)
    }
}

impl Serialize for ProjectMap {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut m = s.serialize_map(Some(self.0.len()))?;
        for (k, repos) in &self.0 {
            m.serialize_entry(
                k,
                &ProjectEntry {
                    repos: repos.clone(),
                },
            )?;
        }
        m.end()
    }
}

/// `/`-separated, with the Windows verbatim prefix dropped and case folded on Windows.
pub(crate) fn norm(p: &str) -> String {
    let s = p.replace('\\', "/");
    let s = s.strip_prefix("//?/").unwrap_or(&s).to_string();
    if cfg!(windows) {
        s.to_lowercase()
    } else {
        s
    }
}

/// `p` as a user would write it: Windows' canonical `\\?\C:\x` becomes `C:\x` and
/// `\\?\UNC\host\share` becomes `\\host\share`. Other paths are unchanged.
pub fn plain_path(p: &Path) -> String {
    let s = p.to_string_lossy();
    if let Some(unc) = s.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{unc}");
    }
    match s.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => rest.to_string(),
        _ => s.into_owned(),
    }
}

/// The user's home folder. On Windows `USERPROFILE` comes first, as Node's `os.homedir()` reads it
/// (Claude Code and opencode find their config there); `dirs` asks the OS profile API only.
pub fn home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    if let Some(h) = std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(h));
    }
    dirs::home_dir()
}

/// `~` expanded and the existing part canonicalised; `dir` is the directory half of a glob.
fn canon(p: &str) -> String {
    let expanded = match (p.strip_prefix('~'), home_dir()) {
        (Some(rest), Some(h)) if rest.is_empty() || rest.starts_with(['/', '\\']) => {
            format!("{}{rest}", h.display())
        }
        _ => p.to_string(),
    };
    let path = PathBuf::from(&expanded);
    norm(&path.canonicalize().unwrap_or(path).to_string_lossy())
}

/// The first project, in file order, with a repo entry that is a path prefix of `cwd`.
/// A trailing `*` matches any suffix of the entry's last segment.
pub fn project_for(brain: &crate::brain::Brain, cwd: &Path) -> Option<String> {
    let cwd = norm(
        &cwd.canonicalize()
            .unwrap_or_else(|_| cwd.to_path_buf())
            .to_string_lossy(),
    );
    brain.config.projects.0.iter().find_map(|(name, repos)| {
        repos.iter().find_map(|repo| {
            let hit = match repo.strip_suffix('*') {
                Some(stem) => {
                    let (dir, last) = stem.rsplit_once(['/', '\\']).unwrap_or(("", stem));
                    let stem = format!("{}/{}", canon(dir).trim_end_matches('/'), norm(last));
                    cwd.starts_with(&stem)
                }
                None => {
                    let r = canon(repo);
                    let r = r.trim_end_matches('/');
                    cwd == r || cwd.starts_with(&format!("{r}/"))
                }
            };
            hit.then(|| name.clone())
        })
    })
}

pub const DEFAULT_SERVE_IDLE_MINUTES: u64 = 30;

/// Idle timeout of the resident process: env `FBRAIN_SERVE_IDLE_SECS` (tests), else the user
/// config's `serve_idle_minutes`, else 30 minutes.
pub fn serve_idle() -> Result<std::time::Duration> {
    if let Some(s) = env_nonempty("FBRAIN_SERVE_IDLE_SECS") {
        let secs: u64 = s
            .parse()
            .with_context(|| format!("FBRAIN_SERVE_IDLE_SECS is not a number: {s}"))?;
        return Ok(std::time::Duration::from_secs(secs));
    }
    let mins = UserConfig::load()?
        .serve_idle_minutes
        .unwrap_or(DEFAULT_SERVE_IDLE_MINUTES);
    Ok(std::time::Duration::from_secs(mins.saturating_mul(60)))
}

pub const DEFAULT_CONFLICT_THRESHOLD: f32 = 0.50;

/// Search token budget: the brain's `.fbrain.toml` `token_budget`, else 4000.
pub fn token_budget(brain: Option<&crate::brain::Brain>) -> usize {
    brain
        .and_then(|b| b.config.token_budget)
        .unwrap_or(crate::search::DEFAULT_BUDGET)
}

fn env_nonempty(var: &str) -> Option<String> {
    std::env::var(var).ok().filter(|v| !v.is_empty())
}

pub fn cache_dir() -> Result<PathBuf> {
    pick_dir(
        env_dir("FBRAIN_CACHE_DIR"),
        dirs::cache_dir(),
        "cache",
        "FBRAIN_CACHE_DIR",
    )
}

/// The env override wins; with no override and no OS dir, fail instead of writing into the cwd.
fn pick_dir(env: Option<PathBuf>, os: Option<PathBuf>, what: &str, var: &str) -> Result<PathBuf> {
    match (env, os) {
        (Some(d), _) => Ok(d),
        (None, Some(d)) => Ok(d.join("fbrain")),
        (None, None) => bail!("cannot find the {what} directory; set {var}"),
    }
}

fn env_dir(var: &str) -> Option<PathBuf> {
    std::env::var_os(var)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// The user config file.
pub fn config_file() -> Result<PathBuf> {
    Ok(user_config_dir()?.join("config.toml"))
}

impl UserConfig {
    pub fn load() -> Result<Self> {
        let file = config_file()?;
        match std::fs::read_to_string(&file) {
            Ok(text) => toml::from_str(&text).map_err(|e: toml::de::Error| {
                bad_config(&file, &text, e.message(), e.span().map(|s| s.start))
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).with_context(|| format!("cannot read {}", file.display())),
        }
    }

    /// Writes through a temp file and a rename so a crash never leaves a half-written config.
    /// Only the keys this struct owns are replaced; other tables (`[llm]`), comments and the
    /// file mode stay as they are.
    pub fn save(&self) -> Result<()> {
        const OWNED: [&str; 4] = ["default", "serve_idle_minutes", "brain", "map"];
        let file = config_file()?;
        std::fs::create_dir_all(user_config_dir()?)?;
        let old = match std::fs::read_to_string(&file) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e).with_context(|| format!("cannot read {}", file.display())),
        };
        let mut doc: toml_edit::DocumentMut = old.parse().map_err(|e: toml_edit::TomlError| {
            bad_config(&file, &old, e.message(), e.span().map(|s| s.start))
        })?;
        let fresh: toml_edit::DocumentMut = toml::to_string_pretty(self)?.parse()?;
        for key in OWNED {
            match fresh.get(key) {
                Some(item) => doc[key] = item.clone(),
                None => {
                    doc.remove(key);
                }
            }
        }
        let tmp = file.with_extension("toml.tmp");
        write_like(&tmp, doc.to_string().as_bytes(), &file)?;
        std::fs::rename(&tmp, &file).with_context(|| format!("cannot write {}", file.display()))
    }

    /// Fails when `name` is taken and `force` is not set. Call before touching the filesystem.
    pub fn check_name_free(&self, name: &str, force: bool) -> Result<()> {
        if !force && self.brains.iter().any(|b| b.name == name) {
            bail!("brain name already registered: {name} (use --force to replace its path)");
        }
        Ok(())
    }

    /// Adds a brain; the first one becomes the default. An existing name needs `force`.
    pub fn register(&mut self, name: &str, path: &Path, force: bool) -> Result<()> {
        match self.brains.iter_mut().find(|b| b.name == name) {
            Some(_) if !force => {
                bail!("brain name already registered: {name} (use --force to replace its path)")
            }
            Some(b) => b.path = path.to_path_buf(),
            None => self.brains.push(BrainEntry {
                name: name.into(),
                path: path.to_path_buf(),
            }),
        }
        if self.default.is_none() {
            self.default = Some(name.into());
        }
        Ok(())
    }

    /// A registered name, else the string taken as a path.
    fn lookup(&self, name_or_path: &str) -> BrainRef {
        match self.brains.iter().find(|b| b.name == name_or_path) {
            Some(b) => BrainRef {
                name: b.name.clone(),
                path: b.path.clone(),
            },
            None => {
                let path = PathBuf::from(name_or_path);
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                BrainRef { name, path }
            }
        }
    }
}

/// Writes `bytes` to `path` with the permissions `like` has, if it exists. On Unix the file is
/// created with that mode so a key never sits in a wider file, even briefly.
fn write_like(path: &Path, bytes: &[u8], like: &Path) -> Result<()> {
    use std::io::Write;
    let mode = std::fs::metadata(like).map(|m| m.permissions()).ok();
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    if let Some(m) = &mode {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        opts.mode(m.mode());
    }
    let mut f = opts.open(path)?;
    if let Some(m) = mode {
        f.set_permissions(m)?;
    }
    f.write_all(bytes)?;
    Ok(())
}

/// A user config error with the position and no source line: the file may hold an API key, and
/// toml's own display quotes the offending line.
fn bad_config(file: &Path, text: &str, message: &str, offset: Option<usize>) -> anyhow::Error {
    let at = offset
        .map(|o| {
            let before = &text.as_bytes()[..o.min(text.len())];
            let line = before.iter().filter(|b| **b == b'\n').count() + 1;
            let col = before.iter().rev().take_while(|b| **b != b'\n').count() + 1;
            format!(" at line {line}, column {col}")
        })
        .unwrap_or_default();
    anyhow::anyhow!(
        "invalid user config {}{at}: {}",
        file.display(),
        safe_message(message)
    )
}

/// A toml or serde message without the value or name it quotes: `invalid type: string "x"`
/// becomes `invalid type`, `unknown field `x`` becomes `unknown field`.
pub fn safe_message(message: &str) -> String {
    for kind in [
        "invalid type",
        "invalid value",
        "invalid length",
        "unknown field",
    ] {
        if message.starts_with(kind) {
            return kind.to_string();
        }
    }
    message.to_string()
}

/// The `[llm]` table of the user config, and nothing else from that file.
pub fn llm_table() -> Result<Option<toml::Table>> {
    let file = config_file()?;
    let text = match std::fs::read_to_string(&file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("cannot read {}", file.display())),
    };
    let mut all: toml::Table = toml::from_str(&text).map_err(|e: toml::de::Error| {
        bad_config(&file, &text, e.message(), e.span().map(|s| s.start))
    })?;
    match all.remove("llm") {
        None => Ok(None),
        Some(toml::Value::Table(t)) => Ok(Some(t)),
        Some(_) => bail!("[llm] in {} must be a table", file.display()),
    }
}

pub const NO_BRAIN: &str = "no brain configured";

/// Precedence: explicit, env `FBRAIN_BRAIN`, first matching `[[map]]` for `cwd`, then `default`.
pub fn resolve_brain(explicit: Option<&str>, cwd: &Path) -> Result<BrainRef> {
    let cfg = UserConfig::load()?;
    if let Some(e) = explicit {
        return Ok(cfg.lookup(e));
    }
    if let Some(e) = std::env::var("FBRAIN_BRAIN").ok().filter(|v| !v.is_empty()) {
        return Ok(cfg.lookup(&e));
    }
    let cwd = cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf());
    for m in &cfg.maps {
        let prefix = m
            .repo_prefix
            .canonicalize()
            .unwrap_or_else(|_| m.repo_prefix.clone());
        if cwd.starts_with(&prefix) {
            return Ok(cfg.lookup(&m.brain));
        }
    }
    match &cfg.default {
        Some(d) => Ok(cfg.lookup(d)),
        None => bail!("{NO_BRAIN}: run `fbrain init <path>` or pass --brain"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_path_drops_only_the_windows_verbatim_prefix() {
        assert_eq!(plain_path(Path::new(r"\\?\C:\Users\a")), r"C:\Users\a");
        assert_eq!(
            plain_path(Path::new(r"\\?\UNC\host\share\x")),
            r"\\host\share\x"
        );
        assert_eq!(
            plain_path(Path::new(r"\\?\Volume{x}\a")),
            r"\\?\Volume{x}\a"
        );
        assert_eq!(plain_path(Path::new("/home/a")), "/home/a");
    }

    #[test]
    fn missing_env_and_os_dir_is_an_error() {
        let err = pick_dir(None, None, "config", "FBRAIN_CONFIG_DIR").unwrap_err();
        assert!(err.to_string().contains("FBRAIN_CONFIG_DIR"), "{err}");
    }

    #[test]
    fn serve_idle_minutes_is_read_from_the_user_config_and_optional() {
        let c: UserConfig = toml::from_str("serve_idle_minutes = 5\n").unwrap();
        assert_eq!(c.serve_idle_minutes, Some(5));
        let c: UserConfig = toml::from_str("").unwrap();
        assert_eq!(c.serve_idle_minutes, None);
        assert!(!toml::to_string(&c).unwrap().contains("serve_idle"));
    }

    #[test]
    fn env_dir_wins_over_os_dir() {
        let got = pick_dir(Some("/env".into()), Some("/os".into()), "config", "X").unwrap();
        assert_eq!(got, PathBuf::from("/env"));
    }
}
