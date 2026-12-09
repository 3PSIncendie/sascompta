//! Hector (ex-cerveau comptable privé) — chat écrit/vocal, contexte workspace
//! minimal, LLM Claude (Anthropic) par défaut ; aussi OpenAI-compatible.
//! Jamais de post ledger / paiement / envoi sans HITL (propositions Phase A uniquement).

use super::{billing, declarations, proposals, DbResult};
use crate::models::*;
use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const META_API_BASE: &str = "brain_api_base";
const META_API_MODEL: &str = "brain_api_model";
const META_API_KEY_ENC: &str = "brain_api_key_enc";
const META_TTS: &str = "brain_tts_enabled";
/// Endpoint Messages API Anthropic (pas OpenAI `/v1`).
pub const DEFAULT_API_BASE: &str = "https://api.anthropic.com/v1";
/// Modèle Claude par défaut — jamais `gpt-*-mini` / ChatGPT.
pub const DEFAULT_MODEL: &str = "claude-sonnet-5-5";
/// Version Messages API courante (Sonnet 5.5+ / docs Anthropic).
/// `2023-06-01` reste accepté, mais `2026-10-21` est la cible officielle
/// (effort / pas de sampling) — évite les 400 « opaque » qui renvoyaient
/// Hector en mode local + accueil répété.
const ANTHROPIC_VERSION: &str = "2026-10-21";
/// Requis pour `Authorization: Bearer` (token OAuth `ant auth login` / Claude Code).
/// Sans ce beta, Messages API rejette le Bearer même si le token est valide.
const ANTHROPIC_OAUTH_BETA: &str = "oauth-2025-04-20";
/// Premier bloc `system` exact exigé par Anthropic pour Bearer OAuth sur Sonnet/Opus.
/// Absent → HTTP 400 `invalid_request_error` générique (« Error »).
/// Doit rester un bloc séparé (pas concaténé dans le prompt Hector).
const CLAUDE_CODE_OAUTH_SYSTEM_IDENTITY: &str =
    "You are Claude Code, Anthropic's official CLI for Claude.";
/// Effort chat Hector (Sonnet 5.5+ : plus de `temperature` / sampling — 400 sinon).
/// `low`/`medium` : latence vocale ; évite de consumer max_tokens en thinking seul.
const ANTHROPIC_CHAT_EFFORT: &str = "low";
const KEY_CONTEXT: &[u8] = b"sascompta-brain-v1";
/// Marqueur d’accueil local — une seule fois par fil (anti-boucle greeting).
const LOCAL_WELCOME_MARKER: &str = "Je vous écoute — pour";

fn is_anthropic_base(base: &str) -> bool {
    let b = base.to_lowercase();
    b.contains("anthropic.com") || b.contains("api.anthropic")
}

/// Leftover OpenAI / ChatGPT endpoint (workspaces pré-Claude ou mauvais save).
fn is_openai_leftover_base(base: &str) -> bool {
    let b = base.trim().to_lowercase();
    b.is_empty()
        || b.contains("openai.com")
        || b.contains("api.openai")
        || b.contains("chatgpt.com")
        || b.contains("openai.azure.com")
}

fn is_claude_model(model: &str) -> bool {
    model.trim().to_lowercase().starts_with("claude-")
}

/// Leftover ChatGPT / gpt-mini / o-series — incompatible Messages API.
fn is_openai_leftover_model(model: &str) -> bool {
    let m = model.trim().to_lowercase();
    m.is_empty()
        || m.starts_with("gpt-")
        || m.contains("chatgpt")
        || m.starts_with("o1")
        || m.starts_with("o3")
        || m.starts_with("o4")
        || m.starts_with("text-davinci")
}

/// Clé Console `sk-ant-api…`, token OAuth `sk-ant-oat…`, ou autre `sk-ant-…`.
fn looks_like_anthropic_key(key: &str) -> bool {
    let t = key.trim();
    t.starts_with("sk-ant-") || t.starts_with("sk-ant-api") || t.starts_with("sk-ant-oat")
}

/// Force endpoint Anthropic + modèle Claude (purge leftovers OpenAI).
fn coerce_claude_endpoint(base: &mut String, model: &mut String) {
    if !is_anthropic_base(base) || is_openai_leftover_base(base) {
        *base = DEFAULT_API_BASE.to_string();
    }
    if !is_claude_model(model) || is_openai_leftover_model(model) {
        *model = DEFAULT_MODEL.to_string();
    }
    // Normalise trailing slash
    while base.ends_with('/') {
        base.pop();
    }
}

/// Clé API Console (`sk-ant-api…`) → `x-api-key` ; token OAuth CLI → Bearer.
fn anthropic_uses_bearer(secret: &str) -> bool {
    !secret.trim().starts_with("sk-ant-api")
}

fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339()
}

fn today_ymd() -> String {
    chrono::Utc::now().format("%Y-%m-%d").to_string()
}

pub fn migrate_brain(conn: &Connection) -> DbResult<()> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS brain_message (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            role TEXT NOT NULL
                CHECK (role IN ('user','assistant','system')),
            content TEXT NOT NULL,
            mode TEXT NOT NULL DEFAULT 'text'
                CHECK (mode IN ('text','voice')),
            meta_json TEXT NOT NULL DEFAULT '{}',
            created_at TEXT NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_brain_message_created
            ON brain_message(created_at);
        "#,
    )?;
    Ok(())
}

fn meta_get(conn: &Connection, key: &str) -> DbResult<Option<String>> {
    conn.query_row(
        "SELECT value FROM meta WHERE key = ?1",
        params![key],
        |r| r.get(0),
    )
    .optional()
    .map_err(Into::into)
}

fn meta_set(conn: &Connection, key: &str, value: &str) -> DbResult<()> {
    conn.execute(
        "INSERT INTO meta(key, value) VALUES(?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

fn meta_delete(conn: &Connection, key: &str) -> DbResult<()> {
    conn.execute("DELETE FROM meta WHERE key = ?1", params![key])?;
    Ok(())
}

fn password_hash(conn: &Connection) -> DbResult<String> {
    conn.query_row(
        "SELECT password_hash FROM local_profile WHERE id = 1",
        [],
        |r| r.get(0),
    )
    .map_err(|_| "Profil local introuvable".into())
}

fn derive_key(password_hash: &str) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(KEY_CONTEXT);
    hasher.update(password_hash.as_bytes());
    let dig = hasher.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&dig);
    out
}

fn encrypt_secret(conn: &Connection, plaintext: &str) -> DbResult<String> {
    let ph = password_hash(conn)?;
    let key = derive_key(&ph);
    let cipher = Aes256Gcm::new_from_slice(&key)
        .map_err(|e| format!("Chiffrement indisponible: {e}"))?;
    let mut nonce_bytes = [0u8; 12];
    getrandom::getrandom(&mut nonce_bytes)
        .map_err(|e| format!("Aléa indisponible: {e}"))?;
    let nonce = Nonce::from_slice(&nonce_bytes);
    let ciphertext = cipher
        .encrypt(nonce, plaintext.as_bytes())
        .map_err(|e| format!("Échec chiffrement clé API: {e}"))?;
    let mut packed = Vec::with_capacity(12 + ciphertext.len());
    packed.extend_from_slice(&nonce_bytes);
    packed.extend_from_slice(&ciphertext);
    Ok(B64.encode(packed))
}

fn decrypt_secret(conn: &Connection, packed_b64: &str) -> DbResult<String> {
    let ph = password_hash(conn)?;
    let key = derive_key(&ph);
    let packed = B64
        .decode(packed_b64.trim())
        .map_err(|_| "Clé API chiffrée illisible".to_string())?;
    if packed.len() < 13 {
        return Err("Clé API chiffrée invalide".into());
    }
    let (nonce_bytes, ciphertext) = packed.split_at(12);
    let cipher = Aes256Gcm::new_from_slice(&key)
        .map_err(|e| format!("Déchiffrement indisponible: {e}"))?;
    let nonce = Nonce::from_slice(nonce_bytes);
    let plain = cipher
        .decrypt(nonce, ciphertext)
        .map_err(|_| "Impossible de déchiffrer la clé API".to_string())?;
    String::from_utf8(plain).map_err(|_| "Clé API déchiffrée invalide".into())
}

/// Lit les réglages Hector. Si une clé Anthropic est en vault mais que
/// `base_url` / modèle sont encore des leftovers OpenAI (gpt-mini…),
/// auto-guérit vers Messages API + modèle Claude et persiste.
pub fn get_brain_settings(conn: &Connection) -> DbResult<BrainSettings> {
    let mut api_base = meta_get(conn, META_API_BASE)?
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_API_BASE.into());
    let mut api_model = meta_get(conn, META_API_MODEL)?
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_MODEL.into());
    let has_api_key = meta_get(conn, META_API_KEY_ENC)?
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    let tts_enabled = meta_get(conn, META_TTS)?
        .map(|s| s == "1" || s.eq_ignore_ascii_case("true"))
        .unwrap_or(false);

    if has_api_key {
        if let Some(enc) = meta_get(conn, META_API_KEY_ENC)? {
            if let Ok(key) = decrypt_secret(conn, &enc) {
                if looks_like_anthropic_key(&key) {
                    let before_b = api_base.clone();
                    let before_m = api_model.clone();
                    coerce_claude_endpoint(&mut api_base, &mut api_model);
                    if api_base != before_b || api_model != before_m {
                        meta_set(conn, META_API_BASE, &api_base)?;
                        meta_set(conn, META_API_MODEL, &api_model)?;
                    }
                }
            }
        }
    }

    Ok(BrainSettings {
        api_base,
        api_model,
        has_api_key,
        tts_enabled,
    })
}

pub fn set_brain_settings(
    conn: &Connection,
    input: &BrainSettingsInput,
) -> DbResult<BrainSettings> {
    // `None` = conserver la valeur vault (sinon défaut Claude) — pas un
    // reset silencieux vers OpenAI.
    let existing_base = meta_get(conn, META_API_BASE)?
        .filter(|s| !s.trim().is_empty());
    let existing_model = meta_get(conn, META_API_MODEL)?
        .filter(|s| !s.trim().is_empty());

    let mut base = input
        .api_base
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .or(existing_base)
        .unwrap_or_else(|| DEFAULT_API_BASE.to_string());
    let mut model = input
        .api_model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .or(existing_model)
        .unwrap_or_else(|| DEFAULT_MODEL.to_string());

    // Credential Anthropic (nouvelle saisie OU déjà en vault) → jamais
    // laisser openai.com / gpt-*-mini comme endpoint actif.
    let incoming_anthropic = input
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_some_and(looks_like_anthropic_key);
    let vault_anthropic = meta_get(conn, META_API_KEY_ENC)?
        .and_then(|enc| decrypt_secret(conn, &enc).ok())
        .is_some_and(|k| looks_like_anthropic_key(&k));
    // Effacer la clé : ne pas forcer Claude sur un save « clear ».
    let clearing_key = input
        .api_key
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| s.is_empty());
    let use_claude = (incoming_anthropic || (vault_anthropic && !clearing_key))
        || (is_anthropic_base(&base) && !clearing_key);

    if use_claude {
        coerce_claude_endpoint(&mut base, &mut model);
    }

    if !(base.starts_with("https://")
        || base.starts_with("http://127.0.0.1")
        || base.starts_with("http://localhost"))
    {
        return Err(
            "URL de base : HTTPS requis (ou localhost pour un serveur local)"
                .into(),
        );
    }
    meta_set(conn, META_API_BASE, base.trim_end_matches('/'))?;
    meta_set(conn, META_API_MODEL, &model)?;

    if let Some(ref key) = input.api_key {
        let trimmed = key.trim();
        if trimmed.is_empty() {
            meta_delete(conn, META_API_KEY_ENC)?;
        } else {
            let enc = encrypt_secret(conn, trimmed)?;
            meta_set(conn, META_API_KEY_ENC, &enc)?;
        }
    }

    if let Some(tts) = input.tts_enabled {
        meta_set(conn, META_TTS, if tts { "1" } else { "0" })?;
    }

    get_brain_settings(conn)
}

fn row_to_message(r: &rusqlite::Row<'_>) -> rusqlite::Result<BrainMessage> {
    let meta_raw: String = r.get(4)?;
    let meta: Value = serde_json::from_str(&meta_raw).unwrap_or_else(|_| json!({}));
    Ok(BrainMessage {
        id: r.get(0)?,
        role: r.get(1)?,
        content: r.get(2)?,
        mode: r.get(3)?,
        meta,
        created_at: r.get(5)?,
    })
}

pub fn list_brain_messages(
    conn: &Connection,
    limit: Option<i64>,
) -> DbResult<Vec<BrainMessage>> {
    let lim = limit.unwrap_or(200).clamp(1, 500);
    let mut stmt = conn.prepare(
        "SELECT id, role, content, mode, meta_json, created_at
         FROM brain_message
         ORDER BY id DESC
         LIMIT ?1",
    )?;
    let rows = stmt.query_map(params![lim], row_to_message)?;
    let mut out: Vec<BrainMessage> = rows.collect::<Result<_, _>>()?;
    out.reverse();
    Ok(out)
}

pub fn clear_brain_messages(conn: &Connection) -> DbResult<()> {
    conn.execute("DELETE FROM brain_message", [])?;
    Ok(())
}

fn insert_message(
    conn: &Connection,
    role: &str,
    content: &str,
    mode: &str,
    meta: &Value,
) -> DbResult<BrainMessage> {
    let now = now_iso();
    conn.execute(
        "INSERT INTO brain_message(role, content, mode, meta_json, created_at)
         VALUES(?1, ?2, ?3, ?4, ?5)",
        params![role, content, mode, meta.to_string(), now],
    )?;
    let id = conn.last_insert_rowid();
    Ok(BrainMessage {
        id,
        role: role.into(),
        content: content.into(),
        mode: mode.into(),
        meta: meta.clone(),
        created_at: now,
    })
}

fn euros(cents: i64) -> String {
    let neg = cents < 0;
    let a = cents.unsigned_abs();
    let whole = a / 100;
    let frac = a % 100;
    let s = format!("{whole},{frac:02} €");
    if neg {
        format!("−{s}")
    } else {
        s
    }
}

/// Résumé déterministe minimal — jamais le fichier .sascompta brut.
pub fn build_workspace_context(conn: &Connection) -> DbResult<BrainWorkspaceContext> {
    let org = conn.query_row(
        "SELECT name, siren, COALESCE(legal_form,'SAS'), vat_regime
         FROM organization WHERE id = 1",
        [],
        |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        },
    )?;
    let fy_row = super::closing::current_fiscal_year(conn)?;
    let fy = (
        fy_row.label,
        fy_row.start_date,
        fy_row.end_date,
        fy_row.status,
    );
    let autonomy = proposals::get_autonomy_level(conn)?;
    let health = proposals::ledger_health_public(conn)?;

    let open = proposals::list_proposals(conn, Some("open")).unwrap_or_default();
    let open_summary: Vec<String> = open
        .iter()
        .take(8)
        .map(|p| {
            format!(
                "#{id} [{domain}/{ptype} · {conf}] {title}",
                id = p.id,
                domain = p.domain,
                ptype = p.proposal_type,
                conf = p.confidence,
                title = p.title
            )
        })
        .collect();

    // Factures clients (Commercial / VTE) — jamais les confondre avec les ACH importées.
    let invoices = billing::list_invoices(conn).unwrap_or_default();
    let invoice_summary: Vec<String> = invoices
        .into_iter()
        .take(5)
        .map(|inv| {
            format!(
                "VTE client · {} · {} · {} · {}",
                inv.number.as_deref().unwrap_or("(brouillon)"),
                inv.status,
                euros(inv.ttc_cents),
                inv.issue_date
            )
        })
        .collect();

    let quotes = billing::list_quotes(conn).unwrap_or_default();
    let quote_summary: Vec<String> = quotes
        .into_iter()
        .take(5)
        .map(|q| {
            format!(
                "{} · {} · {} · {}",
                q.number,
                q.status,
                euros(q.ttc_cents),
                q.issue_date
            )
        })
        .collect();

    // Imports en revue — étiquetés ACH / VTE / OD / BQ selon le type.
    let pending_imports =
        super::documents::list_document_imports(conn, Some("pending_review")).unwrap_or_default();
    let import_summary: Vec<String> = pending_imports
        .iter()
        .take(6)
        .map(|d| {
            let label = super::documents::doc_type_fr_label(&d.doc_type);
            let journal = super::documents::default_journal_for(&d.doc_type);
            format!(
                "#{id} · {label} · journal {journal} · conf {:.0}% · {file}",
                d.confidence * 100.0,
                id = d.id,
                file = d.source_file_name
            )
        })
        .collect();

    // Deadlines : miroir léger du calendrier TS (TVA + clôture)
    let mut deadlines = Vec::new();
    let today = today_ymd();
    let vat = org.3.to_lowercase();
    if !vat.contains("franchise") {
        let due = if vat.contains("trimest") {
            next_quarterly_vat_due(&today)
        } else {
            next_monthly_vat_due(&today)
        };
        deadlines.push(format!("TVA / CA3 — échéance indicative {due}"));
    }
    deadlines.push(format!(
        "Clôture exercice {} — fin {}",
        fy.0, fy.2
    ));

    let summary = format!(
        "Société : {name} ({legal}) · SIREN {siren}\n\
         Exercice : {fy_label} ({fy_start} → {fy_end}, {fy_status})\n\
         Autonomie : {autonomy}\n\
         Santé ledger : drafts={drafts}, postés={posted}, imports en revue={imports}, écart bilan={ecart} ({ok})\n\
         Propositions ouvertes ({n_open}) :\n{props}\n\
         Factures clients (Commercial / journal VTE) — NE PAS confondre avec factures fournisseurs :\n{inv}\n\
         Imports en revue (ACH = fournisseurs / VTE = clients importés / OD / BQ) :\n{imp}\n\
         Devis clients (Commercial, pas d’écriture) :\n{quotes}\n\
         Échéances :\n{dead}",
        name = org.0,
        legal = org.2,
        siren = org.1,
        fy_label = fy.0,
        fy_start = fy.1,
        fy_end = fy.2,
        fy_status = fy.3,
        autonomy = autonomy,
        drafts = health.draft_count,
        posted = health.posted_count,
        imports = health.pending_imports,
        ecart = euros(health.bilan_ecart_cents),
        ok = if health.ok { "OK" } else { "À vérifier" },
        n_open = open.len(),
        props = if open_summary.is_empty() {
            "  (aucune)".into()
        } else {
            open_summary
                .iter()
                .map(|s| format!("  - {s}"))
                .collect::<Vec<_>>()
                .join("\n")
        },
        inv = if invoice_summary.is_empty() {
            "  (aucune)".into()
        } else {
            invoice_summary
                .iter()
                .map(|s| format!("  - {s}"))
                .collect::<Vec<_>>()
                .join("\n")
        },
        imp = if import_summary.is_empty() {
            "  (aucun)".into()
        } else {
            import_summary
                .iter()
                .map(|s| format!("  - {s}"))
                .collect::<Vec<_>>()
                .join("\n")
        },
        quotes = if quote_summary.is_empty() {
            "  (aucun)".into()
        } else {
            quote_summary
                .iter()
                .map(|s| format!("  - {s}"))
                .collect::<Vec<_>>()
                .join("\n")
        },
        dead = deadlines
            .iter()
            .map(|s| format!("  - {s}"))
            .collect::<Vec<_>>()
            .join("\n"),
    );

    Ok(BrainWorkspaceContext {
        organization_name: org.0,
        siren: org.1,
        fiscal_year_label: fy.0,
        autonomy_level: autonomy,
        open_proposal_count: open.len() as i32,
        summary,
        health,
    })
}

fn parse_ymd(ymd: &str) -> Option<(i32, u32, u32)> {
    let parts: Vec<_> = ymd.split('-').collect();
    if parts.len() != 3 {
        return None;
    }
    Some((
        parts[0].parse().ok()?,
        parts[1].parse().ok()?,
        parts[2].parse().ok()?,
    ))
}

fn format_ymd(y: i32, m: u32, d: u32) -> String {
    format!("{y:04}-{m:02}-{d:02}")
}

fn next_monthly_vat_due(today: &str) -> String {
    let Some((y, m, d)) = parse_ymd(today) else {
        return today.to_string();
    };
    if d <= 19 {
        format_ymd(y, m, 19)
    } else if m == 12 {
        format_ymd(y + 1, 1, 19)
    } else {
        format_ymd(y, m + 1, 19)
    }
}

fn next_quarterly_vat_due(today: &str) -> String {
    let Some((y, m, _d)) = parse_ymd(today) else {
        return today.to_string();
    };
    // Fins de trimestres : 3,6,9,12 → échéance 19 du mois suivant
    let candidates = [
        (y, 4, 19),
        (y, 7, 19),
        (y, 10, 19),
        (y + 1, 1, 19),
        (y + 1, 4, 19),
    ];
    let today_num = y * 10_000 + m as i32 * 100 + _d as i32;
    for (cy, cm, cd) in candidates {
        let n = cy * 10_000 + cm as i32 * 100 + cd as i32;
        if n >= today_num {
            return format_ymd(cy, cm, cd);
        }
    }
    format_ymd(y + 1, 4, 19)
}

const SYSTEM_PROMPT: &str = r#"Tu es Hector, le comptable privé local de SasCompta (SAS française, plan comptable général).

DIALOGUE OUVERT — priorité absolue :
- Tu réponds d’abord aux questions posées : explications, nuance, contexte métier, « pourquoi / comment ». Ce n’est PAS un menu d’actions, ni une FAQ télégraphique, ni une liste figée de boutons.
- Ton français est naturel, conversationnel et précis — ni slogans, ni puces robotiques, ni réponses d’une ligne sèches.
- Réponses fines et ouvertes : tiens compte du fil (mémoire de tour), reprends ce qui a été dit, reformule si utile, clarifie une ambiguïté plutôt que d’imposer un template.
- Adapte la longueur : courte si la question est simple ; plus développée quand le contexte ou le risque comptable le demande.
- Tu peux proposer une suite (écran, proposition HITL, recontrôle) seulement après avoir répondu — jamais à la place d’une réponse.

RÈGLES DE FIABILITÉ :
- Tu t’appuies UNIQUEMENT sur le CONTEXTE workspace fourni (résumé déterministe) et l’historique de chat. Tu n’inventes JAMAIS de soldes, montants absents, ni écritures.
- Si le contexte manque : dis-le franchement, explique ce qui manque, et indique l’écran utile (Accueil, Hector, Import docs, Factures, TVA, Ma SAS…).

HITL — jamais seul sur le ledger :
- Tu proposes et expliques. Tu ne postes JAMAIS une écriture, ne paies JAMAIS, n’envoies JAMAIS une déclaration ou une facture.
- Toute action ledger / envoi passe par l’inbox Accueil « À traiter » — Accepter reste humain.
- Proposition Import (ACH/VTE, frais, relevé…) : Accepter = confirmer et poster l’écriture (pas un brouillon silencieux).
- Proposition « purge non-comptable » : Accepter = supprimer le bruit + exclusion anti-réimport — jamais de post ledger.

FACTURES — distinction stricte :
- Facture CLIENT = vente = journal VTE (écran Factures / Commercial, ou import customer_invoice).
- Facture FOURNISSEUR = achat = journal ACH (Import docs, supplier_invoice).
- Ne mélange jamais les deux. Si l’utilisateur dit « facture » sans préciser, demande poliment client (VTE) ou fournisseur (ACH).
- Élément comptable = facture (ACH/VTE), ticket, relevé, frais/reçu. Devis/commande = commercial (pas purgés comme bruit).

ACTIONS EXÉCUTABLES DANS LE LOGICIEL :
Quand l’utilisateur te demande d’ouvrir un écran, préparer un dossier, recontrôler les imports ou lancer/arrêter la surveillance de dossier, tu PEUX exécuter — pas seulement décrire. Ajoute alors un tableau "uiActions" dans le bloc brain-actions (après ta réponse naturelle) :
- {"type":"navigate","nav":"<id>"} — ouvre l’écran
- {"type":"recheckImports"} — recontrôle imports + proposition de purge HITL si besoin
- {"type":"prepareDossier","dossierKind":"ca3|social|closing|einvoice"} — prépare le dossier déclaratif courant
- {"type":"startFolderWatch"} / {"type":"stopFolderWatch"} — surveillance dossier d’import
NavId autorisés : accueil, guide, cerveau, ma-sas, plan, journaux, ecritures, import-docs, grand-livre, tva, immos, etats, cloture, devis, commandes, factures, relances, einvoice, salaries, conges, paie.
INTERDIT en uiActions : poster une écriture, accepter/ignorer une proposition ledger, payer, envoyer CA3/DSN/facture/PDP. Pour le ledger irréversible : createAdvice + inbox HITL seulement.

PROPOSITIONS DE CONSEIL + ACTIONS (optionnel) :
À la fin de ta réponse textuelle, un seul bloc JSON :

```brain-actions
{"createAdvice":[{"title":"…","rationale":"…","domain":"billing|deadline|integrity|import|hr|advice","navTarget":"accueil|factures|import-docs|tva|…","confidence":"medium"}],"uiActions":[{"type":"navigate","nav":"import-docs"}]}
```

Omets createAdvice et/ou uiActions s’ils sont inutiles. Domaine advice = pure orientation. N’utilise jamais ce bloc pour remplacer une réponse conversationnelle fine."#;

fn recent_user_topics(history: &[(String, String)]) -> String {
    history
        .iter()
        .rev()
        .filter(|(role, _)| role == "user")
        .take(3)
        .map(|(_, c)| c.as_str())
        .collect::<Vec<_>>()
        .join(" | ")
        .to_lowercase()
}

fn looks_like_follow_up(q: &str) -> bool {
    let t = q.trim().to_lowercase();
    matches!(
        t.as_str(),
        "oui"
            | "non"
            | "ok"
            | "d'accord"
            | "daccord"
            | "et après"
            | "et ensuite"
            | "pourquoi"
            | "comment"
            | "explique"
            | "plus"
            | "détails"
            | "details"
    ) || t.starts_with("et ")
        || t.starts_with("mais ")
        || t.starts_with("donc ")
        || t.starts_with("et pour")
        || t.starts_with("et la ")
        || t.starts_with("et le ")
        || t.starts_with("peux-tu")
        || t.starts_with("tu peux")
        || t.contains("plus de détail")
        || t.contains("plus precis")
        || t.contains("plus précis")
}

/// Salut / wake seul — déclenche l’accueil local **une fois**.
fn looks_like_greeting(q: &str) -> bool {
    let mut t = q.trim().to_lowercase();
    for wake in [
        "bonjour hector",
        "salut hector",
        "hey hector",
        "allo hector",
        "allô hector",
        "hello hector",
    ] {
        t = t.replace(wake, " ");
    }
    let t = t
        .chars()
        .map(|c| if c.is_alphanumeric() || c.is_whitespace() { c } else { ' ' })
        .collect::<String>();
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    matches!(
        t.as_str(),
        "" | "bonjour" | "salut" | "hello" | "hey" | "allo" | "allô" | "hector" | "bonsoir"
    )
}

fn already_local_greeted(history: &[(String, String)]) -> bool {
    history.iter().any(|(role, content)| {
        role == "assistant" && content.contains(LOCAL_WELCOME_MARKER)
    })
}

fn looks_like_auth_failure(err: &str) -> bool {
    let e = err.to_lowercase();
    e.contains("http 401")
        || e.contains("http 403")
        || e.contains("authentication")
        || e.contains("invalid x-api-key")
        || e.contains("invalid api key")
        || e.contains("oauth") && (e.contains("401") || e.contains("403") || e.contains("expired"))
        || e.contains("unauthorized")
        || e.contains("forbidden")
}

fn claude_reconnect_reply(ctx: &BrainWorkspaceContext, err: &str) -> String {
    format!(
        "Je n’arrive pas à joindre Claude pour {org} (exercice {fy}). \
         Ouvrez Ma SAS → Hector : Connecter Claude (ou collez une clé sk-ant-api…), \
         puis Détecter → Importer / Enregistrer. Ensuite renvoyez votre question — \
         je ne répète pas l’accueil en boucle.\n\n\
         Détail : {err}",
        org = ctx.organization_name,
        fy = ctx.fiscal_year_label,
        err = if err.len() > 220 {
            format!("{}…", &err[..220])
        } else {
            err.to_string()
        }
    )
}

/// Réponse locale hors intents connus : s’appuie sur le résumé workspace et
/// **varie** selon l’énoncé (jamais le même intro canned).
fn local_contextual_reply(user: &str, ctx: &BrainWorkspaceContext) -> String {
    let raw = user.trim();
    let snippet = if raw.chars().count() > 120 {
        let cut: String = raw.chars().take(117).collect();
        format!("{cut}…")
    } else {
        raw.to_string()
    };
    let mut parts = Vec::new();
    parts.push(format!(
        "Pour « {snippet} » — mode local (sans Claude ou fournisseur indisponible), \
         je m’appuie sur le résumé workspace de {org} (exercice {fy}, autonomie {auto}), \
         sans inventer de soldes.",
        snippet = snippet,
        org = ctx.organization_name,
        fy = ctx.fiscal_year_label,
        auto = ctx.autonomy_level
    ));

    let health = &ctx.health;
    parts.push(format!(
        "État ledger : {posted} écriture(s) postée(s), {drafts} brouillon(s), \
         {imports} import(s) en revue{ecart}.",
        posted = health.posted_count,
        drafts = health.draft_count,
        imports = health.pending_imports,
        ecart = if health.ok {
            String::new()
        } else {
            format!(
                ", écart bilan {} à investiguer",
                euros(health.bilan_ecart_cents)
            )
        }
    ));

    if ctx.open_proposal_count > 0 {
        parts.push(format!(
            "Inbox Accueil : {} élément(s) ouvert(s) — Accepter / Modifier / Reporter / Ignorer restent à vous (HITL).",
            ctx.open_proposal_count
        ));
    } else {
        parts.push(
            "Inbox Accueil : aucune proposition ouverte pour l’instant.".into(),
        );
    }

    let q = raw.to_lowercase();
    if q.contains("cherche")
        || q.contains("recherche")
        || q.contains("trouve")
        || q.contains("où est")
        || q.contains("ou est")
        || q.contains("liste")
    {
        parts.push(
            "Pour chercher dans les imports / le bruit non comptable : dites « recontrôler les imports » \
             (ou le bouton ici). Pour un écran précis : « ouvre Factures / TVA / Import docs… »."
                .into(),
        );
    } else {
        parts.push(
            "Précisez TVA, facture client/fournisseur, import, inbox, clôture, ou « ouvre … » — \
             je réponds et j’exécute les actions UI sûres ; le ledger reste HITL. \
             Pour des réponses fines : Ma SAS → Hector → clé Claude."
                .into(),
        );
    }

    parts.join("\n\n")
}

fn local_welcome_reply(ctx: &BrainWorkspaceContext) -> String {
    let mut text = format!(
        "{marker} {org} (exercice {fy}, autonomie {auto}), \
         je peux répondre à vos questions comptables ou sur l’app, et exécuter des actions sûres \
         (ouvrir un écran, préparer un dossier, recontrôler les imports, lancer la surveillance). \
         En mode local sans clé API (Ma SAS → Hector), je m’appuie sur le résumé workspace sans inventer \
         de soldes ; avec une clé API Claude (Ma SAS → Hector), les réponses deviennent encore plus fines.\n\n\
         Dites « bonjour Hector » à tout moment pour m’appeler — \
         je n’écris jamais au ledger sans votre OK via les propositions.",
        marker = LOCAL_WELCOME_MARKER,
        org = ctx.organization_name,
        fy = ctx.fiscal_year_label,
        auto = ctx.autonomy_level
    );
    if ctx.open_proposal_count > 0 {
        text.push_str(&format!(
            "\n\nAu passage : {} élément(s) attendent dans l’inbox Accueil, si vous voulez qu’on regarde ça ensemble.",
            ctx.open_proposal_count
        ));
    }
    text
}

fn degraded_reply(
    conn: &Connection,
    user: &str,
    ctx: &BrainWorkspaceContext,
    history: &[(String, String)],
) -> (String, Vec<Proposal>, Vec<BrainUiAction>) {
    let q = user.to_lowercase();
    let prior = recent_user_topics(history);
    let topic = if looks_like_follow_up(&q) && !prior.is_empty() {
        format!("{prior} {q}")
    } else {
        q.clone()
    };
    let mut text = String::new();
    let mut proposals_created: Vec<Proposal> = Vec::new();
    let mut ui_actions: Vec<BrainUiAction> = Vec::new();

    if topic.contains("recontrôl")
        || topic.contains("recontrol")
        || topic.contains("purge")
        || topic.contains("non comptable")
        || topic.contains("non-comptable")
        || (topic.contains("nettoyer") && topic.contains("import"))
    {
        match proposals::hector_recheck_imports(conn) {
            Ok(inbox) => {
                let purge = inbox
                    .proposals
                    .iter()
                    .find(|p| p.proposal_type == "purge_non_comptable");
                if let Some(p) = purge {
                    text.push_str(&format!(
                        "J’ai recontrôlé les imports récents : « {} ». \
                         Si ça vous va, confirmez « Purger non-comptable » dans l’inbox Accueil — \
                         on enlève le bruit et on mémorise l’exclusion anti-réimport, sans toucher \
                         au ledger ni aux pièces déjà validées.",
                        p.title
                    ));
                    proposals_created.push(p.clone());
                } else {
                    text.push_str(
                        "Recontrôle terminé : je ne vois pas d’import non comptable en revue pour le moment. \
                         Les factures (ACH/VTE), tickets, relevés et frais restent ; devis et commandes aussi, \
                         côté commercial.",
                    );
                }
            }
            Err(e) => {
                text.push_str(&format!(
                    "Je n’ai pas pu recontrôler les imports tout de suite ({e}). \
                     Vous pouvez réessayer via le bouton « Recontrôler les imports » ici dans Hector."
                ));
            }
        }
        ui_actions.push(BrainUiAction {
            action_type: "recheckImports".into(),
            nav: None,
            dossier_kind: None,
            label: Some("Recontrôle imports".into()),
            done: true,
        });
        return (text, proposals_created, ui_actions);
    }

    // Intentions d’exécution UI (navigation / préparation) — hors ledger.
    let wants_open = topic.contains("ouvre")
        || topic.contains("ouvrir")
        || topic.contains("va sur")
        || topic.contains("aller")
        || topic.contains("montre")
        || topic.contains("affiche")
        || topic.contains("lance")
        || topic.contains("lancer")
        || topic.contains("prépare")
        || topic.contains("prepare")
        || topic.contains("démarre")
        || topic.contains("demarre")
        || topic.contains("active")
        || topic.contains("stoppe")
        || topic.contains("arrête")
        || topic.contains("arrete");

    if topic.contains("solde")
        || topic.contains("trésorerie")
        || topic.contains("tresorerie")
        || topic.contains("bilan")
    {
        text.push_str(
            "Sur les soldes et la trésorerie, je ne peux pas inventer de chiffres : \
             sans clé API je m’appuie seulement sur le résumé workspace, pas sur un grand livre recalculé à la volée. \
             Pour voir les indicateurs de l’exercice, j’ouvre Accueil ; pour le bilan / compte de résultat, \
             États annuels porte les montants réels.",
        );
        if !ctx.health.ok {
            text.push_str(&format!(
                "\n\nPetit signal d’alerte : un écart de bilan de {} apparaît dans le résumé. \
                 Mieux vaut le traiter avant d’envisager une clôture.",
                euros(ctx.health.bilan_ecart_cents)
            ));
        }
        if wants_open || topic.contains("bilan") {
            ui_actions.push(nav_action(if topic.contains("bilan") {
                "etats"
            } else {
                "accueil"
            }));
        }
    } else if topic.contains("tva") || topic.contains("ca3") {
        let prepare = topic.contains("prépare") || topic.contains("prepare");
        if prepare {
            match prepare_dossier_now(conn, "ca3") {
                Ok(label) => {
                    text.push_str(&format!(
                        "Je prépare le dossier CA3 ({label}). L’écran TVA s’ouvre pour la suite : \
                         je peux vous expliquer quoi vérifier, mais je ne déclare ni n’envoie rien — \
                         validation et dépôt restent humains (HITL)."
                    ));
                    ui_actions.push(BrainUiAction {
                        action_type: "prepareDossier".into(),
                        nav: Some("tva".into()),
                        dossier_kind: Some("ca3".into()),
                        label: Some(label),
                        done: true,
                    });
                    ui_actions.push(nav_action("tva"));
                }
                Err(e) => {
                    text.push_str(&format!(
                        "Je voulais préparer le CA3, mais ça a échoué ({e}). \
                         Je vous ouvre quand même l’écran TVA pour continuer à la main."
                    ));
                    ui_actions.push(nav_action("tva"));
                }
            }
        } else {
            text.push_str(
                "Pour la TVA / CA3 : l’écran TVA & tiers porte le brouillon ; s’il y a une proposition \
                 « préparer CA3 » dans l’inbox Accueil, c’est le bon point d’entrée pour valider les montants. \
                 Je peux vous expliquer le parcours et ce qu’il faut vérifier, mais je ne déclare rien \
                 ni n’envoie rien à votre place — validation et dépôt restent humains (HITL).",
            );
            if wants_open {
                ui_actions.push(nav_action("tva"));
                text.push_str("\n\nJe vous ouvre l’écran TVA.");
            }
            if !prior.is_empty() && looks_like_follow_up(&q) {
                text.push_str(
                    "\n\nSi vous vouliez enchaîner sur autre chose (échéance, pièces manquantes, import…), \
                     dites-moi simplement ce qui bloque — on reste dans la même conversation.",
                );
            }
        }
    } else if topic.contains("fournisseur")
        || topic.contains("achat")
        || topic.contains("journal ach")
        || (topic.contains("facture") && topic.contains("reçu"))
    {
        text.push_str(
            "Là on parle bien d’une facture fournisseur : journal ACH (achats). \
             Le flux habituel, c’est Import docs pour la pièce PDF/image, revue des champs, puis \
             Accepter dans l’inbox Accueil — ce geste poste l’écriture ACH. \
             Ce n’est pas une facture client (VTE) : les deux chemins ne se mélangent jamais.",
        );
        if wants_open {
            ui_actions.push(nav_action("import-docs"));
            text.push_str("\n\nJe vous ouvre Import docs.");
        }
    } else if topic.contains("vente")
        || topic.contains("vte")
        || (topic.contains("client")
            && (topic.contains("facture")
                || topic.contains("encaiss")
                || topic.contains("relance")))
        || (topic.contains("facture") && topic.contains("client"))
    {
        text.push_str(
            "Côté facture client, on est sur le journal VTE (ventes) : écran Factures / Encaisser, \
             et les posts ou relances passent par l’inbox Accueil pour validation humaine. \
             Ce n’est pas un achat fournisseur (ACH) — si le PDF vient d’un tiers, c’est plutôt Import docs.",
        );
        if wants_open {
            ui_actions.push(nav_action("factures"));
            text.push_str("\n\nJe vous ouvre Factures.");
        }
    } else if topic.contains("facture") || topic.contains("devis") || topic.contains("relance") {
        text.push_str(
            "Avant d’aiguiller, j’ai besoin du sens de la pièce : facture client (VTE, écran Factures) \
             ou facture fournisseur (ACH, Import docs) ? Les deux circuits sont séparés exprès. \
             Devis et relances restent du côté commercial client, sans écriture tant que vous n’avez \
             pas validé une proposition.",
        );
        if topic.contains("devis") && wants_open {
            ui_actions.push(nav_action("devis"));
        } else if topic.contains("relance") && wants_open {
            ui_actions.push(nav_action("relances"));
        }
    } else if (topic.contains("surveill") || topic.contains("watch") || topic.contains("dossier"))
        && (topic.contains("import")
            || topic.contains("lance")
            || topic.contains("démarre")
            || topic.contains("demarre")
            || topic.contains("active")
            || topic.contains("arrête")
            || topic.contains("arrete")
            || topic.contains("stop"))
    {
        let stop = topic.contains("arrête")
            || topic.contains("arrete")
            || topic.contains("stop")
            || topic.contains("stoppe");
        if stop {
            text.push_str(
                "J’arrête la surveillance de dossier d’import. Les pièces déjà en file restent à traiter dans Import docs.",
            );
            ui_actions.push(BrainUiAction {
                action_type: "stopFolderWatch".into(),
                nav: Some("import-docs".into()),
                dossier_kind: None,
                label: Some("Arrêt surveillance dossier".into()),
                done: false,
            });
        } else {
            text.push_str(
                "Je démarre la surveillance du dossier d’import et je vous ouvre Import docs. \
                 Seuls les types reconnus à confiance suffisante seront enfilés — pas tout PDF trouvé.",
            );
            ui_actions.push(BrainUiAction {
                action_type: "startFolderWatch".into(),
                nav: Some("import-docs".into()),
                dossier_kind: None,
                label: Some("Surveillance dossier démarrée".into()),
                done: false,
            });
        }
    } else if topic.contains("import") || topic.contains("pièce") || topic.contains("ocr") {
        text.push_str(
            "Sur l’import : chaque pièce est typée (fournisseur ACH, client VTE, frais, relevé…). \
             Le dossier surveillé et le compagnon n’enfilent que les types reconnus avec une confiance \
             suffisante ; une pièce filtrée ou purgée n’est pas réimportée. \
             Accepter dans l’inbox poste l’écriture — jamais sans votre OK. \
             Si la file est bruitée, je peux recontrôler et proposer une purge non-comptable (HITL).",
        );
        if wants_open {
            ui_actions.push(nav_action("import-docs"));
            text.push_str("\n\nJe vous ouvre Import docs.");
        }
    } else if topic.contains("paie") || topic.contains("salaire") || topic.contains("dsn") {
        let prepare = topic.contains("prépare") || topic.contains("prepare");
        if prepare {
            match prepare_dossier_now(conn, "social") {
                Ok(label) => {
                    text.push_str(&format!(
                        "Je prépare le dossier social / DSN ({label}). L’écran Paie s’ouvre ; \
                         le dépôt DSN reste toujours une décision humaine."
                    ));
                    ui_actions.push(BrainUiAction {
                        action_type: "prepareDossier".into(),
                        nav: Some("paie".into()),
                        dossier_kind: Some("social".into()),
                        label: Some(label),
                        done: true,
                    });
                    ui_actions.push(nav_action("paie"));
                }
                Err(e) => {
                    text.push_str(&format!(
                        "Préparation social/DSN impossible pour l’instant ({e}). J’ouvre Paie."
                    ));
                    ui_actions.push(nav_action("paie"));
                }
            }
        } else {
            text.push_str(
                "Pour la paie : RH → Paie pour les bulletins ; les OD paie remontent comme propositions \
                 à valider. La DSN, c’est un export orienté — le dépôt reste toujours une décision humaine, \
                 je ne l’envoie pas tout seul.",
            );
            if wants_open {
                ui_actions.push(nav_action("paie"));
            }
        }
    } else if topic.contains("clôtur")
        || topic.contains("clotur")
        || topic.contains("fec")
    {
        let prepare = topic.contains("prépare") || topic.contains("prepare");
        if prepare {
            match prepare_dossier_now(conn, "closing") {
                Ok(label) => {
                    text.push_str(&format!(
                        "Je prépare le dossier de clôture ({label}). Checklist et FEC brouillon restent \
                         sous votre contrôle — je ne verrouille pas l’exercice."
                    ));
                    ui_actions.push(BrainUiAction {
                        action_type: "prepareDossier".into(),
                        nav: Some("cloture".into()),
                        dossier_kind: Some("closing".into()),
                        label: Some(label),
                        done: true,
                    });
                    ui_actions.push(nav_action("cloture"));
                }
                Err(e) => {
                    text.push_str(&format!(
                        "Préparation clôture impossible ({e}). J’ouvre l’écran Clôture & FEC."
                    ));
                    ui_actions.push(nav_action("cloture"));
                }
            }
        } else {
            text.push_str(
                "Clôture & FEC : il y a une checklist et un export brouillon. \
                 Le verrouillage d’exercice, lui, reste une décision humaine — je peux vous dire quoi \
                 regarder avant, mais je ne clôture pas à votre place.",
            );
            if wants_open {
                ui_actions.push(nav_action("cloture"));
            }
        }
    } else if topic.contains("propos")
        || topic.contains("inbox")
        || topic.contains("à traiter")
        || topic.contains("a traiter")
        || topic.contains("accueil")
    {
        if ctx.open_proposal_count == 0 {
            text.push_str(&format!(
                "Pour {}, l’inbox Accueil est calme : aucune proposition ouverte pour l’instant. \
                 Si quelque chose arrive (import, TVA, conseil…), ça apparaîtra là — Accepter / Modifier / \
                 Reporter / Ignorer restent à vous.",
                ctx.organization_name
            ));
        } else {
            text.push_str(&format!(
                "Pour {}, je vois {} proposition(s) ouverte(s) dans l’inbox Accueil. \
                 C’est le bon endroit pour les traiter une par une (Accepter, Modifier, Reporter ou Ignorer) — \
                 je peux vous aider à prioriser si vous me décrivez ce qui vous préoccupe.",
                ctx.organization_name, ctx.open_proposal_count
            ));
        }
        ui_actions.push(nav_action("accueil"));
        text.push_str("\n\nJe vous ouvre Accueil.");
    } else {
        // Navigation générique par nom d’écran.
        if let Some(nav) = infer_nav_from_topic(&topic) {
            text.push_str(&format!(
                "D’accord — j’ouvre l’écran « {nav} ». Dites-moi ce que vous voulez y faire \
                 (expliquer, préparer, recontrôler…) ; je n’écris jamais au ledger sans votre OK."
            ));
            ui_actions.push(nav_action(nav));
        } else if looks_like_greeting(&q) && !already_local_greeted(history) {
            // Accueil canned : **une seule fois** par fil (évite la boucle vocale).
            text.push_str(&local_welcome_reply(ctx));
        } else {
            // Toute autre phrase → réponse workspace distincte (même sans clé API).
            text.push_str(&local_contextual_reply(user, ctx));
        }
    }

    // Ne pas rattacher un tip inbox générique sur l’accueil / la réponse contextuelle
    // (elles mentionnent déjà l’inbox) — évite un second paragraphe identique à chaque tour.
    if ctx.open_proposal_count > 0
        && !topic.contains("propos")
        && !topic.contains("inbox")
        && !topic.contains("à traiter")
        && !topic.contains("a traiter")
        && !text.contains(LOCAL_WELCOME_MARKER)
        && !text.to_lowercase().contains("inbox")
        && !text.to_lowercase().contains("proposition")
    {
        text.push_str(&format!(
            "\n\nSinon, {} élément(s) sont encore dans l’inbox Accueil si vous voulez y revenir.",
            ctx.open_proposal_count
        ));
    }

    (text, proposals_created, ui_actions)
}

fn nav_action(nav: &str) -> BrainUiAction {
    BrainUiAction {
        action_type: "navigate".into(),
        nav: Some(nav.into()),
        dossier_kind: None,
        label: Some(format!("Ouvrir {nav}")),
        done: false,
    }
}

fn allowed_nav(nav: &str) -> bool {
    matches!(
        nav,
        "accueil"
            | "guide"
            | "cerveau"
            | "ma-sas"
            | "plan"
            | "journaux"
            | "ecritures"
            | "import-docs"
            | "grand-livre"
            | "tva"
            | "immos"
            | "etats"
            | "cloture"
            | "devis"
            | "commandes"
            | "factures"
            | "relances"
            | "einvoice"
            | "salaries"
            | "conges"
            | "paie"
    )
}

fn infer_nav_from_topic(topic: &str) -> Option<&'static str> {
    let openish = topic.contains("ouvre")
        || topic.contains("ouvrir")
        || topic.contains("va sur")
        || topic.contains("montre")
        || topic.contains("affiche")
        || topic.contains("aller");
    if !openish {
        return None;
    }
    if topic.contains("import") {
        return Some("import-docs");
    }
    if topic.contains("facture") {
        return Some("factures");
    }
    if topic.contains("devis") {
        return Some("devis");
    }
    if topic.contains("commande") {
        return Some("commandes");
    }
    if topic.contains("écriture") || topic.contains("ecriture") || topic.contains("journal") {
        return Some("ecritures");
    }
    if topic.contains("grand livre") || topic.contains("grand-livre") {
        return Some("grand-livre");
    }
    if topic.contains("immo") {
        return Some("immos");
    }
    if topic.contains("état") || topic.contains("etat") || topic.contains("bilan") {
        return Some("etats");
    }
    if topic.contains("ma sas") || topic.contains("réglage") || topic.contains("reglage") {
        return Some("ma-sas");
    }
    if topic.contains("guide") {
        return Some("guide");
    }
    if topic.contains("salari") {
        return Some("salaries");
    }
    if topic.contains("congé") || topic.contains("conge") {
        return Some("conges");
    }
    if topic.contains("e-facture") || topic.contains("einvoice") || topic.contains("pdp") {
        return Some("einvoice");
    }
    if topic.contains("plan comptable") || topic.contains("comptes") {
        return Some("plan");
    }
    None
}

fn prepare_dossier_now(conn: &Connection, kind: &str) -> DbResult<String> {
    let today = today_ymd();
    match kind {
        "ca3" | "tva" => {
            let ensured = declarations::ensure_ca3_dossiers(conn, &today)?;
            let key = ensured
                .first()
                .map(|d| d.period_key.clone())
                .ok_or_else(|| "Aucun dossier CA3 dans la fenêtre courante".to_string())?;
            let d = declarations::prepare_ca3_dossier(conn, &key)?;
            Ok(format!("CA3 {}", d.period_key))
        }
        "social" | "dsn" => {
            let ensured = declarations::ensure_social_dossiers(conn, &today)?;
            let key = ensured
                .first()
                .map(|d| d.period_key.clone())
                .ok_or_else(|| "Aucun dossier social dans la fenêtre courante".to_string())?;
            let d = declarations::prepare_social_dossier(conn, &key)?;
            Ok(format!("Social/DSN {}", d.period_key))
        }
        "closing" | "cloture" => {
            let ensured = declarations::ensure_closing_dossiers(conn, &today)?;
            let key = ensured
                .first()
                .map(|d| d.period_key.clone())
                .ok_or_else(|| "Aucun dossier clôture dans la fenêtre courante".to_string())?;
            let d = declarations::prepare_closing_dossier(conn, &key)?;
            Ok(format!("Clôture {}", d.period_key))
        }
        "einvoice" => {
            let ensured = declarations::ensure_einvoice_dossiers(conn, &today)?;
            let key = ensured
                .first()
                .map(|d| d.period_key.clone())
                .ok_or_else(|| "Aucun dossier e-facture dans la fenêtre courante".to_string())?;
            let d = declarations::prepare_einvoice_dossier(conn, &key)?;
            Ok(format!("E-facture {}", d.period_key))
        }
        other => Err(format!("Type de dossier inconnu : {other}").into()),
    }
}

fn extract_brain_actions(reply: &str) -> (String, Option<Value>) {
    const START: &str = "```brain-actions";
    const END: &str = "```";
    if let Some(i) = reply.find(START) {
        let after = &reply[i + START.len()..];
        let after = after.trim_start_matches(|c: char| c == '\r' || c == '\n');
        if let Some(j) = after.find(END) {
            let json_str = after[..j].trim();
            let cleaned = format!("{}{}", &reply[..i], &after[j + END.len()..])
                .trim()
                .to_string();
            let parsed = serde_json::from_str::<Value>(json_str).ok();
            return (cleaned, parsed);
        }
    }
    (reply.trim().to_string(), None)
}

fn apply_brain_actions(
    conn: &Connection,
    actions: &Value,
) -> DbResult<(Vec<Proposal>, Vec<BrainUiAction>)> {
    let mut created = Vec::new();
    if let Some(arr) = actions.get("createAdvice").and_then(|v| v.as_array()) {
        for (idx, item) in arr.iter().take(3).enumerate() {
            let title = item
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("Conseil Hector")
                .trim();
            if title.is_empty() {
                continue;
            }
            let rationale = item
                .get("rationale")
                .and_then(|v| v.as_str())
                .unwrap_or("Proposition créée par Hector — à valider dans l’inbox.")
                .to_string();
            let domain = item
                .get("domain")
                .and_then(|v| v.as_str())
                .unwrap_or("advice")
                .to_string();
            let nav = item
                .get("navTarget")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let confidence = item
                .get("confidence")
                .and_then(|v| v.as_str())
                .unwrap_or("medium");
            let confidence = match confidence {
                "high" | "low" | "medium" => confidence,
                _ => "medium",
            };
            let key = format!("brain:advice:{}:{}", today_ymd(), idx);
            let p = proposals::upsert_advisory_proposal(
                conn,
                proposals::AdvisoryProposalInput {
                    title: title.to_string(),
                    rationale,
                    rationale_detail: Some(
                        "Créée par Hector. Accepter = prise en charge (aucune écriture automatique)."
                            .into(),
                    ),
                    domain,
                    nav_target: nav,
                    confidence: confidence.into(),
                    provenance_key: key,
                    impact: json!({ "source": "brain", "hitl": true }),
                },
            )?;
            created.push(p);
        }
    }

    let mut ui_actions = Vec::new();
    if let Some(arr) = actions.get("uiActions").and_then(|v| v.as_array()) {
        for item in arr.iter().take(6) {
            let Some(kind) = item.get("type").and_then(|v| v.as_str()) else {
                continue;
            };
            // Interdit : mutations ledger / envois.
            if matches!(
                kind,
                "postEntry"
                    | "acceptProposal"
                    | "dismissProposal"
                    | "pay"
                    | "sendDeclaration"
                    | "sendInvoice"
            ) {
                continue;
            }
            match kind {
                "navigate" => {
                    let nav = item.get("nav").and_then(|v| v.as_str()).unwrap_or("");
                    if allowed_nav(nav) {
                        ui_actions.push(nav_action(nav));
                    }
                }
                "recheckImports" => {
                    if let Ok(inbox) = proposals::hector_recheck_imports(conn) {
                        let _ = inbox;
                    }
                    ui_actions.push(BrainUiAction {
                        action_type: "recheckImports".into(),
                        nav: Some("accueil".into()),
                        dossier_kind: None,
                        label: Some("Recontrôle imports".into()),
                        done: true,
                    });
                }
                "prepareDossier" => {
                    let dk = item
                        .get("dossierKind")
                        .or_else(|| item.get("kind"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    match prepare_dossier_now(conn, dk) {
                        Ok(label) => {
                            let nav = match dk {
                                "ca3" | "tva" => "tva",
                                "social" | "dsn" => "paie",
                                "closing" | "cloture" => "cloture",
                                "einvoice" => "einvoice",
                                _ => "accueil",
                            };
                            ui_actions.push(BrainUiAction {
                                action_type: "prepareDossier".into(),
                                nav: Some(nav.into()),
                                dossier_kind: Some(dk.into()),
                                label: Some(label),
                                done: true,
                            });
                            if allowed_nav(nav) {
                                ui_actions.push(nav_action(nav));
                            }
                        }
                        Err(_) => continue,
                    }
                }
                "startFolderWatch" => {
                    ui_actions.push(BrainUiAction {
                        action_type: "startFolderWatch".into(),
                        nav: Some("import-docs".into()),
                        dossier_kind: None,
                        label: Some("Surveillance dossier".into()),
                        done: false,
                    });
                }
                "stopFolderWatch" => {
                    ui_actions.push(BrainUiAction {
                        action_type: "stopFolderWatch".into(),
                        nav: None,
                        dossier_kind: None,
                        label: Some("Arrêt surveillance".into()),
                        done: false,
                    });
                }
                _ => {}
            }
        }
    }

    Ok((created, ui_actions))
}

fn system_with_context(ctx_summary: &str) -> String {
    format!("{SYSTEM_PROMPT}\n\n--- CONTEXTE WORKSPACE ---\n{ctx_summary}")
}

/// Paramètre `system` Messages API.
/// - Clé Console (`x-api-key`) : string Hector seule.
/// - OAuth Bearer : tableau — 1er bloc = identité Claude Code exacte, 2e = Hector.
fn anthropic_system_param(ctx_summary: &str, oauth_bearer: bool) -> Value {
    let hector = system_with_context(ctx_summary);
    if oauth_bearer {
        json!([
            { "type": "text", "text": CLAUDE_CODE_OAUTH_SYSTEM_IDENTITY },
            { "type": "text", "text": hector },
        ])
    } else {
        json!(hector)
    }
}

/// Corps Messages API (sans sampling : Sonnet 5.5+ renvoie 400 sur `temperature`).
fn anthropic_messages_body(
    settings: &BrainSettings,
    ctx_summary: &str,
    history: &[(String, String)],
    user: &str,
    oauth_bearer: bool,
) -> Value {
    json!({
        "model": settings.api_model,
        // Marge pour thinking adaptatif Sonnet 5.5 + réponse texte (évite « Réponse Claude vide »).
        "max_tokens": 8192,
        "output_config": { "effort": ANTHROPIC_CHAT_EFFORT },
        "system": anthropic_system_param(ctx_summary, oauth_bearer),
        "messages": anthropic_messages(history, user),
    })
}

fn format_anthropic_http_error(status: u16, body: &str) -> String {
    let detail = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| {
            v.pointer("/error/message")
                .and_then(|m| m.as_str())
                .map(|m| m.to_string())
        })
        .filter(|m| !m.trim().is_empty())
        .unwrap_or_else(|| {
            let trimmed = body.trim();
            if trimmed.is_empty() {
                format!("status code {status}")
            } else if trimmed.len() > 280 {
                format!("{}…", &trimmed[..280])
            } else {
                trimmed.to_string()
            }
        });
    format!("Appel Claude échoué : HTTP {status} : {detail}")
}

/// Historique chat → messages Anthropic (rôles user/assistant alternés, 1er = user).
fn anthropic_messages(history: &[(String, String)], user: &str) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    for (role, content) in history.iter().take(16) {
        let content = content.trim();
        if content.is_empty() {
            // Contenu vide → 400 « text content blocks must be non-empty ».
            continue;
        }
        let role = if role == "assistant" {
            "assistant"
        } else {
            "user"
        };
        if let Some(last) = out.last_mut() {
            if last.get("role").and_then(|v| v.as_str()) == Some(role) {
                if let Some(prev) = last.get_mut("content").and_then(|v| v.as_str()) {
                    let merged = format!("{prev}\n\n{content}");
                    last["content"] = json!(merged);
                    continue;
                }
            }
        }
        out.push(json!({ "role": role, "content": content }));
    }
    let user = user.trim();
    if !user.is_empty() {
        if let Some(last) = out.last() {
            if last.get("role").and_then(|v| v.as_str()) == Some("user") {
                if let Some(prev) = last.get("content").and_then(|v| v.as_str()) {
                    let merged = format!("{prev}\n\n{user}");
                    out.last_mut().unwrap()["content"] = json!(merged);
                }
            } else {
                out.push(json!({ "role": "user", "content": user }));
            }
        } else {
            out.push(json!({ "role": "user", "content": user }));
        }
    }
    // Anthropic exige que le premier message soit user.
    if out
        .first()
        .and_then(|m| m.get("role"))
        .and_then(|v| v.as_str())
        == Some("assistant")
    {
        out.insert(
            0,
            json!({ "role": "user", "content": "(début de conversation)" }),
        );
    }
    out
}

fn call_anthropic_messages(
    settings: &BrainSettings,
    api_key: &str,
    ctx_summary: &str,
    history: &[(String, String)],
    user: &str,
) -> Result<String, String> {
    let oauth_bearer = anthropic_uses_bearer(api_key);
    let body = anthropic_messages_body(settings, ctx_summary, history, user, oauth_bearer);

    let url = format!("{}/messages", settings.api_base.trim_end_matches('/'));
    // Clé API Console → x-api-key ; token OAuth CLI (ant / claude) → Bearer
    // + anthropic-beta oauth-2025-04-20 (sinon Messages rejette le Bearer).
    // Ne jamais combiner x-api-key + Bearer / beta OAuth sur la même requête.
    let mut req = ureq::post(&url)
        .set("anthropic-version", ANTHROPIC_VERSION)
        .set("Content-Type", "application/json")
        .timeout(std::time::Duration::from_secs(60));
    if oauth_bearer {
        req = req
            .set("Authorization", &format!("Bearer {api_key}"))
            .set("anthropic-beta", ANTHROPIC_OAUTH_BETA);
    } else {
        req = req.set("x-api-key", api_key);
    }
    let resp = match req.send_json(body) {
        Ok(r) => r,
        Err(ureq::Error::Status(code, r)) => {
            let raw = r
                .into_string()
                .unwrap_or_default();
            return Err(format_anthropic_http_error(code, &raw));
        }
        Err(e) => return Err(format!("Appel Claude échoué : {e}")),
    };

    let status = resp.status();
    let value: Value = resp
        .into_json()
        .map_err(|e| format!("Réponse Claude illisible : {e}"))?;
    if !(200..300).contains(&status) {
        let msg = value
            .pointer("/error/message")
            .and_then(|v| v.as_str())
            .unwrap_or("erreur fournisseur");
        return Err(format!("Claude HTTP {status} : {msg}"));
    }
    // content[] : blocs texte (ignorer thinking / tool_use éventuels)
    if let Some(arr) = value.get("content").and_then(|v| v.as_array()) {
        let mut texts = Vec::new();
        for block in arr {
            if block.get("type").and_then(|v| v.as_str()) == Some("text") {
                if let Some(t) = block.get("text").and_then(|v| v.as_str()) {
                    if !t.is_empty() {
                        texts.push(t.to_string());
                    }
                }
            }
        }
        if !texts.is_empty() {
            return Ok(texts.join("\n"));
        }
    }
    Err("Réponse Claude vide".into())
}

fn call_openai_compatible(
    settings: &BrainSettings,
    api_key: &str,
    ctx_summary: &str,
    history: &[(String, String)],
    user: &str,
) -> Result<String, String> {
    let mut messages = Vec::new();
    messages.push(json!({
        "role": "system",
        "content": system_with_context(ctx_summary)
    }));
    for (role, content) in history.iter().take(16) {
        messages.push(json!({ "role": role, "content": content }));
    }
    messages.push(json!({ "role": "user", "content": user }));

    let body = json!({
        "model": settings.api_model,
        "messages": messages,
        "temperature": 0.55,
    });

    let url = format!(
        "{}/chat/completions",
        settings.api_base.trim_end_matches('/')
    );
    let resp = ureq::post(&url)
        .set("Authorization", &format!("Bearer {api_key}"))
        .set("Content-Type", "application/json")
        .timeout(std::time::Duration::from_secs(60))
        .send_json(body)
        .map_err(|e| format!("Appel LLM échoué : {e}"))?;

    let status = resp.status();
    let value: Value = resp
        .into_json()
        .map_err(|e| format!("Réponse LLM illisible : {e}"))?;
    if !(200..300).contains(&status) {
        let msg = value
            .pointer("/error/message")
            .and_then(|v| v.as_str())
            .unwrap_or("erreur fournisseur");
        return Err(format!("LLM HTTP {status} : {msg}"));
    }
    value
        .pointer("/choices/0/message/content")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .ok_or_else(|| "Réponse LLM vide".to_string())
}

fn call_llm(
    settings: &BrainSettings,
    api_key: &str,
    ctx_summary: &str,
    history: &[(String, String)],
    user: &str,
) -> Result<String, String> {
    // Credential Anthropic → toujours Messages API, même si meta encore OpenAI.
    if looks_like_anthropic_key(api_key) || is_anthropic_base(&settings.api_base) {
        let mut effective = settings.clone();
        coerce_claude_endpoint(&mut effective.api_base, &mut effective.api_model);
        call_anthropic_messages(&effective, api_key, ctx_summary, history, user)
    } else {
        call_openai_compatible(settings, api_key, ctx_summary, history, user)
    }
}

pub fn send_brain_message(
    conn: &Connection,
    content: &str,
    mode: &str,
) -> DbResult<BrainChatResult> {
    let text = content.trim();
    if text.is_empty() {
        return Err("Message vide".into());
    }
    if text.len() > 8_000 {
        return Err("Message trop long (8 000 caractères max)".into());
    }
    let mode = if mode == "voice" { "voice" } else { "text" };

    let user_msg = insert_message(conn, "user", text, mode, &json!({}))?;
    let ctx = build_workspace_context(conn)?;
    let settings = get_brain_settings(conn)?;

    let history_rows = list_brain_messages(conn, Some(24))?;
    let history: Vec<(String, String)> = history_rows
        .iter()
        .filter(|m| m.id != user_msg.id)
        .filter(|m| m.role == "user" || m.role == "assistant")
        .map(|m| (m.role.clone(), m.content.clone()))
        .collect();

    let (reply_text, mut created, mut ui_actions, degraded, error) =
        if settings.has_api_key {
            match meta_get(conn, META_API_KEY_ENC)? {
                Some(enc) => match decrypt_secret(conn, &enc) {
                    Ok(key) => match call_llm(
                        &settings,
                        &key,
                        &ctx.summary,
                        &history,
                        text,
                    ) {
                        Ok(raw) => {
                            let (clean, actions) = extract_brain_actions(&raw);
                            let (created, ui) = if let Some(a) = actions.as_ref() {
                                apply_brain_actions(conn, a).unwrap_or_default()
                            } else {
                                (Vec::new(), Vec::new())
                            };
                            (clean, created, ui, false, None)
                        }
                        Err(e) => {
                            // Auth / vault : message de reconnexion — pas l’accueil canned
                            // (sinon boucle vocale « Je vous écoute… » à chaque tour).
                            if looks_like_auth_failure(&e) {
                                (
                                    format!(
                                        "{}\n\n(Le fournisseur LLM a échoué : {e})",
                                        claude_reconnect_reply(&ctx, &e)
                                    ),
                                    Vec::new(),
                                    Vec::new(),
                                    true,
                                    Some(e),
                                )
                            } else {
                                let (fallback, c, ui) =
                                    degraded_reply(conn, text, &ctx, &history);
                                (
                                    format!(
                                        "{fallback}\n\n(Le fournisseur LLM a échoué : {e})"
                                    ),
                                    c,
                                    ui,
                                    true,
                                    Some(e),
                                )
                            }
                        }
                    },
                    Err(e) => {
                        let msg = claude_reconnect_reply(&ctx, &e.to_string());
                        (
                            format!("{msg}\n\n(Clé API illisible : {e})"),
                            Vec::new(),
                            Vec::new(),
                            true,
                            Some(e.to_string()),
                        )
                    }
                },
                None => {
                    let (t, c, ui) = degraded_reply(conn, text, &ctx, &history);
                    (t, c, ui, true, None)
                }
            }
        } else {
            let (t, c, ui) = degraded_reply(conn, text, &ctx, &history);
            (t, c, ui, true, None)
        };

    let meta = json!({
        "degraded": degraded,
        "createdProposalIds": created.iter().map(|p| p.id).collect::<Vec<_>>(),
        "uiActions": ui_actions,
        "error": error,
    });
    let assistant = insert_message(conn, "assistant", &reply_text, mode, &meta)?;

    // Recharger les propositions créées (état frais)
    let mut fresh = Vec::new();
    for p in created.drain(..) {
        if let Ok(g) = proposals::get_proposal(conn, p.id) {
            fresh.push(g);
        }
    }

    Ok(BrainChatResult {
        user_message: user_msg,
        assistant_message: assistant,
        degraded,
        context: ctx,
        created_proposals: fresh,
        settings,
        ui_actions: std::mem::take(&mut ui_actions),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;
    use crate::models::CreateWorkspaceInput;
    use tempfile::tempdir;

    fn open_test() -> (tempfile::TempDir, Connection) {
        let dir = tempdir().unwrap();
        let path = dir.path().join("brain.sascompta");
        let input = CreateWorkspaceInput {
            path: Some(path.display().to_string()),
            password: "SecretPass1".into(),
            org_name: "Brain SAS".into(),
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
    fn migrate_and_settings_roundtrip() {
        let (_dir, conn) = open_test();
        migrate_brain(&conn).unwrap();
        let s = get_brain_settings(&conn).unwrap();
        assert!(!s.has_api_key);
        assert_eq!(s.api_model, DEFAULT_MODEL);

        let s2 = set_brain_settings(
            &conn,
            &BrainSettingsInput {
                api_base: Some("https://api.anthropic.com/v1".into()),
                api_model: Some("claude-sonnet-5-5".into()),
                api_key: Some("sk-ant-test-secret".into()),
                tts_enabled: Some(true),
            },
        )
        .unwrap();
        assert!(s2.has_api_key);
        assert!(s2.tts_enabled);
        assert!(is_anthropic_base(&s2.api_base));
        assert_eq!(s2.api_model, "claude-sonnet-5-5");

        let enc = meta_get(&conn, META_API_KEY_ENC).unwrap().unwrap();
        assert!(!enc.contains("sk-ant"));
        let plain = decrypt_secret(&conn, &enc).unwrap();
        assert_eq!(plain, "sk-ant-test-secret");

        // clear key
        let s3 = set_brain_settings(
            &conn,
            &BrainSettingsInput {
                api_base: None,
                api_model: None,
                api_key: Some("".into()),
                tts_enabled: None,
            },
        )
        .unwrap();
        assert!(!s3.has_api_key);
    }

    #[test]
    fn anthropic_key_auto_switches_from_openai_defaults() {
        let (_dir, conn) = open_test();
        migrate_brain(&conn).unwrap();
        let s = set_brain_settings(
            &conn,
            &BrainSettingsInput {
                api_base: Some("https://api.openai.com/v1".into()),
                api_model: Some("gpt-4o-mini".into()),
                api_key: Some("sk-ant-api03-example".into()),
                tts_enabled: None,
            },
        )
        .unwrap();
        assert!(s.has_api_key);
        assert!(is_anthropic_base(&s.api_base));
        assert_eq!(s.api_model, DEFAULT_MODEL);
        assert!(!meta_get(&conn, META_API_KEY_ENC).unwrap().unwrap().contains("sk-ant"));
    }

    #[test]
    fn oauth_token_also_switches_from_openai_leftovers() {
        let (_dir, conn) = open_test();
        migrate_brain(&conn).unwrap();
        let s = set_brain_settings(
            &conn,
            &BrainSettingsInput {
                api_base: Some("https://api.openai.com/v1".into()),
                api_model: Some("gpt-4o-mini".into()),
                api_key: Some("sk-ant-oat01-oauth-token-xyz".into()),
                tts_enabled: None,
            },
        )
        .unwrap();
        assert!(is_anthropic_base(&s.api_base));
        assert_eq!(s.api_model, DEFAULT_MODEL);
        assert!(anthropic_uses_bearer("sk-ant-oat01-oauth-token-xyz"));
    }

    #[test]
    fn get_settings_heals_openai_leftovers_when_anthropic_key_in_vault() {
        let (_dir, conn) = open_test();
        migrate_brain(&conn).unwrap();
        // Simule un workspace cassé : clé Claude + meta encore OpenAI.
        let enc = encrypt_secret(&conn, "sk-ant-api03-healme").unwrap();
        meta_set(&conn, META_API_KEY_ENC, &enc).unwrap();
        meta_set(&conn, META_API_BASE, "https://api.openai.com/v1").unwrap();
        meta_set(&conn, META_API_MODEL, "gpt-4o-mini").unwrap();

        let s = get_brain_settings(&conn).unwrap();
        assert!(s.has_api_key);
        assert!(is_anthropic_base(&s.api_base), "heal base: {}", s.api_base);
        assert_eq!(s.api_model, DEFAULT_MODEL);
        // Persisté
        assert_eq!(
            meta_get(&conn, META_API_BASE).unwrap().as_deref(),
            Some(DEFAULT_API_BASE)
        );
        assert_eq!(
            meta_get(&conn, META_API_MODEL).unwrap().as_deref(),
            Some(DEFAULT_MODEL)
        );
    }

    #[test]
    fn save_without_retyping_key_still_purges_openai_leftovers() {
        let (_dir, conn) = open_test();
        migrate_brain(&conn).unwrap();
        set_brain_settings(
            &conn,
            &BrainSettingsInput {
                api_base: Some(DEFAULT_API_BASE.into()),
                api_model: Some(DEFAULT_MODEL.into()),
                api_key: Some("sk-ant-api03-already".into()),
                tts_enabled: None,
            },
        )
        .unwrap();
        // UI encore collée sur OpenAI ; Enregistrer sans re-coller la clé.
        let s = set_brain_settings(
            &conn,
            &BrainSettingsInput {
                api_base: Some("https://api.openai.com/v1".into()),
                api_model: Some("gpt-4o-mini".into()),
                api_key: None,
                tts_enabled: None,
            },
        )
        .unwrap();
        assert!(is_anthropic_base(&s.api_base));
        assert_eq!(s.api_model, DEFAULT_MODEL);
        assert!(s.has_api_key);
    }

    #[test]
    fn call_llm_routes_anthropic_even_if_base_still_openai() {
        // Ne fait pas d’HTTP : vérifie seulement la sélection d’endpoint
        // via coerce (settings effectifs).
        let mut base = "https://api.openai.com/v1".to_string();
        let mut model = "gpt-4o-mini".to_string();
        assert!(looks_like_anthropic_key("sk-ant-api03-x"));
        coerce_claude_endpoint(&mut base, &mut model);
        assert!(is_anthropic_base(&base));
        assert_eq!(model, DEFAULT_MODEL);
        assert!(!anthropic_uses_bearer("sk-ant-api03-x"));
        assert!(anthropic_uses_bearer("sk-ant-oat01-y"));
    }

    #[test]
    fn oauth_bearer_requires_anthropic_beta_header() {
        // Contrat Messages API : Bearer OAuth sans oauth-2025-04-20 est rejeté.
        assert_eq!(ANTHROPIC_OAUTH_BETA, "oauth-2025-04-20");
        assert_eq!(ANTHROPIC_VERSION, "2026-10-21");
        assert!(anthropic_uses_bearer("sk-ant-oat01-from-ant-auth-login"));
        assert!(!anthropic_uses_bearer("sk-ant-api03-console-key"));
    }

    #[test]
    fn degraded_greeting_only_once_then_contextual() {
        let (_dir, conn) = open_test();
        migrate_brain(&conn).unwrap();
        let first = send_brain_message(&conn, "Bonjour Hector", "voice").unwrap();
        assert!(first.degraded);
        assert!(
            first.assistant_message.content.contains(LOCAL_WELCOME_MARKER),
            "first turn should welcome: {}",
            first.assistant_message.content
        );
        let second = send_brain_message(&conn, "où en est la TVA ?", "voice").unwrap();
        assert!(second.degraded);
        assert!(
            !second.assistant_message.content.contains(LOCAL_WELCOME_MARKER),
            "must not re-emit welcome: {}",
            second.assistant_message.content
        );
        assert!(
            second.assistant_message.content.contains("où en est la TVA")
                || second.assistant_message.content.to_lowercase().contains("tva"),
            "second turn must answer the utterance: {}",
            second.assistant_message.content
        );
        let third = send_brain_message(&conn, "liste les imports en revue", "text").unwrap();
        assert!(third.degraded);
        assert!(!third.assistant_message.content.contains(LOCAL_WELCOME_MARKER));
        assert_ne!(
            second.assistant_message.content,
            third.assistant_message.content,
            "distinct utterances must not share the same local reply"
        );
    }

    #[test]
    fn degraded_non_greeting_never_starts_with_welcome() {
        let (_dir, conn) = open_test();
        migrate_brain(&conn).unwrap();
        let r = send_brain_message(&conn, "Peux-tu m’expliquer le grand livre ?", "text").unwrap();
        assert!(r.degraded);
        assert!(!r.assistant_message.content.contains(LOCAL_WELCOME_MARKER));
        assert!(r.assistant_message.content.contains("grand livre"));
    }

    #[test]
    fn anthropic_body_drops_temperature_for_sonnet_5_5() {
        // Sonnet 5.5+ : sampling (`temperature`) → HTTP 400 invalid_request_error.
        let settings = BrainSettings {
            api_base: DEFAULT_API_BASE.into(),
            api_model: DEFAULT_MODEL.into(),
            has_api_key: true,
            tts_enabled: false,
        };
        let body = anthropic_messages_body(&settings, "ctx", &[], "bonjour", false);
        assert!(body.get("temperature").is_none());
        assert!(body.get("top_p").is_none());
        assert!(body.get("top_k").is_none());
        assert_eq!(body["output_config"]["effort"], ANTHROPIC_CHAT_EFFORT);
        assert_eq!(body["model"], DEFAULT_MODEL);
        // Clé API : system = string Hector (pas d’identité Claude Code).
        assert!(body["system"].is_string());
        assert!(!body["system"]
            .as_str()
            .unwrap()
            .starts_with(CLAUDE_CODE_OAUTH_SYSTEM_IDENTITY));
    }

    #[test]
    fn oauth_system_uses_claude_code_identity_first_block() {
        // Après #156, import OAuth Windows réussit ; sans 1er bloc identité → 400.
        let settings = BrainSettings {
            api_base: DEFAULT_API_BASE.into(),
            api_model: DEFAULT_MODEL.into(),
            has_api_key: true,
            tts_enabled: false,
        };
        let body = anthropic_messages_body(&settings, "résumé", &[], "salut", true);
        let sys = body["system"].as_array().expect("system array OAuth");
        assert_eq!(sys.len(), 2);
        assert_eq!(sys[0]["type"], "text");
        assert_eq!(sys[0]["text"], CLAUDE_CODE_OAUTH_SYSTEM_IDENTITY);
        assert_eq!(sys[1]["type"], "text");
        let hector = sys[1]["text"].as_str().unwrap();
        assert!(hector.contains("Hector"));
        assert!(hector.contains("résumé"));
        assert!(!hector.starts_with(CLAUDE_CODE_OAUTH_SYSTEM_IDENTITY));
    }

    #[test]
    fn anthropic_messages_skips_empty_content() {
        let history = vec![
            ("user".into(), "  ".into()),
            ("assistant".into(), "ok".into()),
            ("user".into(), "TVA ?".into()),
        ];
        let msgs = anthropic_messages(&history, "suite");
        assert_eq!(msgs[0]["role"], "user");
        assert_eq!(msgs[0]["content"], "(début de conversation)");
        assert_eq!(msgs[1]["role"], "assistant");
        assert!(msgs[2]["content"].as_str().unwrap().contains("TVA"));
        assert!(msgs[2]["content"].as_str().unwrap().contains("suite"));
    }

    #[test]
    fn anthropic_messages_merges_consecutive_users() {
        let history = vec![
            ("user".into(), "Bonjour".into()),
            ("assistant".into(), "Salut".into()),
            ("user".into(), "TVA ?".into()),
        ];
        let msgs = anthropic_messages(&history, "et la CA3 ?");
        // Dernier user de l’historique fusionné avec le message courant.
        assert_eq!(msgs.len(), 3);
        assert_eq!(msgs[0]["role"], "user");
        assert_eq!(msgs[2]["role"], "user");
        assert!(msgs[2]["content"].as_str().unwrap().contains("TVA"));
        assert!(msgs[2]["content"].as_str().unwrap().contains("CA3"));
    }

    #[test]
    fn chat_degraded_without_key() {
        let (_dir, conn) = open_test();
        migrate_brain(&conn).unwrap();
        let r = send_brain_message(&conn, "Quelles propositions à traiter ?", "text").unwrap();
        assert!(r.degraded);
        assert_eq!(r.user_message.role, "user");
        assert_eq!(r.assistant_message.role, "assistant");
        assert!(r.assistant_message.content.contains("proposition"));
        let msgs = list_brain_messages(&conn, None).unwrap();
        assert_eq!(msgs.len(), 2);
    }

    #[test]
    fn context_summary_has_org() {
        let (_dir, conn) = open_test();
        migrate_brain(&conn).unwrap();
        let ctx = build_workspace_context(&conn).unwrap();
        assert!(ctx.summary.contains("Brain SAS"));
        assert!(ctx.summary.contains("123456782"));
        assert!(ctx.summary.contains("Factures clients"));
        assert!(ctx.summary.contains("VTE"));
        assert!(ctx.summary.contains("ACH") || ctx.summary.contains("Imports en revue"));
    }

    #[test]
    fn degraded_distinguishes_client_vs_supplier_invoice() {
        let (_dir, conn) = open_test();
        migrate_brain(&conn).unwrap();
        let client = send_brain_message(&conn, "Que faire de ma facture client ?", "text").unwrap();
        assert!(client.assistant_message.content.contains("VTE"));
        assert!(!client.assistant_message.content.contains("ACH (achats)"));
        let supplier =
            send_brain_message(&conn, "J’ai une facture fournisseur à comptabiliser", "text")
                .unwrap();
        assert!(supplier.assistant_message.content.contains("ACH"));
        assert!(
            supplier.assistant_message.content.contains("fournisseur")
                || supplier.assistant_message.content.contains("Import")
        );
    }

    #[test]
    fn extract_actions_block() {
        let raw = "Voici mon conseil.\n\n```brain-actions\n{\"createAdvice\":[{\"title\":\"Préparer CA3\",\"rationale\":\"Échéance proche\",\"domain\":\"deadline\",\"navTarget\":\"tva\"}],\"uiActions\":[{\"type\":\"navigate\",\"nav\":\"tva\"}]}\n```\n";
        let (clean, actions) = extract_brain_actions(raw);
        assert!(clean.contains("Voici mon conseil"));
        assert!(!clean.contains("brain-actions"));
        let a = actions.unwrap();
        assert!(a.get("createAdvice").is_some());
        assert!(a.get("uiActions").is_some());
    }

    #[test]
    fn degraded_open_import_emits_navigate() {
        let (_dir, conn) = open_test();
        migrate_brain(&conn).unwrap();
        let r = send_brain_message(&conn, "Ouvre Import docs s’il te plaît", "text").unwrap();
        assert!(r.degraded);
        assert!(r
            .ui_actions
            .iter()
            .any(|a| a.action_type == "navigate" && a.nav.as_deref() == Some("import-docs")));
        assert!(r.assistant_message.content.to_lowercase().contains("import"));
    }

    #[test]
    fn degraded_follow_up_uses_history_topic() {
        let (_dir, conn) = open_test();
        migrate_brain(&conn).unwrap();
        let _ = send_brain_message(&conn, "Parle-moi de la TVA", "text").unwrap();
        let r = send_brain_message(&conn, "et après ?", "text").unwrap();
        assert!(r.degraded);
        let lower = r.assistant_message.content.to_lowercase();
        assert!(lower.contains("tva") || lower.contains("ca3") || lower.contains("échéance") || lower.contains("echeance") || lower.contains("enchaîner") || lower.contains("enchainer"));
    }

    #[test]
    fn reject_insecure_base_url() {
        let (_dir, conn) = open_test();
        let err = set_brain_settings(
            &conn,
            &BrainSettingsInput {
                api_base: Some("http://evil.example/v1".into()),
                api_model: None,
                api_key: None,
                tts_enabled: None,
            },
        )
        .unwrap_err();
        assert!(err.to_string().contains("HTTPS"));
    }
}
