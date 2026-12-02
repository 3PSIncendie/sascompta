//! Hector (ex-cerveau comptable privé) — chat écrit/vocal, contexte workspace
//! minimal, LLM OpenAI-compatible optionnel. Jamais de post ledger / paiement /
//! envoi sans HITL (propositions Phase A uniquement).

use super::{billing, proposals, DbResult};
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
const DEFAULT_API_BASE: &str = "https://api.openai.com/v1";
const DEFAULT_MODEL: &str = "gpt-4o-mini";
const KEY_CONTEXT: &[u8] = b"sascompta-brain-v1";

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

pub fn get_brain_settings(conn: &Connection) -> DbResult<BrainSettings> {
    let api_base = meta_get(conn, META_API_BASE)?
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_API_BASE.into());
    let api_model = meta_get(conn, META_API_MODEL)?
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_MODEL.into());
    let has_api_key = meta_get(conn, META_API_KEY_ENC)?
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    let tts_enabled = meta_get(conn, META_TTS)?
        .map(|s| s == "1" || s.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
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
    let base = input
        .api_base
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_API_BASE);
    if !(base.starts_with("https://") || base.starts_with("http://127.0.0.1")
        || base.starts_with("http://localhost"))
    {
        return Err(
            "URL de base : HTTPS requis (ou localhost pour un serveur local)"
                .into(),
        );
    }
    meta_set(conn, META_API_BASE, base.trim_end_matches('/'))?;

    let model = input
        .api_model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_MODEL);
    meta_set(conn, META_API_MODEL, model)?;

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
    let fy = conn.query_row(
        "SELECT label, start_date, end_date, status FROM fiscal_year
         ORDER BY start_date DESC, id DESC LIMIT 1",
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

const SYSTEM_PROMPT: &str = r#"Tu es Hector, le comptable privé local de SasCompta (SAS française, PCG).
Tu parles français métier, clair et concret.
Tu t'appuies UNIQUEMENT sur le CONTEXTE fourni (résumé déterministe). Tu n'inventes JAMAIS de soldes, de montants absents du contexte, ni d'écritures.
Tu proposes et expliques. Tu ne postes JAMAIS une écriture, ne paies JAMAIS, n'envoies JAMAIS une déclaration ou une facture.
Pour toute action qui touche le ledger / un envoi : oriente vers l'inbox « À traiter » (propositions Phase A) — Accepter reste humain (HITL).
Sur une proposition Import (facture ACH/VTE, frais, relevé…) : Accepter = confirmer et poster l'écriture — ce n'est PAS un brouillon silencieux.
Sur une proposition « purge non-comptable » : Accepter = supprimer les imports bruit (PDF hors facture/ticket/relevé/frais) + exclusion anti-réimport — jamais de post ledger.
RÈGLE DURCIE — factures :
- Facture CLIENT = vente = journal VTE (écran Factures / Commercial, ou import typé customer_invoice).
- Facture FOURNISSEUR = achat = journal ACH (Import docs, supplier_invoice).
- Ne mélange JAMAIS les deux dans un conseil, une action ou un libellé. Si l'utilisateur dit « facture » sans préciser, demande client (VTE) ou fournisseur (ACH).
Élément comptable = facture (ACH/VTE), ticket, relevé, frais/reçu. Devis/commande = commercial (pas purgés comme bruit).
Si le contexte est insuffisant, dis-le et indique l'écran (Accueil, Hector, Import docs, Factures, TVA, Ma SAS…).
À la fin de ta réponse, si tu veux créer une proposition de conseil (sans mutation ledger), ajoute un bloc JSON unique :

```brain-actions
{"createAdvice":[{"title":"…","rationale":"…","domain":"billing|deadline|integrity|import|hr|advice","navTarget":"accueil|factures|import-docs|tva|…","confidence":"medium"}]}
```

Sinon omets le bloc. Domaine advice = pure orientation. Pour un conseil import fournisseur, navTarget=import-docs ; pour une facture client VTE, navTarget=factures."#;

fn degraded_reply(
    conn: &Connection,
    user: &str,
    ctx: &BrainWorkspaceContext,
) -> (String, Vec<Proposal>) {
    let q = user.to_lowercase();
    let mut text = String::new();
    let mut proposals_created: Vec<Proposal> = Vec::new();

    if q.contains("solde") || q.contains("trésorerie") || q.contains("bilan") {
        text.push_str(
            "Je n’ai pas de soldes inventés à vous donner en mode local sans clé API. ",
        );
        text.push_str(
            "Ouvrez Accueil pour les indicateurs de l’exercice, ou États annuels pour le bilan / CR. ",
        );
        if !ctx.health.ok {
            text.push_str(&format!(
                "Attention : un écart de bilan de {} est signalé — à traiter avant toute clôture. ",
                euros(ctx.health.bilan_ecart_cents)
            ));
        }
    } else if q.contains("tva") || q.contains("ca3") {
        text.push_str(
            "Pour la TVA : écran TVA & tiers (brouillon CA3) et Accueil si une proposition « préparer CA3 » est ouverte. ",
        );
        text.push_str(
            "Je ne déclare rien à votre place — validation des montants et envoi restent humains. ",
        );
    } else if q.contains("fournisseur")
        || q.contains("achat")
        || q.contains("journal ach")
        || (q.contains("facture") && q.contains("reçu"))
    {
        text.push_str(
            "Facture fournisseur = journal ACH (achats). Passez par Import docs pour la pièce PDF, puis Accepter dans l’inbox Accueil poste l’écriture ACH (HITL) — ce n’est pas une facture client VTE. ",
        );
    } else if q.contains("vente")
        || q.contains("vte")
        || q.contains("client")
            && (q.contains("facture") || q.contains("encaiss") || q.contains("relance"))
        || (q.contains("facture") && q.contains("client"))
    {
        text.push_str(
            "Facture client = journal VTE (ventes). Écran Factures / Encaisser ; les posts VTE et relances passent par l’inbox Accueil (HITL). Ne pas traiter comme un achat ACH. ",
        );
    } else if q.contains("facture") || q.contains("devis") || q.contains("relance") {
        text.push_str(
            "Précisez le sens : facture CLIENT (VTE, écran Factures) ou facture FOURNISSEUR (ACH, Import docs). Les deux ne se mélangent jamais. Devis / relances = côté commercial client. ",
        );
    } else if q.contains("recontrôl")
        || q.contains("recontrol")
        || q.contains("purge")
        || q.contains("non comptable")
        || q.contains("non-comptable")
        || (q.contains("nettoyer") && q.contains("import"))
    {
        match proposals::hector_recheck_imports(conn) {
            Ok(inbox) => {
                let purge = inbox
                    .proposals
                    .iter()
                    .find(|p| p.proposal_type == "purge_non_comptable");
                if let Some(p) = purge {
                    text.push_str(&format!(
                        "Recontrôle Hector terminé : {} — confirmez « Purger non-comptable » dans l’inbox Accueil (HITL). Cela supprime le bruit + exclusion anti-réimport, sans toucher au ledger ni aux pièces validées. ",
                        p.title
                    ));
                    proposals_created.push(p.clone());
                } else {
                    text.push_str(
                        "Recontrôle Hector : aucun import non comptable en revue. Les éléments comptables (facture ACH/VTE, ticket, relevé, frais) et les devis/commandes restent. ",
                    );
                }
            }
            Err(e) => {
                text.push_str(&format!(
                    "Impossible de recontrôler les imports pour le moment ({e}). Réessayez depuis Hector → Recontrôler les imports. "
                ));
            }
        }
    } else if q.contains("import") || q.contains("pièce") || q.contains("ocr") {
        text.push_str(
            "Import docs : chaque pièce est typée (fournisseur ACH, client VTE, frais, relevé…). Le dossier surveillé / compagnon n’enfile que les types reconnus à confiance suffisante ; une pièce filtrée ou purgée par Hector n’est pas réimportée. Accepter = poster l’écriture (HITL), jamais sans votre OK. Bouton Hector « Recontrôler les imports » pour proposer une purge non-comptable. ",
        );
    } else if q.contains("paie") || q.contains("salaire") || q.contains("dsn") {
        text.push_str(
            "RH → Paie pour les bulletins ; les OD paie apparaissent comme propositions. DSN = export orienté, dépôt toujours humain. ",
        );
    } else if q.contains("clôtur") || q.contains("clotur") || q.contains("fec") {
        text.push_str(
            "Clôture & FEC : checklist + export brouillon. Le verrouillage d’exercice reste une décision humaine. ",
        );
    } else if q.contains("propos") || q.contains("inbox") || q.contains("à traiter") {
        text.push_str(&format!(
            "Il y a actuellement {} proposition(s) ouverte(s) pour {}. Traitez-les depuis Accueil (Accepter / Modifier / Reporter / Ignorer). ",
            ctx.open_proposal_count, ctx.organization_name
        ));
    } else {
        text.push_str(&format!(
            "Mode local (sans clé API) — je m’appuie sur le résumé de {org} / exercice {fy}, autonomie {auto}. ",
            org = ctx.organization_name,
            fy = ctx.fiscal_year_label,
            auto = ctx.autonomy_level
        ));
        text.push_str(&format!(
            "{} proposition(s) ouverte(s). ",
            ctx.open_proposal_count
        ));
        text.push_str(
            "Posez une question concrète (TVA, facture, import, clôture…) ou configurez un fournisseur OpenAI-compatible dans Ma SAS → Hector pour des réponses plus fines. ",
        );
        text.push_str(
            "Je n’écris jamais au ledger sans votre OK via les propositions.",
        );
    }

    if ctx.open_proposal_count > 0
        && !q.contains("propos")
        && !text.contains("proposition")
    {
        text.push_str(&format!(
            "\n\nRappel : {} élément(s) dans l’inbox Accueil à traiter.",
            ctx.open_proposal_count
        ));
    }

    (text, proposals_created)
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
) -> DbResult<Vec<Proposal>> {
    let mut created = Vec::new();
    let Some(arr) = actions.get("createAdvice").and_then(|v| v.as_array()) else {
        return Ok(created);
    };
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
        let key = format!(
            "brain:advice:{}:{}",
            today_ymd(),
            idx
        );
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
    Ok(created)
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
        "content": format!("{SYSTEM_PROMPT}\n\n--- CONTEXTE WORKSPACE ---\n{ctx_summary}")
    }));
    for (role, content) in history.iter().take(16) {
        messages.push(json!({ "role": role, "content": content }));
    }
    messages.push(json!({ "role": "user", "content": user }));

    let body = json!({
        "model": settings.api_model,
        "messages": messages,
        "temperature": 0.3,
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

    let (reply_text, mut created, degraded, error) = if settings.has_api_key {
        match meta_get(conn, META_API_KEY_ENC)? {
            Some(enc) => match decrypt_secret(conn, &enc) {
                Ok(key) => {
                    let history_rows = list_brain_messages(conn, Some(24))?;
                    let history: Vec<(String, String)> = history_rows
                        .iter()
                        .filter(|m| m.id != user_msg.id)
                        .filter(|m| m.role == "user" || m.role == "assistant")
                        .map(|m| (m.role.clone(), m.content.clone()))
                        .collect();
                    match call_openai_compatible(
                        &settings,
                        &key,
                        &ctx.summary,
                        &history,
                        text,
                    ) {
                        Ok(raw) => {
                            let (clean, actions) = extract_brain_actions(&raw);
                            let created = if let Some(a) = actions.as_ref() {
                                apply_brain_actions(conn, a).unwrap_or_default()
                            } else {
                                Vec::new()
                            };
                            (clean, created, false, None)
                        }
                        Err(e) => {
                            let (fallback, _) = degraded_reply(conn, text, &ctx);
                            (
                                format!(
                                    "{fallback}\n\n(Le fournisseur LLM a échoué : {e})"
                                ),
                                Vec::new(),
                                true,
                                Some(e),
                            )
                        }
                    }
                }
                Err(e) => {
                    let (fallback, _) = degraded_reply(conn, text, &ctx);
                    (
                        format!("{fallback}\n\n(Clé API illisible : {e})"),
                        Vec::new(),
                        true,
                        Some(e.to_string()),
                    )
                }
            },
            None => {
                let (t, c) = degraded_reply(conn, text, &ctx);
                (t, c, true, None)
            }
        }
    } else {
        let (t, c) = degraded_reply(conn, text, &ctx);
        (t, c, true, None)
    };

    let meta = json!({
        "degraded": degraded,
        "createdProposalIds": created.iter().map(|p| p.id).collect::<Vec<_>>(),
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
                api_base: Some("https://api.openai.com/v1".into()),
                api_model: Some("gpt-4o-mini".into()),
                api_key: Some("sk-test-secret".into()),
                tts_enabled: Some(true),
            },
        )
        .unwrap();
        assert!(s2.has_api_key);
        assert!(s2.tts_enabled);

        let enc = meta_get(&conn, META_API_KEY_ENC).unwrap().unwrap();
        assert!(!enc.contains("sk-test"));
        let plain = decrypt_secret(&conn, &enc).unwrap();
        assert_eq!(plain, "sk-test-secret");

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
        let raw = "Voici mon conseil.\n\n```brain-actions\n{\"createAdvice\":[{\"title\":\"Préparer CA3\",\"rationale\":\"Échéance proche\",\"domain\":\"deadline\",\"navTarget\":\"tva\"}]}\n```\n";
        let (clean, actions) = extract_brain_actions(raw);
        assert!(clean.contains("Voici mon conseil"));
        assert!(!clean.contains("brain-actions"));
        assert!(actions.unwrap().get("createAdvice").is_some());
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
