//! Détection / import des credentials Claude depuis la CLI Anthropic (`ant`)
//! et Claude Code (`claude`), plus variables d’environnement standards.
//!
//! La clé/token n’est jamais loggée ni renvoyée en clair à l’UI — seulement
//! une source, un type d’auth et un masque (derniers caractères).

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

fn command_on_path(name: &str) -> bool {
    // Windows : `where` ; Unix : `command -v` via sh.
    #[cfg(windows)]
    {
        Command::new("where")
            .arg(name)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
    #[cfg(not(windows))]
    {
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

fn anthropic_config_dir() -> PathBuf {
    if let Ok(d) = env::var("ANTHROPIC_CONFIG_DIR") {
        let p = PathBuf::from(d.trim());
        if !p.as_os_str().is_empty() {
            return p;
        }
    }
    #[cfg(windows)]
    {
        if let Ok(appdata) = env::var("APPDATA") {
            return PathBuf::from(appdata).join("Anthropic");
        }
        return dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("AppData")
            .join("Roaming")
            .join("Anthropic");
    }
    #[cfg(not(windows))]
    {
        if let Ok(xdg) = env::var("XDG_CONFIG_HOME") {
            let p = PathBuf::from(xdg.trim());
            if !p.as_os_str().is_empty() {
                return p.join("anthropic");
            }
        }
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".config")
            .join("anthropic")
    }
}

fn claude_config_dir() -> PathBuf {
    if let Ok(d) = env::var("CLAUDE_CONFIG_DIR") {
        let p = PathBuf::from(d.trim());
        if !p.as_os_str().is_empty() {
            return p;
        }
    }
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".claude")
}

fn claude_json_path() -> PathBuf {
    // Avec CLAUDE_CONFIG_DIR, .claude.json vit dans ce dossier ; sinon ~./claude.json
    if let Ok(d) = env::var("CLAUDE_CONFIG_DIR") {
        let p = PathBuf::from(d.trim());
        if !p.as_os_str().is_empty() {
            return p.join(".claude.json");
        }
    }
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".claude.json")
}

fn active_ant_profile() -> String {
    env::var("ANTHROPIC_PROFILE")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "default".into())
}

fn read_json_file(path: &Path) -> Option<Value> {
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

fn extract_secret_from_ant_credentials(value: &Value) -> Option<String> {
    // Format SDK / ant auth login : { "type": "oauth_token", "access_token": "..." }
    if let Some(t) = value.get("access_token").and_then(|v| v.as_str()) {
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
    let val = env::var(name).ok()?;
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

fn try_ant_credentials_file() -> Option<FoundCredential> {
    let profile = active_ant_profile();
    let path = anthropic_config_dir()
        .join("credentials")
        .join(format!("{profile}.json"));
    let value = read_json_file(&path)?;
    let secret = extract_secret_from_ant_credentials(&value)?;
    Some(FoundCredential {
        auth_kind: auth_kind_for(&secret),
        secret,
        source: "ant_cli",
        source_label: format!("CLI Anthropic (ant) — profil « {profile} »"),
    })
}

fn try_any_ant_credentials() -> Option<FoundCredential> {
    if let Some(c) = try_ant_credentials_file() {
        return Some(c);
    }
    // Fallback : premier fichier credentials/*.json lisible
    let dir = anthropic_config_dir().join("credentials");
    let entries = fs::read_dir(&dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Some(value) = read_json_file(&path) else {
            continue;
        };
        let Some(secret) = extract_secret_from_ant_credentials(&value) else {
            continue;
        };
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("?")
            .to_string();
        return Some(FoundCredential {
            auth_kind: auth_kind_for(&secret),
            secret,
            source: "ant_cli",
            source_label: format!("CLI Anthropic (ant) — profil « {stem} »"),
        });
    }
    None
}

fn try_claude_code_credentials() -> Option<FoundCredential> {
    let path = claude_config_dir().join(".credentials.json");
    let value = read_json_file(&path)?;
    let secret = extract_secret_from_claude_credentials(&value)?;
    Some(FoundCredential {
        auth_kind: auth_kind_for(&secret),
        secret,
        source: "claude_code",
        source_label: "Claude Code (claude) — .credentials.json".into(),
    })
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

/// Ordre proche de la precedence Anthropic : env API key → env auth token →
/// ant credentials → Claude Code credentials → primaryApiKey legacy.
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
    .or_else(try_any_ant_credentials)
    .or_else(try_claude_code_credentials)
    .or_else(try_claude_json_primary_key)
}

fn cli_presence() -> (bool, bool) {
    (command_on_path("ant"), command_on_path("claude"))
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
            let message = if !cli_ant_present && !cli_claude_present {
                "Ni la CLI Anthropic (`ant`) ni Claude Code (`claude`) n’ont été trouvées sur le PATH, et aucune variable ANTHROPIC_API_KEY / fichier credentials standard. Collez votre clé manuellement ci-dessous, ou installez la CLI puis reconnectez-vous (`ant auth login`)."
                    .into()
            } else if cli_ant_present {
                "CLI Anthropic (`ant`) détectée, mais aucun credential importable (env ou fichier). Lancez `ant auth login` ou définissez ANTHROPIC_API_KEY, puis réessayez — sinon saisie manuelle ci-dessous."
                    .into()
            } else {
                "Claude Code (`claude`) détecté, mais aucun credential importable. Connectez-vous (`claude auth login`) ou définissez ANTHROPIC_API_KEY — sinon saisie manuelle ci-dessous."
                    .into()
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
    let settings = db::brain::set_brain_settings(
        conn,
        &BrainSettingsInput {
            api_base: Some("https://api.anthropic.com/v1".into()),
            api_model: None,
            api_key: Some(found.secret),
            tts_enabled: None,
        },
    )?;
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
    fn detect_from_env_api_key() {
        let _guard = env_lock();
        env::set_var("ANTHROPIC_API_KEY", "sk-ant-api03-testkey9999");
        env::remove_var("ANTHROPIC_AUTH_TOKEN");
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
    fn detect_from_claude_code_credentials() {
        let _guard = env_lock();
        env::remove_var("ANTHROPIC_API_KEY");
        env::remove_var("ANTHROPIC_AUTH_TOKEN");
        let tmp = tempdir().unwrap();
        let claude_dir = tmp.path().join("claude");
        fs::create_dir_all(&claude_dir).unwrap();
        fs::write(
            claude_dir.join(".credentials.json"),
            r#"{"claudeAiOauth":{"accessToken":"sk-ant-oat01-claudecodeWXYZ","refreshToken":"r","expiresAt":9999999999999}}"#,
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
        let tmp = tempdir().unwrap();
        env::set_var("ANTHROPIC_CONFIG_DIR", tmp.path().join("x"));
        env::set_var("CLAUDE_CONFIG_DIR", tmp.path().join("y"));

        let (_dir, conn) = open_test();
        let r = import_anthropic_cli_credentials(&conn, true).unwrap();
        assert!(r.settings.has_api_key);
        assert!(r.hint.ends_with("ZZZZ"));
        assert!(!r.hint.contains("importme"));

        env::remove_var("ANTHROPIC_API_KEY");
        env::remove_var("ANTHROPIC_CONFIG_DIR");
        env::remove_var("CLAUDE_CONFIG_DIR");
    }

    #[test]
    fn detect_absent_gives_clear_message() {
        let _guard = env_lock();
        env::remove_var("ANTHROPIC_API_KEY");
        env::remove_var("ANTHROPIC_AUTH_TOKEN");
        let tmp = tempdir().unwrap();
        env::set_var("ANTHROPIC_CONFIG_DIR", tmp.path().join("empty-ant"));
        env::set_var("CLAUDE_CONFIG_DIR", tmp.path().join("empty-claude"));

        let d = detect_anthropic_cli_credentials();
        assert!(!d.found);
        assert!(
            d.message.contains("manuelle")
                || d.message.contains("ANTHROPIC_API_KEY")
                || d.message.contains("auth login")
        );

        env::remove_var("ANTHROPIC_CONFIG_DIR");
        env::remove_var("CLAUDE_CONFIG_DIR");
    }
}
