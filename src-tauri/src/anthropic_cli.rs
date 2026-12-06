//! Détection / import des credentials Claude depuis la CLI Anthropic (`ant`)
//! et Claude Code (`claude`), plus variables d’environnement standards.
//!
//! Cas principal : `ant auth login` (OAuth profil) — fichiers sous
//! `%APPDATA%\Anthropic\credentials\<profil>.json` (Windows natif) ou
//! `~/.config/anthropic/credentials/<profil>.json` (Linux/mac/WSL).
//! Install officielle curl|tar → `/usr/local/bin/ant` ; zip Windows
//! `ant_*_windows_amd64.zip` → `ant.exe` (souvent `~\.local\bin` / PATH user).
//!
//! Sur Windows (app Tauri GUI), le PATH / les env du process ne reflètent
//! souvent pas le terminal : on lit aussi le PATH utilisateur, les emplacements
//! d’install connus, et les credentials WSL (doc Anthropic : install `ant`
//! sous WSL sur Windows → login OAuth invisible depuis APPDATA natif).

use crate::db;
use crate::models::*;
use rusqlite::Connection;
use serde_json::Value;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Credential découvert localement (interne — jamais sérialisé vers le front).
struct FoundCredential {
    secret: String,
    source: &'static str,
    source_label: String,
    auth_kind: &'static str,
}

fn mask_secret(secret: &str) -> String {
    let t = secret.trim();
    if t.is_empty() {
        return String::new();
    }
    let last: String = t
        .chars()
        .rev()
        .take(4)
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    if t.starts_with("sk-ant-") {
        format!("sk-ant-…{last}")
    } else if t.len() > 8 {
        format!("…{last}")
    } else {
        "••••".into()
    }
}

fn auth_kind_for(secret: &str) -> &'static str {
    let t = secret.trim();
    if t.starts_with("sk-ant-api") {
        "api_key"
    } else {
        "oauth"
    }
}

/// Anthropic Messages : clé API → `x-api-key` ; token OAuth / autre → Bearer.
pub fn anthropic_uses_bearer(secret: &str) -> bool {
    auth_kind_for(secret) == "oauth"
}

fn strip_bom(raw: &str) -> &str {
    raw.strip_prefix('\u{feff}').unwrap_or(raw)
}

/// HOME peut être un chemin MSYS/Git Bash ; Claude Code Windows écrit sous USERPROFILE.
fn user_home_dir() -> PathBuf {
    #[cfg(windows)]
    {
        if let Ok(p) = env::var("USERPROFILE") {
            let p = p.trim();
            if !p.is_empty() {
                return PathBuf::from(p);
            }
        }
    }
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("."))
}

#[cfg(windows)]
fn system32_dir() -> PathBuf {
    env::var("SYSTEMROOT")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(|r| PathBuf::from(r).join("System32"))
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows\System32"))
}

#[cfg(windows)]
fn where_exe() -> PathBuf {
    system32_dir().join("where.exe")
}

#[cfg(windows)]
fn powershell_exe() -> PathBuf {
    system32_dir()
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe")
}

#[cfg(windows)]
fn wsl_exe() -> PathBuf {
    system32_dir().join("wsl.exe")
}

fn command_on_path_with_env(name: &str, path_override: Option<&str>) -> bool {
    #[cfg(windows)]
    {
        let mut cmd = Command::new(where_exe());
        cmd.arg(name)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if let Some(p) = path_override {
            cmd.env("PATH", p);
        }
        let Ok(out) = cmd.output() else {
            return false;
        };
        if !out.status.success() {
            return false;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        // Filtre l’alias Desktop « Claude.exe » sous WindowsApps (pas la CLI).
        text.lines().any(|line| {
            let l = line.trim();
            !l.is_empty()
                && !l
                    .to_ascii_lowercase()
                    .contains(r"\windowsapps\claude.exe")
        })
    }
    #[cfg(not(windows))]
    {
        let _ = path_override;
        Command::new("sh")
            .arg("-c")
            .arg(format!("command -v {name} >/dev/null 2>&1"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
}

#[cfg(windows)]
fn windows_user_env(name: &str) -> Option<String> {
    // Noms d’env contrôlés (pas d’entrée utilisateur) — évite l’injection PS.
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return None;
    }
    let script = format!("[Environment]::GetEnvironmentVariable('{name}','User')");
    let output = Command::new(powershell_exe())
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let val = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if val.is_empty() {
        None
    } else {
        Some(val)
    }
}

#[cfg(windows)]
fn windows_merged_path() -> Option<String> {
    let script = concat!(
        "$m=[Environment]::GetEnvironmentVariable('Path','Machine');",
        "$u=[Environment]::GetEnvironmentVariable('Path','User');",
        "(@($m,$u) | Where-Object { $_ -and $_.Trim() -ne '' }) -join ';'"
    );
    let output = Command::new(powershell_exe())
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let mut path = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if path.is_empty() {
        path = env::var("PATH").unwrap_or_default();
    }
    // Emplacements d’install Claude Code / npm / ant souvent absents du PATH GUI.
    let home = user_home_dir();
    let local = env::var("LOCALAPPDATA")
        .ok()
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join("AppData").join("Local"));
    let appdata = env::var("APPDATA")
        .ok()
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join("AppData").join("Roaming"));
    let extras = [
        home.join(".local").join("bin"),
        home.join("scoop").join("shims"),
        home.join(".cargo").join("bin"),
        home.join(".bun").join("bin"),
        local.join("Programs").join("ant"),
        local.join("Programs").join("ant").join("bin"),
        PathBuf::from(r"C:\ant"),
        PathBuf::from(r"C:\ProgramData\chocolatey\bin"),
        local.join("Microsoft").join("WinGet").join("Links"),
        local.join("Programs").join("claude"),
        local.join("Programs").join("claude").join("bin"),
        appdata.join("npm"),
        home.join("go").join("bin"),
    ];
    let mut parts: Vec<String> = extras
        .into_iter()
        .filter(|p| p.is_dir())
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    parts.push(path);
    Some(parts.join(";"))
}

/// Chemins connus du binaire officiel `ant` (release GitHub / curl|tar / zip).
fn known_ant_binary_paths() -> Vec<PathBuf> {
    let home = user_home_dir();
    #[cfg(windows)]
    {
        let local = env::var("LOCALAPPDATA")
            .ok()
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("AppData").join("Local"));
        let appdata = env::var("APPDATA")
            .ok()
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("AppData").join("Roaming"));
        vec![
            // Zip `ant_*_windows_amd64.zip` extrait manuellement
            home.join(".local").join("bin").join("ant.exe"),
            home.join("scoop").join("shims").join("ant.exe"),
            home.join(".cargo").join("bin").join("ant.exe"),
            home.join(".bun").join("bin").join("ant.exe"),
            local.join("Programs").join("ant").join("ant.exe"),
            local
                .join("Programs")
                .join("ant")
                .join("bin")
                .join("ant.exe"),
            PathBuf::from(r"C:\ant\ant.exe"),
            PathBuf::from(r"C:\Program Files\ant\ant.exe"),
            PathBuf::from(r"C:\ProgramData\chocolatey\bin\ant.exe"),
            local
                .join("Microsoft")
                .join("WinGet")
                .join("Links")
                .join("ant.exe"),
            appdata.join("npm").join("ant.cmd"),
            appdata.join("npm").join("ant.exe"),
            home.join("go").join("bin").join("ant.exe"),
        ]
    }
    #[cfg(not(windows))]
    {
        // curl|tar officiel → /usr/local/bin/ant ; Homebrew ; go install
        let mut v = vec![
            PathBuf::from("/usr/local/bin/ant"),
            PathBuf::from("/usr/bin/ant"),
            PathBuf::from("/opt/homebrew/bin/ant"),
            PathBuf::from("/usr/local/opt/ant/bin/ant"),
            home.join("go").join("bin").join("ant"),
            home.join(".local").join("bin").join("ant"),
        ];
        if let Ok(gopath) = env::var("GOPATH") {
            let p = PathBuf::from(gopath.trim()).join("bin").join("ant");
            if !v.iter().any(|x| x == &p) {
                v.push(p);
            }
        }
        v
    }
}

#[cfg(windows)]
fn windows_known_cli_present(name: &str) -> bool {
    let home = user_home_dir();
    let local = env::var("LOCALAPPDATA")
        .ok()
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join("AppData").join("Local"));
    let appdata = env::var("APPDATA")
        .ok()
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join("AppData").join("Roaming"));
    let candidates: Vec<PathBuf> = match name {
        "claude" => vec![
            home.join(".local").join("bin").join("claude.exe"),
            home.join("scoop").join("shims").join("claude.exe"),
            home.join(".cargo").join("bin").join("claude.exe"),
            home.join(".bun").join("bin").join("claude.exe"),
            local
                .join("Microsoft")
                .join("WinGet")
                .join("Links")
                .join("claude.exe"),
            local.join("Programs").join("claude").join("claude.exe"),
            local
                .join("Programs")
                .join("claude")
                .join("bin")
                .join("claude.exe"),
            PathBuf::from(r"C:\ProgramData\chocolatey\bin\claude.exe"),
            appdata.join("npm").join("claude.cmd"),
            appdata.join("npm").join("claude.exe"),
        ],
        "ant" => known_ant_binary_paths(),
        _ => Vec::new(),
    };
    candidates.iter().any(|p| p.is_file())
}

#[cfg(not(windows))]
fn unix_known_ant_present() -> bool {
    known_ant_binary_paths().iter().any(|p| p.is_file())
}

fn anthropic_config_dir() -> PathBuf {
    anthropic_config_dir_candidates()
        .into_iter()
        .next()
        .unwrap_or_else(|| user_home_dir().join(".config").join("anthropic"))
}

/// Dossiers possibles pour le profil `ant` (APPDATA natif + variantes Git Bash / Local).
fn anthropic_config_dir_candidates() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(d) = env::var("ANTHROPIC_CONFIG_DIR") {
        let p = PathBuf::from(d.trim());
        if !p.as_os_str().is_empty() {
            dirs.push(p);
        }
    }
    #[cfg(windows)]
    {
        let home = user_home_dir();
        if let Ok(appdata) = env::var("APPDATA") {
            dirs.push(PathBuf::from(appdata).join("Anthropic"));
        } else {
            dirs.push(
                home.join("AppData")
                    .join("Roaming")
                    .join("Anthropic"),
            );
        }
        let local = env::var("LOCALAPPDATA")
            .ok()
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("AppData").join("Local"));
        dirs.push(local.join("Anthropic"));
        // Install / login parfois fait depuis Git Bash → XDG sous USERPROFILE.
        dirs.push(home.join(".config").join("anthropic"));
        dirs.push(home.join(".anthropic"));
    }
    #[cfg(not(windows))]
    {
        if let Ok(xdg) = env::var("XDG_CONFIG_HOME") {
            let p = PathBuf::from(xdg.trim());
            if !p.as_os_str().is_empty() {
                dirs.push(p.join("anthropic"));
            }
        }
        dirs.push(user_home_dir().join(".config").join("anthropic"));
    }
    dirs
}

fn claude_config_dir() -> PathBuf {
    if let Ok(d) = env::var("CLAUDE_CONFIG_DIR") {
        let p = PathBuf::from(d.trim());
        if !p.as_os_str().is_empty() {
            return p;
        }
    }
    user_home_dir().join(".claude")
}

fn claude_json_path() -> PathBuf {
    // Avec CLAUDE_CONFIG_DIR, .claude.json vit dans ce dossier ; sinon ~./claude.json
    if let Ok(d) = env::var("CLAUDE_CONFIG_DIR") {
        let p = PathBuf::from(d.trim());
        if !p.as_os_str().is_empty() {
            return p.join(".claude.json");
        }
    }
    user_home_dir().join(".claude.json")
}

fn active_ant_profile_in(dir: &Path) -> String {
    if let Ok(p) = env::var("ANTHROPIC_PROFILE") {
        let p = p.trim().to_string();
        if !p.is_empty() {
            return p;
        }
    }
    let active = dir.join("active_config");
    if let Ok(raw) = fs::read_to_string(&active) {
        let name = strip_bom(&raw).trim();
        if !name.is_empty() {
            return name.to_string();
        }
    }
    "default".into()
}

fn read_json_file(path: &Path) -> Option<Value> {
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str(strip_bom(&raw)).ok()
}

fn extract_secret_from_ant_credentials(value: &Value) -> Option<String> {
    // Format SDK / ant auth login : { "type": "oauth_token", "access_token": "..." }
    if let Some(t) = value.get("access_token").and_then(|v| v.as_str()) {
        let t = t.trim();
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    if let Some(t) = value.get("accessToken").and_then(|v| v.as_str()) {
        let t = t.trim();
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    if let Some(t) = value.get("api_key").and_then(|v| v.as_str()) {
        let t = t.trim();
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    if let Some(t) = value.get("apiKey").and_then(|v| v.as_str()) {
        let t = t.trim();
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    None
}

fn extract_secret_from_claude_credentials(value: &Value) -> Option<String> {
    if let Some(oauth) = value.get("claudeAiOauth") {
        if let Some(t) = oauth.get("accessToken").and_then(|v| v.as_str()) {
            let t = t.trim();
            if !t.is_empty() {
                return Some(t.to_string());
            }
        }
        if let Some(t) = oauth.get("access_token").and_then(|v| v.as_str()) {
            let t = t.trim();
            if !t.is_empty() {
                return Some(t.to_string());
            }
        }
    }
    // Variante observée : { "claudeAi": { "access": "..." } }
    if let Some(ai) = value.get("claudeAi") {
        for key in ["accessToken", "access_token", "access"] {
            if let Some(t) = ai.get(key).and_then(|v| v.as_str()) {
                let t = t.trim();
                if !t.is_empty() {
                    return Some(t.to_string());
                }
            }
        }
    }
    if let Some(t) = value.get("apiKey").and_then(|v| v.as_str()) {
        let t = t.trim();
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    if let Some(t) = value.get("primaryApiKey").and_then(|v| v.as_str()) {
        let t = t.trim();
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    None
}

fn try_env(name: &str, source: &'static str, label: &str) -> Option<FoundCredential> {
    let val = env::var(name).ok().or_else(|| {
        #[cfg(windows)]
        {
            windows_user_env(name)
        }
        #[cfg(not(windows))]
        {
            None
        }
    })?;
    let secret = val.trim().to_string();
    if secret.is_empty() {
        return None;
    }
    Some(FoundCredential {
        auth_kind: auth_kind_for(&secret),
        secret,
        source,
        source_label: label.to_string(),
    })
}

fn credentials_path_from_ant_config_dir(dir: &Path, profile: &str) -> Option<PathBuf> {
    let config_path = dir.join("configs").join(format!("{profile}.json"));
    let value = read_json_file(&config_path)?;
    let path = value
        .get("authentication")
        .and_then(|a| a.get("credentials_path"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    Some(PathBuf::from(path))
}

fn found_from_ant_json(
    value: &Value,
    source: &'static str,
    source_label: String,
) -> Option<FoundCredential> {
    let secret = extract_secret_from_ant_credentials(value)?;
    Some(FoundCredential {
        auth_kind: auth_kind_for(&secret),
        secret,
        source,
        source_label,
    })
}

fn try_ant_credentials_in_dir(dir: &Path) -> Option<FoundCredential> {
    let profile = active_ant_profile_in(dir);
    if let Some(custom) = credentials_path_from_ant_config_dir(dir, &profile) {
        if let Some(value) = read_json_file(&custom) {
            if let Some(found) = found_from_ant_json(
                &value,
                "ant_cli",
                format!("CLI Anthropic (ant) — profil « {profile} » (credentials_path)"),
            ) {
                return Some(found);
            }
        }
    }
    let path = dir.join("credentials").join(format!("{profile}.json"));
    if let Some(value) = read_json_file(&path) {
        if let Some(found) = found_from_ant_json(
            &value,
            "ant_cli",
            format!("CLI Anthropic (ant) — profil « {profile} »"),
        ) {
            return Some(found);
        }
    }
    // Fallback : premier fichier credentials/*.json lisible
    let cred_dir = dir.join("credentials");
    let entries = fs::read_dir(&cred_dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Some(value) = read_json_file(&path) else {
            continue;
        };
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("?")
            .to_string();
        if let Some(found) = found_from_ant_json(
            &value,
            "ant_cli",
            format!("CLI Anthropic (ant) — profil « {stem} »"),
        ) {
            return Some(found);
        }
    }
    None
}

fn try_any_ant_credentials() -> Option<FoundCredential> {
    for dir in anthropic_config_dir_candidates() {
        if let Some(c) = try_ant_credentials_in_dir(&dir) {
            return Some(c);
        }
    }
    None
}

fn try_claude_code_credentials() -> Option<FoundCredential> {
    let mut candidates = vec![claude_config_dir().join(".credentials.json")];
    // Si HOME ≠ USERPROFILE (Git Bash), sonder les deux.
    let via_dirs = dirs::home_dir().map(|h| h.join(".claude").join(".credentials.json"));
    if let Some(p) = via_dirs {
        if !candidates.iter().any(|c| c == &p) {
            candidates.push(p);
        }
    }
    for path in candidates {
        let Some(value) = read_json_file(&path) else {
            continue;
        };
        let Some(secret) = extract_secret_from_claude_credentials(&value) else {
            continue;
        };
        return Some(FoundCredential {
            auth_kind: auth_kind_for(&secret),
            secret,
            source: "claude_code",
            source_label: "Claude Code (claude) — .credentials.json".into(),
        });
    }
    None
}

fn try_claude_json_primary_key() -> Option<FoundCredential> {
    let path = claude_json_path();
    let value = read_json_file(&path)?;
    let secret = value
        .get("primaryApiKey")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    Some(FoundCredential {
        auth_kind: auth_kind_for(&secret),
        secret,
        source: "claude_json",
        source_label: "Claude Code — primaryApiKey (.claude.json)".into(),
    })
}

/// `wsl -l` écrit souvent en UTF-16 LE — sans décodage, les noms de distros sont illisibles.
fn decode_wsl_list_output(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    let start = if bytes.starts_with(&[0xFF, 0xFE]) {
        2
    } else {
        0
    }
    .min(bytes.len());
    let body = &bytes[start..];
    if body.len() >= 2 && body.len() % 2 == 0 {
        let zero_high = body.chunks_exact(2).filter(|c| c[1] == 0).count();
        if zero_high * 2 >= body.len() / 2 {
            let u16s: Vec<u16> = body
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            return String::from_utf16_lossy(&u16s);
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}

fn is_ignored_wsl_distro(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("docker")
        || lower.contains("podman")
        || lower.contains("rancher")
        || lower == "docker-desktop"
        || lower == "docker-desktop-data"
}

#[cfg(windows)]
fn list_wsl_distros() -> Vec<String> {
    let output = Command::new(wsl_exe())
        .args(["-l", "-q"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output();
    let Ok(output) = output else {
        return Vec::new();
    };
    decode_wsl_list_output(&output.stdout)
        .lines()
        .map(|l| l.trim().trim_start_matches('\u{feff}').to_string())
        .filter(|l| !l.is_empty() && !is_ignored_wsl_distro(l))
        .collect()
}

#[cfg(windows)]
fn run_wsl_bash_in(distro: Option<&str>, script: &str) -> Option<String> {
    let mut cmd = Command::new(wsl_exe());
    if let Some(d) = distro {
        // Noms de distro contrôlés (liste WSL) — pas d’entrée utilisateur libre.
        if d.is_empty()
            || d.chars()
                .any(|c| !(c.is_ascii_alphanumeric() || "-_ .".contains(c)))
        {
            return None;
        }
        cmd.args(["-d", d]);
    }
    cmd.args(["-e", "bash", "-lc", script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let output = cmd.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&output.stdout).to_string();
    let t = strip_bom(&s).trim();
    if t.is_empty() {
        None
    } else {
        Some(t.to_string())
    }
}

#[cfg(windows)]
fn run_wsl_bash(script: &str) -> Option<String> {
    // Distro par défaut d’abord, puis chaque distro non-Docker (souvent la vraie Ubuntu).
    if let Some(s) = run_wsl_bash_in(None, script) {
        return Some(s);
    }
    for d in list_wsl_distros() {
        if let Some(s) = run_wsl_bash_in(Some(&d), script) {
            return Some(s);
        }
    }
    None
}

#[cfg(windows)]
fn try_wsl_env(name: &str, source: &'static str, label: &str) -> Option<FoundCredential> {
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return None;
    }
    let script = format!("printf '%s' \"${name}\"");
    let val = run_wsl_bash(&script)?;
    let secret = val.trim().to_string();
    if secret.is_empty() {
        return None;
    }
    Some(FoundCredential {
        auth_kind: auth_kind_for(&secret),
        secret,
        source,
        source_label: label.to_string(),
    })
}

#[cfg(windows)]
fn try_wsl_ant_credentials_in(distro: Option<&str>) -> Option<FoundCredential> {
    // Doc Anthropic : sur Windows, installer `ant` sous WSL → ~/.config/anthropic
    let profile = run_wsl_bash_in(
        distro,
        "if [ -n \"$ANTHROPIC_PROFILE\" ]; then printf '%s' \"$ANTHROPIC_PROFILE\"; \
         elif [ -f \"${ANTHROPIC_CONFIG_DIR:-$HOME/.config/anthropic}/active_config\" ]; then \
           tr -d '\\r\\n' < \"${ANTHROPIC_CONFIG_DIR:-$HOME/.config/anthropic}/active_config\"; \
         else printf 'default'; fi",
    )
    .unwrap_or_else(|| "default".into());
    let profile = profile.trim().to_string();
    if profile.is_empty()
        || profile
            .chars()
            .any(|c| !(c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.'))
    {
        return None;
    }
    // Suit credentials_path du profil si présent, sinon credentials/<profil>.json.
    let script = format!(
        "cfg=\"${{ANTHROPIC_CONFIG_DIR:-$HOME/.config/anthropic}}\"; \
         conf=\"$cfg/configs/{profile}.json\"; \
         if [ -f \"$conf\" ]; then \
           cp=$(sed -n 's/.*\"credentials_path\"[[:space:]]*:[[:space:]]*\"\\([^\"]*\\)\".*/\\1/p' \"$conf\" | head -1); \
           if [ -n \"$cp\" ] && [ -f \"$cp\" ]; then cat \"$cp\"; exit 0; fi; \
         fi; \
         f=\"$cfg/credentials/{profile}.json\"; \
         if [ -f \"$f\" ]; then cat \"$f\"; else \
           for g in \"$cfg/credentials\"/*.json; do \
             [ -f \"$g\" ] || continue; cat \"$g\"; break; \
           done; \
         fi"
    );
    let raw = run_wsl_bash_in(distro, &script)?;
    let value: Value = serde_json::from_str(strip_bom(&raw)).ok()?;
    let secret = extract_secret_from_ant_credentials(&value)?;
    let where_label = distro
        .map(|d| format!("via WSL:{d}"))
        .unwrap_or_else(|| "via WSL".into());
    Some(FoundCredential {
        auth_kind: auth_kind_for(&secret),
        secret,
        source: "ant_cli_wsl",
        source_label: format!("CLI Anthropic (ant) {where_label} — profil « {profile} »"),
    })
}

#[cfg(windows)]
fn try_wsl_ant_credentials() -> Option<FoundCredential> {
    if let Some(c) = try_wsl_ant_credentials_in(None) {
        return Some(c);
    }
    for d in list_wsl_distros() {
        if let Some(c) = try_wsl_ant_credentials_in(Some(&d)) {
            return Some(c);
        }
    }
    None
}

#[cfg(windows)]
fn try_wsl_claude_credentials_in(distro: Option<&str>) -> Option<FoundCredential> {
    let script = "cfg=\"${CLAUDE_CONFIG_DIR:-$HOME/.claude}\"; f=\"$cfg/.credentials.json\"; \
                  [ -f \"$f\" ] && cat \"$f\"";
    let raw = run_wsl_bash_in(distro, script)?;
    let value: Value = serde_json::from_str(strip_bom(&raw)).ok()?;
    let secret = extract_secret_from_claude_credentials(&value)?;
    let where_label = distro
        .map(|d| format!("via WSL:{d}"))
        .unwrap_or_else(|| "via WSL".into());
    Some(FoundCredential {
        auth_kind: auth_kind_for(&secret),
        secret,
        source: "claude_code_wsl",
        source_label: format!("Claude Code {where_label} — .credentials.json"),
    })
}

#[cfg(windows)]
fn try_wsl_claude_credentials() -> Option<FoundCredential> {
    if let Some(c) = try_wsl_claude_credentials_in(None) {
        return Some(c);
    }
    for d in list_wsl_distros() {
        if let Some(c) = try_wsl_claude_credentials_in(Some(&d)) {
            return Some(c);
        }
    }
    None
}

#[cfg(windows)]
fn try_wsl_unc_ant_or_claude() -> Option<FoundCredential> {
    // Lecture directe \\wsl$\ / \\wsl.localhost\ — utile si bash -lc échoue
    // (distro Docker par défaut) alors qu’Ubuntu a déjà un login ant.
    for root_name in [r"\\wsl$", r"\\wsl.localhost"] {
        let root = PathBuf::from(root_name);
        let Ok(distros) = fs::read_dir(&root) else {
            continue;
        };
        for entry in distros.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if is_ignored_wsl_distro(&name) {
                continue;
            }
            let distro_root = entry.path();
            let mut homes: Vec<PathBuf> = Vec::new();
            if let Ok(users) = fs::read_dir(distro_root.join("home")) {
                for user in users.flatten() {
                    homes.push(user.path());
                }
            }
            homes.push(distro_root.join("root"));
            for home in homes {
                let ant_dir = home.join(".config").join("anthropic");
                if let Some(found) = try_ant_credentials_in_dir(&ant_dir) {
                    return Some(FoundCredential {
                        auth_kind: found.auth_kind,
                        secret: found.secret,
                        source: "ant_cli_wsl_unc",
                        source_label: format!(
                            "CLI Anthropic (ant) via \\\\wsl$\\{name} — {}",
                            found.source_label
                        ),
                    });
                }
                let claude_path = home.join(".claude").join(".credentials.json");
                if let Some(value) = read_json_file(&claude_path) {
                    if let Some(secret) = extract_secret_from_claude_credentials(&value) {
                        return Some(FoundCredential {
                            auth_kind: auth_kind_for(&secret),
                            secret,
                            source: "claude_code_wsl_unc",
                            source_label: format!(
                                "Claude Code via \\\\wsl$\\{name} — .credentials.json"
                            ),
                        });
                    }
                }
            }
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn try_macos_keychain_claude() -> Option<FoundCredential> {
    let output = Command::new("security")
        .args(["find-generic-password", "-s", "Claude Code-credentials", "-w"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let raw = String::from_utf8_lossy(&output.stdout);
    let value: Value = serde_json::from_str(strip_bom(raw.trim())).ok()?;
    let secret = extract_secret_from_claude_credentials(&value)?;
    Some(FoundCredential {
        auth_kind: auth_kind_for(&secret),
        secret,
        source: "claude_code_keychain",
        source_label: "Claude Code (macOS Keychain)".into(),
    })
}

/// Ordre proche de la precedence Anthropic : env API key → env auth token →
/// Claude Code oauth env → ant credentials → Claude Code credentials → primaryApiKey.
/// Sur Windows : aussi env/fichiers WSL (install officielle `ant` sous WSL).
fn discover_credential() -> Option<FoundCredential> {
    try_env(
        "ANTHROPIC_API_KEY",
        "env_api_key",
        "Variable d’environnement ANTHROPIC_API_KEY",
    )
    .or_else(|| {
        try_env(
            "ANTHROPIC_AUTH_TOKEN",
            "env_auth_token",
            "Variable d’environnement ANTHROPIC_AUTH_TOKEN",
        )
    })
    .or_else(|| {
        try_env(
            "CLAUDE_CODE_OAUTH_TOKEN",
            "env_claude_oauth",
            "Variable d’environnement CLAUDE_CODE_OAUTH_TOKEN",
        )
    })
    .or_else(try_any_ant_credentials)
    .or_else(try_claude_code_credentials)
    .or_else(try_claude_json_primary_key)
    .or_else(|| {
        #[cfg(windows)]
        {
            try_wsl_env(
                "ANTHROPIC_API_KEY",
                "env_api_key_wsl",
                "WSL — ANTHROPIC_API_KEY",
            )
            .or_else(|| {
                try_wsl_env(
                    "ANTHROPIC_AUTH_TOKEN",
                    "env_auth_token_wsl",
                    "WSL — ANTHROPIC_AUTH_TOKEN",
                )
            })
            .or_else(|| {
                try_wsl_env(
                    "CLAUDE_CODE_OAUTH_TOKEN",
                    "env_claude_oauth_wsl",
                    "WSL — CLAUDE_CODE_OAUTH_TOKEN",
                )
            })
            .or_else(try_wsl_ant_credentials)
            .or_else(try_wsl_claude_credentials)
            .or_else(try_wsl_unc_ant_or_claude)
        }
        #[cfg(not(windows))]
        {
            None
        }
    })
    .or_else(|| {
        #[cfg(target_os = "macos")]
        {
            try_macos_keychain_claude()
        }
        #[cfg(not(target_os = "macos"))]
        {
            None
        }
    })
}

fn cli_presence() -> (bool, bool) {
    #[cfg(windows)]
    {
        let path = windows_merged_path();
        let path_ref = path.as_deref();
        let ant = command_on_path_with_env("ant", path_ref)
            || command_on_path_with_env("ant.exe", path_ref)
            || windows_known_cli_present("ant")
            || wsl_ant_binary_present();
        let claude = command_on_path_with_env("claude", path_ref)
            || command_on_path_with_env("claude.exe", path_ref)
            || windows_known_cli_present("claude")
            || wsl_claude_binary_present();
        (ant, claude)
    }
    #[cfg(not(windows))]
    {
        let ant = command_on_path_with_env("ant", None) || unix_known_ant_present();
        let claude = command_on_path_with_env("claude", None);
        (ant, claude)
    }
}

#[cfg(windows)]
fn wsl_binary_present(name: &str) -> bool {
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return false;
    }
    let script = format!(
        "(command -v {name} >/dev/null 2>&1 || [ -x /usr/local/bin/{name} ] || [ -x \"$HOME/.local/bin/{name}\" ]) && echo yes"
    );
    if run_wsl_bash_in(None, &script)
        .map(|s| s.trim() == "yes")
        .unwrap_or(false)
    {
        return true;
    }
    for d in list_wsl_distros() {
        if run_wsl_bash_in(Some(&d), &script)
            .map(|s| s.trim() == "yes")
            .unwrap_or(false)
        {
            return true;
        }
    }
    false
}

#[cfg(windows)]
fn wsl_ant_binary_present() -> bool {
    wsl_binary_present("ant")
}

#[cfg(windows)]
fn wsl_claude_binary_present() -> bool {
    wsl_binary_present("claude")
}

#[cfg(windows)]
fn wsl_probe_status() -> String {
    let wsl_path = wsl_exe();
    if !wsl_path.is_file() {
        return format!("{} absent", wsl_path.display());
    }
    let distros = list_wsl_distros();
    if distros.is_empty() {
        // Distro par défaut peut exister même si -l -q a échoué (UTF-16 / droits).
        let default_ant = run_wsl_bash_in(None, "command -v ant >/dev/null 2>&1 && echo yes")
            .map(|s| s.trim() == "yes")
            .unwrap_or(false);
        if default_ant {
            return "ok (distro défaut, ant=oui)".into();
        }
        return "aucune distro utilisable (ou Docker seul)".into();
    }
    let mut bits = Vec::new();
    for d in distros.iter().take(4) {
        let ant = run_wsl_bash_in(Some(d), "command -v ant >/dev/null 2>&1 && echo yes")
            .map(|s| s.trim() == "yes")
            .unwrap_or(false);
        let cred = run_wsl_bash_in(
            Some(d),
            "[ -f \"${ANTHROPIC_CONFIG_DIR:-$HOME/.config/anthropic}/credentials/default.json\" ] && echo yes",
        )
        .map(|s| s.trim() == "yes")
        .unwrap_or(false);
        bits.push(format!(
            "{d}(ant={} cred={})",
            if ant { "oui" } else { "non" },
            if cred { "oui" } else { "non" }
        ));
    }
    bits.join(", ")
}

fn probe_diagnostics(cli_ant: bool, cli_claude: bool) -> String {
    let ant_dirs = anthropic_config_dir_candidates();
    let ant_dir = ant_dirs
        .iter()
        .find(|d| d.is_dir())
        .cloned()
        .unwrap_or_else(anthropic_config_dir);
    let profile = active_ant_profile_in(&ant_dir);
    let ant_cred = ant_dir
        .join("credentials")
        .join(format!("{profile}.json"));
    let claude_cred = claude_config_dir().join(".credentials.json");
    let ant_bin = known_ant_binary_paths()
        .into_iter()
        .find(|p| p.is_file())
        .map(|p| format!("{} (ok)", p.display()))
        .unwrap_or_else(|| "aucun chemin connu".into());
    let base = [
        format!("binaire ant : {ant_bin}"),
        format!(
            "ant config : {} ({})",
            ant_dir.display(),
            if ant_dir.is_dir() {
                "dossier ok"
            } else {
                "absent"
            }
        ),
        format!(
            "credentials ant profil « {profile} » : {} ({})",
            ant_cred.display(),
            if ant_cred.is_file() {
                "fichier ok"
            } else {
                "absent"
            }
        ),
        format!(
            "Claude Code : {} ({})",
            claude_cred.display(),
            if claude_cred.is_file() {
                "fichier ok"
            } else {
                "absent"
            }
        ),
        format!(
            "PATH/GUI : ant={} claude={}",
            if cli_ant { "oui" } else { "non" },
            if cli_claude { "oui" } else { "non" }
        ),
    ]
    .join(" · ");
    #[cfg(windows)]
    {
        format!(
            "{base} · WSL : {} · Note : login WSL écrit ~/.config/anthropic (pas %APPDATA%\\Anthropic) — import via bash multi-distro + \\\\wsl$.",
            wsl_probe_status()
        )
    }
    #[cfg(not(windows))]
    {
        base
    }
}

/// URL console Anthropic pour créer une clé API (fallback si pas de CLI).
pub const ANTHROPIC_CONSOLE_KEYS_URL: &str =
    "https://console.anthropic.com/settings/keys";

fn resolve_native_ant_binary() -> Option<PathBuf> {
    for p in known_ant_binary_paths() {
        if p.is_file() {
            return Some(p);
        }
    }
    #[cfg(windows)]
    {
        let path = windows_merged_path();
        let path_ref = path.as_deref();
        // `where ant` → première ligne utilisable (System32 — PATH GUI souvent cassé)
        let mut cmd = Command::new(where_exe());
        cmd.arg("ant")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if let Some(p) = path_ref {
            cmd.env("PATH", p);
        }
        if let Ok(out) = cmd.output() {
            if out.status.success() {
                for line in String::from_utf8_lossy(&out.stdout).lines() {
                    let l = line.trim();
                    if l.is_empty() {
                        continue;
                    }
                    let pb = PathBuf::from(l);
                    if pb.is_file() {
                        return Some(pb);
                    }
                }
            }
        }
    }
    #[cfg(not(windows))]
    {
        if command_on_path_with_env("ant", None) {
            if let Ok(out) = Command::new("sh")
                .arg("-c")
                .arg("command -v ant")
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .output()
            {
                if out.status.success() {
                    let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    if !p.is_empty() {
                        let pb = PathBuf::from(&p);
                        if pb.is_file() {
                            return Some(pb);
                        }
                    }
                }
            }
        }
    }
    None
}

#[cfg(windows)]
fn spawn_ant_auth_login_windows(ant: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
    let mut cmd = Command::new(ant);
    cmd.args(["auth", "login"])
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .creation_flags(CREATE_NEW_CONSOLE);
    if let Some(path) = windows_merged_path() {
        cmd.env("PATH", path);
    }
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("Impossible de lancer `{ant}` auth login : {e}", ant = ant.display()))
}

#[cfg(windows)]
fn spawn_wsl_ant_auth_login() -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
    // `wsl -e ant` ignore souvent le PATH login (/usr/local/bin). On force bash -lc
    // et on cible une distro où `ant` existe (évite docker-desktop par défaut).
    let mut candidates: Vec<Option<String>> = vec![None];
    for d in list_wsl_distros() {
        candidates.push(Some(d));
    }
    let mut last_err = "ant introuvable sous WSL".to_string();
    for distro in candidates {
        let check = "(command -v ant >/dev/null 2>&1 || [ -x /usr/local/bin/ant ]) && echo yes";
        let has_ant = run_wsl_bash_in(distro.as_deref(), check)
            .map(|s| s.trim() == "yes")
            .unwrap_or(false);
        if !has_ant {
            continue;
        }
        let mut cmd = Command::new(wsl_exe());
        if let Some(ref d) = distro {
            cmd.args(["-d", d]);
        }
        cmd.args(["-e", "bash", "-lc", "ant auth login"])
            .stdin(Stdio::null())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .creation_flags(CREATE_NEW_CONSOLE);
        match cmd.spawn() {
            Ok(_) => return Ok(()),
            Err(e) => {
                last_err = match &distro {
                    Some(d) => format!("WSL:{d} → {e}"),
                    None => format!("WSL défaut → {e}"),
                };
            }
        }
    }
    Err(format!(
        "Impossible de lancer `wsl bash -lc 'ant auth login'` : {last_err}"
    ))
}

#[cfg(not(windows))]
fn spawn_ant_auth_login_unix(ant: &Path) -> Result<(), String> {
    // `ant auth login` ouvre le navigateur ; on détache sans tuer le process.
    Command::new(ant)
        .args(["auth", "login"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Impossible de lancer `{ant}` auth login : {e}", ant = ant.display()))
}

/// Lance la fenêtre de connexion Claude (`ant auth login` → navigateur OAuth).
/// Si la CLI est absente : renvoie l’URL console clés API (à ouvrir via opener).
pub fn start_anthropic_cli_login() -> AnthropicCliLoginLaunchResult {
    let (cli_ant_present, _) = cli_presence();

    #[cfg(windows)]
    {
        if let Some(ant) = resolve_native_ant_binary() {
            match spawn_ant_auth_login_windows(&ant) {
                Ok(()) => {
                    return AnthropicCliLoginLaunchResult {
                        method: "ant_auth_login".into(),
                        launched: true,
                        cli_ant_present: true,
                        used_wsl: false,
                        open_url: None,
                        message: format!(
                            "Fenêtre / console « ant auth login » lancée ({}) — le navigateur Anthropic doit s’ouvrir. Terminez la connexion, puis Détecter → Importer.",
                            ant.display()
                        ),
                    };
                }
                Err(e) => {
                    // Essaie WSL avant de tomber sur la console clés.
                    if wsl_ant_binary_present() {
                        match spawn_wsl_ant_auth_login() {
                            Ok(()) => {
                                return AnthropicCliLoginLaunchResult {
                                    method: "ant_auth_login".into(),
                                    launched: true,
                                    cli_ant_present: true,
                                    used_wsl: true,
                                    open_url: None,
                                    message: "Fenêtre WSL « ant auth login » lancée — le navigateur Anthropic doit s’ouvrir. Terminez la connexion, puis Détecter → Importer.".into(),
                                };
                            }
                            Err(e2) => {
                                return AnthropicCliLoginLaunchResult {
                                    method: "none".into(),
                                    launched: false,
                                    cli_ant_present: true,
                                    used_wsl: true,
                                    open_url: Some(ANTHROPIC_CONSOLE_KEYS_URL.into()),
                                    message: format!(
                                        "Échec lancement connexion Claude (natif : {e} ; WSL : {e2}). Ouvrez la console Anthropic pour coller une clé API, ou lancez `ant auth login` dans un terminal."
                                    ),
                                };
                            }
                        }
                    }
                    return AnthropicCliLoginLaunchResult {
                        method: "console_keys".into(),
                        launched: false,
                        cli_ant_present: true,
                        used_wsl: false,
                        open_url: Some(ANTHROPIC_CONSOLE_KEYS_URL.into()),
                        message: format!(
                            "Échec lancement `ant auth login` ({e}). Ouvrez la console Anthropic pour créer une clé API sk-ant-api…, ou lancez `ant auth login` dans un terminal."
                        ),
                    };
                }
            }
        }
        if wsl_ant_binary_present() {
            match spawn_wsl_ant_auth_login() {
                Ok(()) => {
                    return AnthropicCliLoginLaunchResult {
                        method: "ant_auth_login".into(),
                        launched: true,
                        cli_ant_present: true,
                        used_wsl: true,
                        open_url: None,
                        message: "Fenêtre WSL « ant auth login » lancée — le navigateur Anthropic doit s’ouvrir. Terminez la connexion, puis Détecter → Importer.".into(),
                    };
                }
                Err(e) => {
                    return AnthropicCliLoginLaunchResult {
                        method: "console_keys".into(),
                        launched: false,
                        cli_ant_present: true,
                        used_wsl: true,
                        open_url: Some(ANTHROPIC_CONSOLE_KEYS_URL.into()),
                        message: format!(
                            "Échec `wsl ant auth login` ({e}). Ouvrez la console Anthropic pour une clé API, ou lancez `ant auth login` sous WSL."
                        ),
                    };
                }
            }
        }
    }

    #[cfg(not(windows))]
    {
        if let Some(ant) = resolve_native_ant_binary() {
            match spawn_ant_auth_login_unix(&ant) {
                Ok(()) => {
                    return AnthropicCliLoginLaunchResult {
                        method: "ant_auth_login".into(),
                        launched: true,
                        cli_ant_present: true,
                        used_wsl: false,
                        open_url: None,
                        message: format!(
                            "Connexion Claude lancée (`{}` auth login) — le navigateur Anthropic doit s’ouvrir. Terminez la connexion, puis Détecter → Importer.",
                            ant.display()
                        ),
                    };
                }
                Err(e) => {
                    return AnthropicCliLoginLaunchResult {
                        method: "console_keys".into(),
                        launched: false,
                        cli_ant_present: true,
                        used_wsl: false,
                        open_url: Some(ANTHROPIC_CONSOLE_KEYS_URL.into()),
                        message: format!(
                            "Échec lancement `ant auth login` ({e}). Ouvrez la console Anthropic pour une clé API sk-ant-api…, ou lancez `ant auth login` dans un terminal."
                        ),
                    };
                }
            }
        }
    }

    AnthropicCliLoginLaunchResult {
        method: "console_keys".into(),
        launched: false,
        cli_ant_present,
        used_wsl: false,
        open_url: Some(ANTHROPIC_CONSOLE_KEYS_URL.into()),
        message: "CLI Anthropic (`ant`) introuvable (PATH GUI, chemins connus, WSL). La console clés API s’ouvre : créez une clé sk-ant-api…, collez-la ci-dessous, Fournisseur = Claude, puis Enregistrer Hector. Sinon installez `ant` (Windows ou WSL), relancez SasCompta, puis Connecter Claude.".into(),
    }
}

pub fn detect_anthropic_cli_credentials() -> AnthropicCliDetectResult {
    let (cli_ant_present, cli_claude_present) = cli_presence();
    match discover_credential() {
        Some(found) => {
            let hint = mask_secret(&found.secret);
            // Ne remonter que source / masque — le secret reste local à `found`.
            let source = found.source.to_string();
            let source_label = found.source_label.clone();
            let auth_kind = found.auth_kind.to_string();
            // Libère le secret avant le return (évite toute fuite accidentelle).
            std::mem::drop(found);
            AnthropicCliDetectResult {
                found: true,
                source: Some(source),
                source_label: Some(source_label.clone()),
                auth_kind: Some(auth_kind),
                hint: Some(hint.clone()),
                cli_ant_present,
                cli_claude_present,
                message: format!(
                    "Credential Claude détecté ({source_label}) — {hint}. Confirmez pour l’importer chiffré dans le vault workspace."
                ),
            }
        }
        None => {
            let diag = probe_diagnostics(cli_ant_present, cli_claude_present);
            let message = if !cli_ant_present && !cli_claude_present {
                format!(
                    "Aucune CLI `ant` / `claude` ni credential importable (env utilisateur, \
                     %APPDATA%\\Anthropic, %USERPROFILE%\\.claude, ~/.config/anthropic WSL, \\\\wsl$). \
                     Chemin immédiat : créez une clé sur console.anthropic.com → collez \
                     sk-ant-api… ci-dessous → Fournisseur Claude → Enregistrer Hector. \
                     Sinon : `ant auth login` (Windows ou WSL) puis Détecter → Importer, \
                     ou ANTHROPIC_API_KEY en variable utilisateur Windows. Détail : {diag}"
                )
            } else if cli_ant_present {
                format!(
                    "CLI Anthropic (`ant`) détectée, mais aucun credential importable. \
                     Cliquez Connecter Claude (ou `ant auth login` / WSL), terminez l’OAuth, \
                     puis Détecter à nouveau — ou collez une clé sk-ant-api… ci-dessous. \
                     Détail : {diag}"
                )
            } else {
                format!(
                    "Claude Code (`claude`) détecté, mais aucun credential importable \
                     (%USERPROFILE%\\.claude\\.credentials.json / WSL manquant). \
                     Connectez-vous (`claude` puis /login) ou collez une clé sk-ant-api…. \
                     Détail : {diag}"
                )
            };
            AnthropicCliDetectResult {
                found: false,
                source: None,
                source_label: None,
                auth_kind: None,
                hint: None,
                cli_ant_present,
                cli_claude_present,
                message,
            }
        }
    }
}

pub fn import_anthropic_cli_credentials(
    conn: &Connection,
    confirmed: bool,
) -> db::DbResult<AnthropicCliImportResult> {
    if !confirmed {
        return Err(
            "Confirmation requise avant d’écrire la clé Claude dans le vault workspace.".into(),
        );
    }
    let found = discover_credential().ok_or_else(|| {
        "Aucun credential Claude/Anthropic trouvé localement (CLI absente ou non connectée). Utilisez la saisie manuelle."
            .to_string()
    })?;
    let hint = mask_secret(&found.secret);
    let source_label = found.source_label.clone();
    let auth_kind = found.auth_kind.to_string();
    // Toujours forcer Messages API Anthropic + modèle Claude — purge
    // leftovers OpenAI / gpt-*-mini éventuellement encore en meta.
    let settings = db::brain::set_brain_settings(
        conn,
        &BrainSettingsInput {
            api_base: Some(db::brain::DEFAULT_API_BASE.into()),
            api_model: Some(db::brain::DEFAULT_MODEL.into()),
            api_key: Some(found.secret),
            tts_enabled: None,
        },
    )?;
    debug_assert!(
        settings.api_base.contains("anthropic"),
        "import Claude doit pointer api.anthropic.com"
    );
    debug_assert!(
        settings.api_model.starts_with("claude-"),
        "import Claude ne doit pas laisser gpt-*"
    );
    Ok(AnthropicCliImportResult {
        settings,
        source_label,
        auth_kind,
        hint,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;
    use crate::models::CreateWorkspaceInput;
    use std::sync::{Mutex, OnceLock};
    use tempfile::tempdir;

    /// Sérialise les tests qui touchent aux variables d’environnement process.
    fn env_lock() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| Mutex::new(())).lock().unwrap()
    }

    fn open_test() -> (tempfile::TempDir, Connection) {
        let dir = tempdir().unwrap();
        let path = dir.path().join("cli.sascompta");
        let input = CreateWorkspaceInput {
            path: Some(path.display().to_string()),
            password: "SecretPass1".into(),
            org_name: "CLI SAS".into(),
            siren: "123456782".into(),
            fiscal_year_label: "2026".into(),
            start_date: "2026-01-01".into(),
            end_date: "2026-12-31".into(),
            display_name: "Dirigeant".into(),
        };
        db::create_workspace(&input).unwrap();
        let conn = db::open_connection(&path).unwrap();
        db::migrate(&conn).unwrap();
        (dir, conn)
    }

    #[test]
    fn mask_hides_secret() {
        let m = mask_secret("sk-ant-api03-abcdefghijklmnop");
        assert!(m.starts_with("sk-ant-…"));
        assert!(m.ends_with("mnop"));
        assert!(!m.contains("api03"));
        assert!(!m.contains("abcdef"));
    }

    #[test]
    fn auth_kind_api_vs_oauth() {
        assert_eq!(auth_kind_for("sk-ant-api03-xyz"), "api_key");
        assert!(!anthropic_uses_bearer("sk-ant-api03-xyz"));
        assert_eq!(auth_kind_for("sk-ant-oat01-xyz"), "oauth");
        assert!(anthropic_uses_bearer("sk-ant-oat01-xyz"));
        assert!(anthropic_uses_bearer("eyJhbGciOi..."));
    }

    #[test]
    fn strip_bom_allows_json_parse() {
        let raw = "\u{feff}{\"access_token\":\"sk-ant-oat01-bomTOKEN99\"}";
        let v: Value = serde_json::from_str(strip_bom(raw)).unwrap();
        assert_eq!(
            extract_secret_from_ant_credentials(&v).as_deref(),
            Some("sk-ant-oat01-bomTOKEN99")
        );
    }

    #[test]
    fn claude_alt_json_shape() {
        let v: Value = serde_json::from_str(
            r#"{"claudeAi":{"type":"oauth","access":"sk-ant-oat01-altShapeXY"}}"#,
        )
        .unwrap();
        assert_eq!(
            extract_secret_from_claude_credentials(&v).as_deref(),
            Some("sk-ant-oat01-altShapeXY")
        );
    }

    #[test]
    fn detect_from_env_api_key() {
        let _guard = env_lock();
        env::set_var("ANTHROPIC_API_KEY", "sk-ant-api03-testkey9999");
        env::remove_var("ANTHROPIC_AUTH_TOKEN");
        env::remove_var("CLAUDE_CODE_OAUTH_TOKEN");
        // Évite de lire un éventuel dossier utilisateur réel.
        let tmp = tempdir().unwrap();
        env::set_var("ANTHROPIC_CONFIG_DIR", tmp.path().join("missing-ant"));
        env::set_var("CLAUDE_CONFIG_DIR", tmp.path().join("missing-claude"));

        let d = detect_anthropic_cli_credentials();
        assert!(d.found);
        assert_eq!(d.source.as_deref(), Some("env_api_key"));
        assert_eq!(d.auth_kind.as_deref(), Some("api_key"));
        assert!(d.hint.as_deref().unwrap_or("").ends_with("9999"));
        assert!(!d.message.contains("sk-ant-api03-testkey"));

        env::remove_var("ANTHROPIC_API_KEY");
        env::remove_var("ANTHROPIC_CONFIG_DIR");
        env::remove_var("CLAUDE_CONFIG_DIR");
    }

    #[test]
    fn detect_from_ant_credentials_file() {
        let _guard = env_lock();
        env::remove_var("ANTHROPIC_API_KEY");
        env::remove_var("ANTHROPIC_AUTH_TOKEN");
        env::remove_var("CLAUDE_CODE_OAUTH_TOKEN");
        env::remove_var("ANTHROPIC_PROFILE");
        let tmp = tempdir().unwrap();
        let cred_dir = tmp.path().join("credentials");
        fs::create_dir_all(&cred_dir).unwrap();
        fs::write(
            cred_dir.join("default.json"),
            r#"{"version":"1.0","type":"oauth_token","access_token":"sk-ant-oat01-fromfileABCD"}"#,
        )
        .unwrap();
        env::set_var("ANTHROPIC_CONFIG_DIR", tmp.path());
        env::set_var("CLAUDE_CONFIG_DIR", tmp.path().join("no-claude"));

        let d = detect_anthropic_cli_credentials();
        assert!(d.found);
        assert_eq!(d.source.as_deref(), Some("ant_cli"));
        assert_eq!(d.auth_kind.as_deref(), Some("oauth"));
        assert!(d.hint.as_deref().unwrap_or("").ends_with("ABCD"));
        assert!(!d.message.contains("fromfile"));

        env::remove_var("ANTHROPIC_CONFIG_DIR");
        env::remove_var("CLAUDE_CONFIG_DIR");
    }

    #[test]
    fn detect_respects_active_config_profile() {
        let _guard = env_lock();
        env::remove_var("ANTHROPIC_API_KEY");
        env::remove_var("ANTHROPIC_AUTH_TOKEN");
        env::remove_var("CLAUDE_CODE_OAUTH_TOKEN");
        env::remove_var("ANTHROPIC_PROFILE");
        let tmp = tempdir().unwrap();
        let cred_dir = tmp.path().join("credentials");
        fs::create_dir_all(&cred_dir).unwrap();
        fs::write(tmp.path().join("active_config"), "work\n").unwrap();
        fs::write(
            cred_dir.join("work.json"),
            r#"{"type":"oauth_token","access_token":"sk-ant-oat01-workProfileZZ"}"#,
        )
        .unwrap();
        env::set_var("ANTHROPIC_CONFIG_DIR", tmp.path());
        env::set_var("CLAUDE_CONFIG_DIR", tmp.path().join("no-claude"));

        let d = detect_anthropic_cli_credentials();
        assert!(d.found);
        assert_eq!(d.source.as_deref(), Some("ant_cli"));
        assert!(d.source_label.as_deref().unwrap_or("").contains("work"));
        assert!(d.hint.as_deref().unwrap_or("").ends_with("leZZ"));

        env::remove_var("ANTHROPIC_CONFIG_DIR");
        env::remove_var("CLAUDE_CONFIG_DIR");
    }

    #[test]
    fn detect_ant_credentials_path_override() {
        let _guard = env_lock();
        env::remove_var("ANTHROPIC_API_KEY");
        env::remove_var("ANTHROPIC_AUTH_TOKEN");
        env::remove_var("CLAUDE_CODE_OAUTH_TOKEN");
        env::remove_var("ANTHROPIC_PROFILE");
        let tmp = tempdir().unwrap();
        let custom = tmp.path().join("custom-token.json");
        fs::write(
            &custom,
            r#"{"type":"oauth_token","access_token":"sk-ant-oat01-customPathAA"}"#,
        )
        .unwrap();
        let cfg_dir = tmp.path().join("configs");
        fs::create_dir_all(&cfg_dir).unwrap();
        fs::write(
            cfg_dir.join("default.json"),
            format!(
                r#"{{"authentication":{{"type":"user_oauth","credentials_path":"{}"}}}}"#,
                custom.display().to_string().replace('\\', "\\\\")
            ),
        )
        .unwrap();
        // Pas de credentials/default.json — seulement l’override.
        env::set_var("ANTHROPIC_CONFIG_DIR", tmp.path());
        env::set_var("CLAUDE_CONFIG_DIR", tmp.path().join("no-claude"));

        let d = detect_anthropic_cli_credentials();
        assert!(d.found);
        assert!(d
            .source_label
            .as_deref()
            .unwrap_or("")
            .contains("credentials_path"));
        assert!(d.hint.as_deref().unwrap_or("").ends_with("thAA"));

        env::remove_var("ANTHROPIC_CONFIG_DIR");
        env::remove_var("CLAUDE_CONFIG_DIR");
    }

    #[test]
    fn detect_from_claude_code_credentials() {
        let _guard = env_lock();
        env::remove_var("ANTHROPIC_API_KEY");
        env::remove_var("ANTHROPIC_AUTH_TOKEN");
        env::remove_var("CLAUDE_CODE_OAUTH_TOKEN");
        let tmp = tempdir().unwrap();
        let claude_dir = tmp.path().join("claude");
        fs::create_dir_all(&claude_dir).unwrap();
        fs::write(
            claude_dir.join(".credentials.json"),
            "\u{feff}{\"claudeAiOauth\":{\"accessToken\":\"sk-ant-oat01-claudecodeWXYZ\",\"refreshToken\":\"r\",\"expiresAt\":9999999999999}}",
        )
        .unwrap();
        env::set_var("ANTHROPIC_CONFIG_DIR", tmp.path().join("no-ant"));
        env::set_var("CLAUDE_CONFIG_DIR", &claude_dir);

        let d = detect_anthropic_cli_credentials();
        assert!(d.found);
        assert_eq!(d.source.as_deref(), Some("claude_code"));
        assert!(d.hint.as_deref().unwrap_or("").ends_with("WXYZ"));

        env::remove_var("ANTHROPIC_CONFIG_DIR");
        env::remove_var("CLAUDE_CONFIG_DIR");
    }

    #[test]
    fn detect_from_claude_code_oauth_env() {
        let _guard = env_lock();
        env::remove_var("ANTHROPIC_API_KEY");
        env::remove_var("ANTHROPIC_AUTH_TOKEN");
        env::set_var("CLAUDE_CODE_OAUTH_TOKEN", "sk-ant-oat01-setupTokenQQQQ");
        let tmp = tempdir().unwrap();
        env::set_var("ANTHROPIC_CONFIG_DIR", tmp.path().join("x"));
        env::set_var("CLAUDE_CONFIG_DIR", tmp.path().join("y"));

        let d = detect_anthropic_cli_credentials();
        assert!(d.found);
        assert_eq!(d.source.as_deref(), Some("env_claude_oauth"));
        assert!(d.hint.as_deref().unwrap_or("").ends_with("QQQQ"));

        env::remove_var("CLAUDE_CODE_OAUTH_TOKEN");
        env::remove_var("ANTHROPIC_CONFIG_DIR");
        env::remove_var("CLAUDE_CONFIG_DIR");
    }

    #[test]
    fn import_requires_confirmation() {
        let (_dir, conn) = open_test();
        let err = import_anthropic_cli_credentials(&conn, false).unwrap_err();
        assert!(err.to_string().contains("Confirmation"));
    }

    #[test]
    fn import_writes_encrypted_vault() {
        let _guard = env_lock();
        env::set_var("ANTHROPIC_API_KEY", "sk-ant-api03-importmeZZZZ");
        env::remove_var("ANTHROPIC_AUTH_TOKEN");
        env::remove_var("CLAUDE_CODE_OAUTH_TOKEN");
        let tmp = tempdir().unwrap();
        env::set_var("ANTHROPIC_CONFIG_DIR", tmp.path().join("x"));
        env::set_var("CLAUDE_CONFIG_DIR", tmp.path().join("y"));

        let (_dir, conn) = open_test();
        // Leftovers OpenAI pré-existants (bug utilisateur : detect/import
        // laissait gpt-mini + api.openai.com).
        db::brain::set_brain_settings(
            &conn,
            &crate::models::BrainSettingsInput {
                api_base: Some("https://api.openai.com/v1".into()),
                api_model: Some("gpt-4o-mini".into()),
                api_key: None,
                tts_enabled: None,
            },
        )
        .unwrap();

        let r = import_anthropic_cli_credentials(&conn, true).unwrap();
        assert!(r.settings.has_api_key);
        assert!(r.hint.ends_with("ZZZZ"));
        assert!(!r.hint.contains("importme"));
        assert!(
            r.settings.api_base.contains("anthropic.com"),
            "import doit remplacer OpenAI base_url : {}",
            r.settings.api_base
        );
        assert!(
            r.settings.api_model.starts_with("claude-"),
            "import doit remplacer gpt-mini : {}",
            r.settings.api_model
        );
        assert!(!r.settings.api_model.contains("gpt"));

        env::remove_var("ANTHROPIC_API_KEY");
        env::remove_var("ANTHROPIC_CONFIG_DIR");
        env::remove_var("CLAUDE_CONFIG_DIR");
    }

    #[test]
    fn detect_absent_gives_clear_message() {
        let _guard = env_lock();
        env::remove_var("ANTHROPIC_API_KEY");
        env::remove_var("ANTHROPIC_AUTH_TOKEN");
        env::remove_var("CLAUDE_CODE_OAUTH_TOKEN");
        let tmp = tempdir().unwrap();
        env::set_var("ANTHROPIC_CONFIG_DIR", tmp.path().join("empty-ant"));
        env::set_var("CLAUDE_CONFIG_DIR", tmp.path().join("empty-claude"));

        let d = detect_anthropic_cli_credentials();
        assert!(!d.found);
        assert!(
            d.message.contains("manuelle")
                || d.message.contains("ANTHROPIC_API_KEY")
                || d.message.contains("auth login")
                || d.message.contains("Détail")
        );

        env::remove_var("ANTHROPIC_CONFIG_DIR");
        env::remove_var("CLAUDE_CONFIG_DIR");
    }

    #[test]
    fn login_fallback_exposes_console_keys_url_when_ant_missing() {
        // Sans binaire ant résolu, on ne peut pas ouvrir la fenêtre OAuth :
        // le résultat doit proposer la console clés API (open_url).
        let r = start_anthropic_cli_login();
        if resolve_native_ant_binary().is_none() {
            #[cfg(windows)]
            let wsl = wsl_ant_binary_present();
            #[cfg(not(windows))]
            let wsl = false;
            if !wsl {
                assert!(!r.launched);
                assert_eq!(r.method, "console_keys");
                assert_eq!(
                    r.open_url.as_deref(),
                    Some(ANTHROPIC_CONSOLE_KEYS_URL)
                );
                assert!(
                    r.message.contains("introuvable")
                        || r.message.contains("console")
                        || r.message.contains("clé")
                        || r.message.contains("Enregistrer")
                );
            }
        }
        // Toujours une URL console connue pour le fallback UI.
        assert!(ANTHROPIC_CONSOLE_KEYS_URL.starts_with("https://console.anthropic.com/"));
    }

    #[test]
    fn decode_wsl_list_handles_utf16_le() {
        // `wsl -l -q` → UTF-16 LE « Ubuntu\n »
        let mut bytes = Vec::new();
        for c in "Ubuntu\nDebian\n".encode_utf16() {
            bytes.extend_from_slice(&c.to_le_bytes());
        }
        let text = decode_wsl_list_output(&bytes);
        assert!(text.contains("Ubuntu"));
        assert!(text.contains("Debian"));
    }

    #[test]
    fn decode_wsl_list_handles_utf16_bom() {
        let mut bytes = vec![0xFF, 0xFE];
        for c in "Ubuntu\n".encode_utf16() {
            bytes.extend_from_slice(&c.to_le_bytes());
        }
        let text = decode_wsl_list_output(&bytes);
        assert!(text.contains("Ubuntu"));
    }

    #[test]
    fn ignored_wsl_distros_filter_docker() {
        assert!(is_ignored_wsl_distro("docker-desktop"));
        assert!(is_ignored_wsl_distro("docker-desktop-data"));
        assert!(is_ignored_wsl_distro("Podman"));
        assert!(!is_ignored_wsl_distro("Ubuntu"));
        assert!(!is_ignored_wsl_distro("Ubuntu-22.04"));
    }

    #[test]
    fn detect_absent_points_to_manual_api_key() {
        let _guard = env_lock();
        env::remove_var("ANTHROPIC_API_KEY");
        env::remove_var("ANTHROPIC_AUTH_TOKEN");
        env::remove_var("CLAUDE_CODE_OAUTH_TOKEN");
        let tmp = tempdir().unwrap();
        env::set_var("ANTHROPIC_CONFIG_DIR", tmp.path().join("empty-ant"));
        env::set_var("CLAUDE_CONFIG_DIR", tmp.path().join("empty-claude"));

        let d = detect_anthropic_cli_credentials();
        assert!(!d.found);
        assert!(
            d.message.contains("sk-ant-api")
                || d.message.contains("console.anthropic.com")
                || d.message.contains("manuelle")
                || d.message.contains("Enregistrer"),
            "message doit orienter vers clé manuelle : {}",
            d.message
        );

        env::remove_var("ANTHROPIC_CONFIG_DIR");
        env::remove_var("CLAUDE_CONFIG_DIR");
    }

    #[test]
    fn ant_credentials_from_userprofile_xdg_candidate() {
        let _guard = env_lock();
        env::remove_var("ANTHROPIC_API_KEY");
        env::remove_var("ANTHROPIC_AUTH_TOKEN");
        env::remove_var("CLAUDE_CODE_OAUTH_TOKEN");
        env::remove_var("ANTHROPIC_PROFILE");
        // Simule login depuis Git Bash : ~/.config/anthropic sous home,
        // sans ANTHROPIC_CONFIG_DIR ni %APPDATA%\Anthropic.
        let tmp = tempdir().unwrap();
        let xdg = tmp.path().join(".config").join("anthropic");
        let cred_dir = xdg.join("credentials");
        fs::create_dir_all(&cred_dir).unwrap();
        fs::write(
            cred_dir.join("default.json"),
            r#"{"type":"oauth_token","access_token":"sk-ant-oat01-xdgHomeTok1"}"#,
        )
        .unwrap();
        // Force candidates via ANTHROPIC_CONFIG_DIR pointant ailleurs d’abord…
        // Non : on teste try_ant_credentials_in_dir directement + candidates order.
        let found = try_ant_credentials_in_dir(&xdg).expect("xdg ant cred");
        assert_eq!(found.auth_kind, "oauth");
        assert!(found.secret.ends_with("Tok1"));
    }
}
