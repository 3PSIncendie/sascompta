use crate::db::{self, AppState, DbError};
use crate::models::*;
use crate::registry;
use std::path::PathBuf;
use tauri::{AppHandle, State};

fn map_err(e: DbError) -> String {
    e.to_string()
}

fn map_reg(e: registry::RegistryError) -> String {
    e.to_string()
}

fn register_opened(app: &AppHandle, info: &WorkspaceInfo) -> Result<(), String> {
    registry::upsert_known(
        app,
        &info.path,
        &info.organization.name,
        &info.organization.siren,
    )
    .map(|_| ())
    .map_err(map_reg)
}

#[tauri::command]
pub fn list_known_workspaces(app: AppHandle) -> Result<Vec<KnownWorkspace>, String> {
    registry::list_known(&app).map_err(map_reg)
}

#[tauri::command]
pub fn forget_known_workspace(app: AppHandle, path: String) -> Result<(), String> {
    registry::forget_known(&app, &path).map_err(map_reg)
}

#[tauri::command]
pub fn create_workspace(
    app: AppHandle,
    state: State<'_, AppState>,
    mut input: CreateWorkspaceInput,
) -> Result<WorkspaceInfo, String> {
    let needs_default = input
        .path
        .as_ref()
        .map(|p| p.trim().is_empty())
        .unwrap_or(true);
    if needs_default {
        let dir = registry::workspaces_dir(&app).map_err(map_reg)?;
        let path = registry::default_file_path(&dir, &input.org_name, &input.siren);
        input.path = Some(path.display().to_string());
    }
    let info = db::create_workspace(&input).map_err(map_err)?;
    let conn = db::open_connection(std::path::Path::new(&info.path)).map_err(map_err)?;
    *state.conn.lock().map_err(|e| e.to_string())? = Some(conn);
    *state.path.lock().map_err(|e| e.to_string())? = Some(PathBuf::from(&info.path));
    register_opened(&app, &info)?;
    Ok(info)
}

#[tauri::command]
pub fn open_workspace(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
    password: String,
) -> Result<WorkspaceInfo, String> {
    let (conn, info) = db::open_workspace(&path, &password).map_err(map_err)?;
    *state.conn.lock().map_err(|e| e.to_string())? = Some(conn);
    *state.path.lock().map_err(|e| e.to_string())? = Some(PathBuf::from(&path));
    register_opened(&app, &info)?;
    Ok(info)
}

#[tauri::command]
pub fn create_demo_workspace(
    app: AppHandle,
    state: State<'_, AppState>,
    path: Option<String>,
) -> Result<WorkspaceInfo, String> {
    let p = match path.as_ref().map(|s| s.trim()).filter(|s| !s.is_empty()) {
        Some(raw) => PathBuf::from(raw),
        None => {
            let dir = registry::workspaces_dir(&app).map_err(map_reg)?;
            dir.join("demo.sascompta")
        }
    };
    let _info = db::create_demo_workspace(&p).map_err(map_err)?;
    let path_str = p.display().to_string();
    let (conn, info) = db::open_workspace(&path_str, db::DEMO_PASSWORD).map_err(map_err)?;
    *state.conn.lock().map_err(|e| e.to_string())? = Some(conn);
    *state.path.lock().map_err(|e| e.to_string())? = Some(p);
    register_opened(&app, &info)?;
    Ok(info)
}

#[tauri::command]
pub fn get_workspace_info(state: State<'_, AppState>) -> Result<WorkspaceInfo, String> {
    let path_guard = state.path.lock().map_err(|e| e.to_string())?;
    let path = path_guard.as_ref().ok_or("Aucun workspace ouvert")?;
    db::with_conn(&state, |conn| db::load_workspace_info(conn, path)).map_err(map_err)
}

#[tauri::command]
pub fn update_organization(
    state: State<'_, AppState>,
    input: UpdateOrganizationInput,
) -> Result<WorkspaceInfo, String> {
    let path_guard = state.path.lock().map_err(|e| e.to_string())?;
    let path = path_guard.as_ref().ok_or("Aucun workspace ouvert")?.clone();
    drop(path_guard);
    db::with_conn(&state, |conn| db::update_organization(conn, &path, &input)).map_err(map_err)
}

#[tauri::command]
pub fn set_invoice_billing_notes(
    state: State<'_, AppState>,
    notes: Option<String>,
) -> Result<Organization, String> {
    db::with_conn(&state, |conn| db::set_invoice_billing_notes(conn, notes)).map_err(map_err)
}

#[tauri::command]
pub fn close_workspace(
    state: State<'_, AppState>,
    hub: State<'_, crate::companion::CompanionHub>,
    folder_hub: State<'_, crate::folder_watch::FolderWatchHub>,
) -> Result<(), String> {
    let _ = hub.stop();
    let _ = folder_hub.stop();
    *state.conn.lock().map_err(|e| e.to_string())? = None;
    *state.path.lock().map_err(|e| e.to_string())? = None;
    Ok(())
}

#[tauri::command]
pub fn list_accounts(state: State<'_, AppState>) -> Result<Vec<Account>, String> {
    db::with_conn(&state, db::chart::list_accounts).map_err(map_err)
}

#[tauri::command]
pub fn create_account(
    state: State<'_, AppState>,
    number: String,
    label: String,
    account_type: String,
) -> Result<Account, String> {
    // JS may send accountType (camelCase) — accept via serde alias by wrapping if needed.
    db::with_conn(&state, |c| db::chart::create_account(c, &number, &label, &account_type))
        .map_err(map_err)
}

#[tauri::command]
pub fn update_account(
    state: State<'_, AppState>,
    id: i64,
    label: String,
    active: bool,
) -> Result<(), String> {
    db::with_conn(&state, |c| db::chart::update_account(c, id, &label, active)).map_err(map_err)
}

#[tauri::command]
pub fn delete_account(state: State<'_, AppState>, id: i64) -> Result<(), String> {
    db::with_conn(&state, |c| db::chart::delete_account(c, id)).map_err(map_err)
}

#[tauri::command]
pub fn list_journals(state: State<'_, AppState>) -> Result<Vec<Journal>, String> {
    db::with_conn(&state, db::chart::list_journals).map_err(map_err)
}

#[tauri::command]
pub fn list_entries(state: State<'_, AppState>) -> Result<Vec<Entry>, String> {
    db::with_conn(&state, db::ledger::list_entries).map_err(map_err)
}

#[tauri::command]
pub fn get_entry(state: State<'_, AppState>, id: i64) -> Result<Entry, String> {
    db::with_conn(&state, |c| db::ledger::get_entry(c, id)).map_err(map_err)
}

#[tauri::command]
pub fn create_entry(state: State<'_, AppState>, input: CreateEntryInput) -> Result<Entry, String> {
    db::with_conn(&state, |c| db::ledger::create_draft(c, &input)).map_err(map_err)
}

#[tauri::command]
pub fn update_entry(
    state: State<'_, AppState>,
    id: i64,
    input: CreateEntryInput,
) -> Result<Entry, String> {
    db::with_conn(&state, |c| db::ledger::update_draft(c, id, &input)).map_err(map_err)
}

#[tauri::command]
pub fn delete_entry(state: State<'_, AppState>, id: i64) -> Result<(), String> {
    db::with_conn(&state, |c| db::ledger::delete_draft(c, id)).map_err(map_err)
}

#[tauri::command]
pub fn post_entry(state: State<'_, AppState>, id: i64) -> Result<Entry, String> {
    db::with_conn(&state, |c| db::ledger::post_entry(c, id)).map_err(map_err)
}

#[tauri::command]
pub fn reverse_entry(state: State<'_, AppState>, id: i64) -> Result<Entry, String> {
    db::with_conn(&state, |c| db::ledger::reverse_entry(c, id)).map_err(map_err)
}

#[tauri::command]
pub fn add_attachment(
    state: State<'_, AppState>,
    entry_id: i64,
    file_name: String,
    file_path: String,
    mime_type: Option<String>,
) -> Result<Attachment, String> {
    db::with_conn(&state, |c| {
        db::ledger::add_attachment(c, entry_id, &file_name, &file_path, mime_type)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn ledger_movements(
    state: State<'_, AppState>,
    filter: LedgerFilter,
) -> Result<Vec<LedgerMovement>, String> {
    db::with_conn(&state, |c| db::reporting::ledger_movements(c, &filter)).map_err(map_err)
}

#[tauri::command]
pub fn balance_report(
    state: State<'_, AppState>,
    filter: LedgerFilter,
) -> Result<BalanceReport, String> {
    db::with_conn(&state, |c| db::reporting::balance_report(c, &filter)).map_err(map_err)
}

#[tauri::command]
pub fn export_balance_csv(
    state: State<'_, AppState>,
    filter: LedgerFilter,
    path: String,
) -> Result<(), String> {
    db::with_conn(&state, |c| {
        let report = db::reporting::balance_report(c, &filter)?;
        let csv = db::reporting::export_balance_csv(&report);
        db::reporting::write_text_file(std::path::Path::new(&path), &csv)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn export_ledger_csv(
    state: State<'_, AppState>,
    filter: LedgerFilter,
    path: String,
) -> Result<(), String> {
    db::with_conn(&state, |c| {
        let mov = db::reporting::ledger_movements(c, &filter)?;
        let csv = db::reporting::export_ledger_csv(&mov);
        db::reporting::write_text_file(std::path::Path::new(&path), &csv)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn export_ledger_pdf(
    state: State<'_, AppState>,
    filter: LedgerFilter,
    path: String,
    title: String,
) -> Result<(), String> {
    db::with_conn(&state, |c| {
        let mov = db::reporting::ledger_movements(c, &filter)?;
        db::reporting::export_ledger_pdf(std::path::Path::new(&path), &title, &mov)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn export_balance_pdf(
    state: State<'_, AppState>,
    filter: LedgerFilter,
    path: String,
    title: String,
) -> Result<(), String> {
    db::with_conn(&state, |c| {
        let report = db::reporting::balance_report(c, &filter)?;
        db::reporting::export_balance_pdf(std::path::Path::new(&path), &title, &report)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn list_vat_codes(state: State<'_, AppState>) -> Result<Vec<VatCode>, String> {
    db::with_conn(&state, db::tax::list_vat_codes).map_err(map_err)
}

#[tauri::command]
pub fn list_third_parties(state: State<'_, AppState>) -> Result<Vec<ThirdParty>, String> {
    db::with_conn(&state, db::tax::list_third_parties).map_err(map_err)
}

#[tauri::command]
pub fn create_third_party(
    state: State<'_, AppState>,
    input: CreateThirdPartyInput,
) -> Result<ThirdParty, String> {
    db::with_conn(&state, |c| db::tax::create_third_party(c, &input)).map_err(map_err)
}

#[tauri::command]
pub fn update_third_party(
    state: State<'_, AppState>,
    id: i64,
    input: UpdateThirdPartyInput,
) -> Result<ThirdParty, String> {
    db::with_conn(&state, |c| db::tax::update_third_party(c, id, &input)).map_err(map_err)
}

#[tauri::command]
pub fn vat_report(
    state: State<'_, AppState>,
    from_date: String,
    to_date: String,
) -> Result<VatReport, String> {
    db::with_conn(&state, |c| db::tax::vat_report(c, &from_date, &to_date)).map_err(map_err)
}

#[tauri::command]
pub fn auxiliary_balance(
    state: State<'_, AppState>,
    from_date: Option<String>,
    to_date: Option<String>,
) -> Result<AuxBalanceReport, String> {
    db::with_conn(&state, |c| {
        db::tax::auxiliary_balance(c, from_date.as_deref(), to_date.as_deref())
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn export_vat_csv(
    state: State<'_, AppState>,
    from_date: String,
    to_date: String,
    path: String,
) -> Result<(), String> {
    db::with_conn(&state, |c| {
        let report = db::tax::vat_report(c, &from_date, &to_date)?;
        let csv = db::tax::export_vat_csv(&report);
        db::reporting::write_text_file(std::path::Path::new(&path), &csv)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn export_aux_csv(
    state: State<'_, AppState>,
    from_date: Option<String>,
    to_date: Option<String>,
    path: String,
) -> Result<(), String> {
    db::with_conn(&state, |c| {
        let report = db::tax::auxiliary_balance(c, from_date.as_deref(), to_date.as_deref())?;
        let csv = db::tax::export_aux_csv(&report);
        db::reporting::write_text_file(std::path::Path::new(&path), &csv)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn list_fixed_assets(state: State<'_, AppState>) -> Result<Vec<FixedAsset>, String> {
    db::with_conn(&state, db::assets::list_assets).map_err(map_err)
}

#[tauri::command]
pub fn create_fixed_asset(
    state: State<'_, AppState>,
    input: CreateFixedAssetInput,
) -> Result<FixedAsset, String> {
    db::with_conn(&state, |c| db::assets::create_asset(c, &input)).map_err(map_err)
}

#[tauri::command]
pub fn update_fixed_asset(
    state: State<'_, AppState>,
    id: i64,
    label: String,
    active: bool,
    notes: Option<String>,
) -> Result<FixedAsset, String> {
    db::with_conn(&state, |c| db::assets::update_asset(c, id, &label, active, notes))
        .map_err(map_err)
}

#[tauri::command]
pub fn asset_schedule(
    state: State<'_, AppState>,
    asset_id: i64,
) -> Result<Vec<DepreciationScheduleRow>, String> {
    db::with_conn(&state, |c| db::assets::asset_schedule(c, asset_id)).map_err(map_err)
}

#[tauri::command]
pub fn list_depreciation_runs(
    state: State<'_, AppState>,
    asset_id: Option<i64>,
) -> Result<Vec<DepreciationRun>, String> {
    db::with_conn(&state, |c| db::assets::list_depreciation_runs(c, asset_id)).map_err(map_err)
}

#[tauri::command]
pub fn generate_depreciation(
    state: State<'_, AppState>,
    period_label: String,
    period_start: String,
    period_end: String,
) -> Result<GenerateDepreciationResult, String> {
    db::with_conn(&state, |c| {
        db::assets::generate_period_depreciation(c, &period_label, &period_start, &period_end)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn export_assets_csv(state: State<'_, AppState>, path: String) -> Result<(), String> {
    db::with_conn(&state, |c| {
        let assets = db::assets::list_assets(c)?;
        let mut out = String::from(
            "Code;Libellé;Compte;Base;Résidu;Durée;Dotation annuelle;Mise en service\n",
        );
        for a in assets {
            out.push_str(&format!(
                "{};{};{};{};{};{};{};{}\n",
                a.code,
                a.label.replace(';', ","),
                a.account_number,
                format_cents_csv(a.base_cents),
                format_cents_csv(a.residual_cents),
                a.useful_life_years,
                format_cents_csv(a.annual_dotation_cents),
                a.service_date,
            ));
        }
        db::reporting::write_text_file(std::path::Path::new(&path), &out)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn export_schedule_csv(
    state: State<'_, AppState>,
    asset_id: i64,
    path: String,
) -> Result<(), String> {
    db::with_conn(&state, |c| {
        let rows = db::assets::asset_schedule(c, asset_id)?;
        let mut out =
            String::from("Année;Période;Dotation;Cumul;VNC\n");
        for r in rows {
            out.push_str(&format!(
                "{};{};{};{};{}\n",
                r.year_index,
                r.period_label,
                format_cents_csv(r.amount_cents),
                format_cents_csv(r.cumulative_cents),
                format_cents_csv(r.net_book_value_cents),
            ));
        }
        db::reporting::write_text_file(std::path::Path::new(&path), &out)
    })
    .map_err(map_err)
}

fn format_cents_csv(cents: i64) -> String {
    let neg = cents < 0;
    let v = cents.abs();
    let s = format!("{},{:02}", v / 100, v % 100);
    if neg {
        format!("-{s}")
    } else {
        s
    }
}

#[tauri::command]
pub fn closing_checklist(state: State<'_, AppState>) -> Result<ClosingChecklist, String> {
    db::with_conn(&state, db::closing::closing_checklist).map_err(map_err)
}

#[tauri::command]
pub fn close_fiscal_year(state: State<'_, AppState>) -> Result<CloseYearResult, String> {
    db::with_conn(&state, db::closing::close_fiscal_year).map_err(map_err)
}

#[tauri::command]
pub fn reopen_fiscal_year(
    state: State<'_, AppState>,
    fiscal_year_id: i64,
) -> Result<FiscalYear, String> {
    db::with_conn(&state, |c| db::closing::reopen_fiscal_year(c, fiscal_year_id)).map_err(map_err)
}

/// Crée / rouvre les exercices civils 2024→2027 pour rattrapage d’imports.
#[tauri::command]
pub fn ensure_catchup_fiscal_years(
    state: State<'_, AppState>,
) -> Result<Vec<FiscalYear>, String> {
    db::with_conn(&state, db::closing::ensure_catchup_fiscal_years_open).map_err(map_err)
}

#[tauri::command]
pub fn list_fiscal_years(state: State<'_, AppState>) -> Result<Vec<FiscalYear>, String> {
    db::with_conn(&state, |c| {
        let mut stmt = c.prepare(
            "SELECT id, label, start_date, end_date, status FROM fiscal_year ORDER BY id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(FiscalYear {
                id: r.get(0)?,
                label: r.get(1)?,
                start_date: r.get(2)?,
                end_date: r.get(3)?,
                status: r.get(4)?,
            })
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn export_fec_draft(
    state: State<'_, AppState>,
    filter: LedgerFilter,
    path: String,
) -> Result<(), String> {
    db::with_conn(&state, |c| {
        db::closing::write_fec_file(c, &filter, std::path::Path::new(&path))
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn export_publication_zip(
    state: State<'_, AppState>,
    fiscal_year_id: i64,
    path: String,
) -> Result<PublicationPackMeta, String> {
    db::with_conn(&state, |c| {
        let fy = db::closing::fiscal_year_by_id(c, fiscal_year_id)?;
        db::closing::export_publication_zip(c, &fy, std::path::Path::new(&path))
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn last_closing_event(state: State<'_, AppState>) -> Result<Option<ClosingEventInfo>, String> {
    db::with_conn(&state, db::closing::last_closing_event).map_err(map_err)
}

/* ——— Commercial / devis ——— */

#[tauri::command]
pub fn list_quotes(state: State<'_, AppState>) -> Result<Vec<Quote>, String> {
    db::with_conn(&state, db::billing::list_quotes).map_err(map_err)
}

#[tauri::command]
pub fn get_quote(state: State<'_, AppState>, id: i64) -> Result<Quote, String> {
    db::with_conn(&state, |c| db::billing::get_quote(c, id)).map_err(map_err)
}

#[tauri::command]
pub fn create_quote(
    state: State<'_, AppState>,
    input: CreateQuoteInput,
) -> Result<Quote, String> {
    db::with_conn(&state, |c| db::billing::create_quote(c, &input)).map_err(map_err)
}

#[tauri::command]
pub fn update_quote(
    state: State<'_, AppState>,
    id: i64,
    input: CreateQuoteInput,
) -> Result<Quote, String> {
    db::with_conn(&state, |c| db::billing::update_quote(c, id, &input)).map_err(map_err)
}

#[tauri::command]
pub fn set_quote_status(
    state: State<'_, AppState>,
    id: i64,
    status: String,
) -> Result<Quote, String> {
    db::with_conn(&state, |c| db::billing::set_quote_status(c, id, &status)).map_err(map_err)
}

#[tauri::command]
pub fn delete_quote(state: State<'_, AppState>, id: i64) -> Result<(), String> {
    db::with_conn(&state, |c| db::billing::delete_quote(c, id)).map_err(map_err)
}

#[tauri::command]
pub fn export_quote_pdf(
    state: State<'_, AppState>,
    id: i64,
    path: String,
) -> Result<(), String> {
    db::with_conn(&state, |c| {
        db::billing::export_quote_pdf(c, id, std::path::Path::new(&path))
    })
    .map_err(map_err)
}

/* ——— Commercial / commandes ——— */

#[tauri::command]
pub fn list_customer_orders(state: State<'_, AppState>) -> Result<Vec<CustomerOrder>, String> {
    db::with_conn(&state, db::billing::list_customer_orders).map_err(map_err)
}

#[tauri::command]
pub fn get_customer_order(state: State<'_, AppState>, id: i64) -> Result<CustomerOrder, String> {
    db::with_conn(&state, |c| db::billing::get_customer_order(c, id)).map_err(map_err)
}

#[tauri::command]
pub fn create_customer_order(
    state: State<'_, AppState>,
    input: CreateCustomerOrderInput,
) -> Result<CustomerOrder, String> {
    db::with_conn(&state, |c| db::billing::create_customer_order(c, &input)).map_err(map_err)
}

#[tauri::command]
pub fn update_customer_order(
    state: State<'_, AppState>,
    id: i64,
    input: CreateCustomerOrderInput,
) -> Result<CustomerOrder, String> {
    db::with_conn(&state, |c| db::billing::update_customer_order(c, id, &input))
        .map_err(map_err)
}

#[tauri::command]
pub fn set_customer_order_status(
    state: State<'_, AppState>,
    id: i64,
    status: String,
) -> Result<CustomerOrder, String> {
    db::with_conn(&state, |c| {
        db::billing::set_customer_order_status(c, id, &status)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn delete_customer_order(state: State<'_, AppState>, id: i64) -> Result<(), String> {
    db::with_conn(&state, |c| db::billing::delete_customer_order(c, id)).map_err(map_err)
}

#[tauri::command]
pub fn export_customer_order_pdf(
    state: State<'_, AppState>,
    id: i64,
    path: String,
) -> Result<(), String> {
    db::with_conn(&state, |c| {
        db::billing::export_customer_order_pdf(c, id, std::path::Path::new(&path))
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn list_invoices(
    state: State<'_, AppState>,
    fiscal_year_id: Option<i64>,
) -> Result<Vec<Invoice>, String> {
    db::with_conn(&state, |c| match fiscal_year_id {
        Some(id) => db::billing::list_invoices_for_exercice(c, id),
        None => db::billing::list_invoices(c),
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn get_invoice(state: State<'_, AppState>, id: i64) -> Result<Invoice, String> {
    db::with_conn(&state, |c| db::billing::get_invoice(c, id)).map_err(map_err)
}

#[tauri::command]
pub fn create_invoice(
    state: State<'_, AppState>,
    input: CreateInvoiceInput,
) -> Result<Invoice, String> {
    db::with_conn(&state, |c| db::billing::create_invoice(c, &input)).map_err(map_err)
}

#[tauri::command]
pub fn update_invoice(
    state: State<'_, AppState>,
    id: i64,
    input: CreateInvoiceInput,
) -> Result<Invoice, String> {
    db::with_conn(&state, |c| db::billing::update_invoice(c, id, &input)).map_err(map_err)
}

#[tauri::command]
pub fn update_invoice_issue_date(
    state: State<'_, AppState>,
    id: i64,
    issue_date: String,
) -> Result<Invoice, String> {
    db::with_conn(&state, |c| {
        db::billing::update_invoice_issue_date(c, id, &issue_date)
    })
    .map_err(map_err)
}

/// Corrige une facture importée (y compris payée). Si VTE postée + montants/tiers/
/// classification changent, passer `confirmLedgerResync: true` après HITL UI.
#[tauri::command]
pub fn update_imported_invoice(
    state: State<'_, AppState>,
    id: i64,
    input: CreateInvoiceInput,
    confirm_ledger_resync: bool,
) -> Result<Invoice, String> {
    db::with_conn(&state, |c| {
        db::billing::update_imported_invoice(c, id, &input, confirm_ledger_resync)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn delete_invoice(state: State<'_, AppState>, id: i64) -> Result<(), String> {
    db::with_conn(&state, |c| db::billing::delete_invoice(c, id)).map_err(map_err)
}

#[tauri::command]
pub fn issue_invoice(state: State<'_, AppState>, id: i64) -> Result<Invoice, String> {
    db::with_conn(&state, |c| db::billing::issue_invoice(c, id)).map_err(map_err)
}

#[tauri::command]
pub fn unvalidate_invoice(state: State<'_, AppState>, id: i64) -> Result<Invoice, String> {
    db::with_conn(&state, |c| db::billing::unvalidate_invoice(c, id)).map_err(map_err)
}

#[tauri::command]
pub fn create_credit_note(
    state: State<'_, AppState>,
    invoice_id: i64,
) -> Result<Invoice, String> {
    db::with_conn(&state, |c| db::billing::create_credit_note(c, invoice_id)).map_err(map_err)
}

#[tauri::command]
pub fn create_deposit_invoice(
    state: State<'_, AppState>,
    parent_invoice_id: i64,
    amount_ht_cents: i64,
    vat_rate_bp: i32,
    vat_code: Option<String>,
) -> Result<Invoice, String> {
    db::with_conn(&state, |c| {
        db::billing::create_deposit_invoice(
            c,
            parent_invoice_id,
            amount_ht_cents,
            vat_rate_bp,
            vat_code,
        )
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn export_invoice_pdf(
    state: State<'_, AppState>,
    id: i64,
    path: String,
) -> Result<(), String> {
    db::with_conn(&state, |c| {
        db::billing::export_invoice_pdf(c, id, std::path::Path::new(&path))
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn convert_quote_to_invoice(
    state: State<'_, AppState>,
    quote_id: i64,
) -> Result<Invoice, String> {
    db::with_conn(&state, |c| db::billing::convert_quote_to_invoice(c, quote_id))
        .map_err(map_err)
}

#[tauri::command]
pub fn convert_order_to_invoice(
    state: State<'_, AppState>,
    order_id: i64,
) -> Result<Invoice, String> {
    db::with_conn(&state, |c| db::billing::convert_order_to_invoice(c, order_id))
        .map_err(map_err)
}

#[tauri::command]
pub fn build_invoice_entry_draft(
    state: State<'_, AppState>,
    invoice_id: i64,
) -> Result<Entry, String> {
    db::with_conn(&state, |c| db::billing::build_invoice_entry_draft(c, invoice_id))
        .map_err(map_err)
}

// —— RH ——————————————————————————————————————————————————————————————————

#[tauri::command]
pub fn list_employees(state: State<'_, AppState>) -> Result<Vec<Employee>, String> {
    db::with_conn(&state, |c| db::hr::list_employees(c)).map_err(map_err)
}

#[tauri::command]
pub fn get_employee(state: State<'_, AppState>, id: i64) -> Result<Employee, String> {
    db::with_conn(&state, |c| db::hr::get_employee(c, id)).map_err(map_err)
}

#[tauri::command]
pub fn create_employee(
    state: State<'_, AppState>,
    input: CreateEmployeeInput,
) -> Result<Employee, String> {
    db::with_conn(&state, |c| db::hr::create_employee(c, &input)).map_err(map_err)
}

#[tauri::command]
pub fn update_employee(
    state: State<'_, AppState>,
    id: i64,
    input: CreateEmployeeInput,
) -> Result<Employee, String> {
    db::with_conn(&state, |c| db::hr::update_employee(c, id, &input)).map_err(map_err)
}

#[tauri::command]
pub fn delete_employee(state: State<'_, AppState>, id: i64) -> Result<(), String> {
    db::with_conn(&state, |c| db::hr::delete_employee(c, id)).map_err(map_err)
}

#[tauri::command]
pub fn list_contracts(
    state: State<'_, AppState>,
    employee_id: Option<i64>,
) -> Result<Vec<EmploymentContract>, String> {
    db::with_conn(&state, |c| db::hr::list_contracts(c, employee_id)).map_err(map_err)
}

#[tauri::command]
pub fn create_contract(
    state: State<'_, AppState>,
    input: CreateContractInput,
) -> Result<EmploymentContract, String> {
    db::with_conn(&state, |c| db::hr::create_contract(c, &input)).map_err(map_err)
}

#[tauri::command]
pub fn update_contract(
    state: State<'_, AppState>,
    id: i64,
    input: CreateContractInput,
) -> Result<EmploymentContract, String> {
    db::with_conn(&state, |c| db::hr::update_contract(c, id, &input)).map_err(map_err)
}

#[tauri::command]
pub fn delete_contract(state: State<'_, AppState>, id: i64) -> Result<(), String> {
    db::with_conn(&state, |c| db::hr::delete_contract(c, id)).map_err(map_err)
}

#[tauri::command]
pub fn list_leave_balances(
    state: State<'_, AppState>,
    year: Option<i32>,
) -> Result<Vec<LeaveBalance>, String> {
    db::with_conn(&state, |c| db::hr::list_leave_balances(c, year)).map_err(map_err)
}

#[tauri::command]
pub fn upsert_leave_balance(
    state: State<'_, AppState>,
    employee_id: i64,
    year: i32,
    acquired_days_bp: i64,
) -> Result<LeaveBalance, String> {
    db::with_conn(&state, |c| {
        db::hr::upsert_leave_balance(c, employee_id, year, acquired_days_bp)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn list_leave_requests(
    state: State<'_, AppState>,
    employee_id: Option<i64>,
) -> Result<Vec<LeaveRequest>, String> {
    db::with_conn(&state, |c| db::hr::list_leave_requests(c, employee_id)).map_err(map_err)
}

#[tauri::command]
pub fn create_leave_request(
    state: State<'_, AppState>,
    input: CreateLeaveRequestInput,
) -> Result<LeaveRequest, String> {
    db::with_conn(&state, |c| db::hr::create_leave_request(c, &input)).map_err(map_err)
}

#[tauri::command]
pub fn set_leave_status(
    state: State<'_, AppState>,
    id: i64,
    status: String,
) -> Result<LeaveRequest, String> {
    db::with_conn(&state, |c| db::hr::set_leave_status(c, id, &status)).map_err(map_err)
}

#[tauri::command]
pub fn delete_leave_request(state: State<'_, AppState>, id: i64) -> Result<(), String> {
    db::with_conn(&state, |c| db::hr::delete_leave_request(c, id)).map_err(map_err)
}

#[tauri::command]
pub fn list_social_rates(state: State<'_, AppState>) -> Result<Vec<SocialRateTable>, String> {
    db::with_conn(&state, |c| db::hr::list_social_rates(c)).map_err(map_err)
}

#[tauri::command]
pub fn upsert_social_rate(
    state: State<'_, AppState>,
    valid_from: String,
    employee_rate_bp: i32,
    employer_rate_bp: i32,
    label: String,
) -> Result<SocialRateTable, String> {
    db::with_conn(&state, |c| {
        db::hr::upsert_social_rate(c, &valid_from, employee_rate_bp, employer_rate_bp, &label)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn list_payslips(
    state: State<'_, AppState>,
    period_ym: Option<String>,
) -> Result<Vec<Payslip>, String> {
    db::with_conn(&state, |c| {
        db::hr::list_payslips(c, period_ym.as_deref())
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn get_payslip(state: State<'_, AppState>, id: i64) -> Result<Payslip, String> {
    db::with_conn(&state, |c| db::hr::get_payslip(c, id)).map_err(map_err)
}

#[tauri::command]
pub fn compute_payslip(
    state: State<'_, AppState>,
    employee_id: i64,
    period_ym: String,
    pas_rate_bp: Option<i32>,
) -> Result<Payslip, String> {
    db::with_conn(&state, |c| {
        db::hr::compute_payslip(c, employee_id, &period_ym, pas_rate_bp)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn generate_period_payslips(
    state: State<'_, AppState>,
    period_ym: String,
) -> Result<Vec<Payslip>, String> {
    db::with_conn(&state, |c| db::hr::generate_period_payslips(c, &period_ym))
        .map_err(map_err)
}

#[tauri::command]
pub fn validate_payslip(state: State<'_, AppState>, id: i64) -> Result<Payslip, String> {
    db::with_conn(&state, |c| db::hr::validate_payslip(c, id)).map_err(map_err)
}

#[tauri::command]
pub fn delete_payslip(state: State<'_, AppState>, id: i64) -> Result<(), String> {
    db::with_conn(&state, |c| db::hr::delete_payslip(c, id)).map_err(map_err)
}

#[tauri::command]
pub fn build_payslip_entry_draft(
    state: State<'_, AppState>,
    payslip_id: i64,
) -> Result<Entry, String> {
    db::with_conn(&state, |c| db::hr::build_payslip_entry_draft(c, payslip_id))
        .map_err(map_err)
}

#[tauri::command]
pub fn preview_dsn_export(
    state: State<'_, AppState>,
    period_ym: String,
) -> Result<DsnExportPreview, String> {
    db::with_conn(&state, |c| db::hr::preview_dsn_export(c, &period_ym)).map_err(map_err)
}

#[tauri::command]
pub fn export_dsn_oriented(
    state: State<'_, AppState>,
    period_ym: String,
    path: String,
) -> Result<DsnExportRun, String> {
    db::with_conn(&state, |c| {
        db::hr::export_dsn_oriented(c, &period_ym, std::path::Path::new(&path))
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn list_payments(
    state: State<'_, AppState>,
    invoice_id: Option<i64>,
) -> Result<Vec<Payment>, String> {
    db::with_conn(&state, |c| db::billing::list_payments(c, invoice_id)).map_err(map_err)
}

#[tauri::command]
pub fn record_payment(
    state: State<'_, AppState>,
    input: CreatePaymentInput,
) -> Result<Payment, String> {
    db::with_conn(&state, |c| db::billing::record_payment(c, &input)).map_err(map_err)
}

#[tauri::command]
pub fn record_factoring(
    state: State<'_, AppState>,
    input: CreateFactoringInput,
) -> Result<Payment, String> {
    db::with_conn(&state, |c| db::billing::record_factoring(c, &input)).map_err(map_err)
}

#[tauri::command]
pub fn list_reminders(state: State<'_, AppState>) -> Result<Vec<Reminder>, String> {
    db::with_conn(&state, db::billing::list_reminders).map_err(map_err)
}

#[tauri::command]
pub fn generate_due_reminders(state: State<'_, AppState>) -> Result<Vec<Reminder>, String> {
    db::with_conn(&state, db::billing::generate_due_reminders).map_err(map_err)
}

#[tauri::command]
pub fn mark_reminder_sent(
    state: State<'_, AppState>,
    id: i64,
) -> Result<Reminder, String> {
    db::with_conn(&state, |c| db::billing::mark_reminder_sent(c, id)).map_err(map_err)
}

#[tauri::command]
pub fn export_reminder_pdf(
    state: State<'_, AppState>,
    id: i64,
    path: String,
) -> Result<(), String> {
    db::with_conn(&state, |c| {
        db::billing::export_reminder_pdf(c, id, std::path::Path::new(&path))
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn list_document_sequences(
    state: State<'_, AppState>,
) -> Result<Vec<DocumentSequenceInfo>, String> {
    db::with_conn(&state, db::billing::list_document_sequences).map_err(map_err)
}

#[tauri::command]
pub fn set_document_sequences(
    state: State<'_, AppState>,
    inputs: Vec<SetDocumentSequenceInput>,
) -> Result<Vec<DocumentSequenceInfo>, String> {
    db::with_conn(&state, |c| db::billing::set_document_sequences(c, &inputs)).map_err(map_err)
}

#[tauri::command]
pub fn get_einvoice_profile(
    state: State<'_, AppState>,
) -> Result<EinvoicePartyProfile, String> {
    db::with_conn(&state, db::einvoice::get_party_profile).map_err(map_err)
}

#[tauri::command]
pub fn update_einvoice_profile(
    state: State<'_, AppState>,
    input: UpdateEinvoiceProfileInput,
) -> Result<EinvoicePartyProfile, String> {
    db::with_conn(&state, |c| db::einvoice::upsert_party_profile(c, &input)).map_err(map_err)
}

#[tauri::command]
pub fn list_einvoice_queue(
    state: State<'_, AppState>,
) -> Result<Vec<EinvoiceQueueItem>, String> {
    db::with_conn(&state, db::einvoice::list_queue).map_err(map_err)
}

#[tauri::command]
pub fn export_facturx(
    state: State<'_, AppState>,
    invoice_id: i64,
    dest_dir: String,
) -> Result<EinvoiceQueueItem, String> {
    db::with_conn(&state, |c| {
        db::einvoice::export_facturx(c, invoice_id, std::path::Path::new(&dest_dir))
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn import_einvoice_file(
    state: State<'_, AppState>,
    path: String,
) -> Result<EinvoiceQueueItem, String> {
    db::with_conn(&state, |c| {
        db::einvoice::import_structured_invoice(c, std::path::Path::new(&path))
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn pdp_stub_submit(
    state: State<'_, AppState>,
    queue_id: i64,
) -> Result<EinvoiceQueueItem, String> {
    db::with_conn(&state, |c| db::einvoice::pdp_stub_submit(c, queue_id)).map_err(map_err)
}

#[tauri::command]
pub fn pdp_submit(
    state: State<'_, AppState>,
    input: PdpSubmitInput,
) -> Result<EinvoiceQueueItem, String> {
    db::with_conn(&state, |c| db::einvoice::pdp_submit(c, &input)).map_err(map_err)
}

#[tauri::command]
pub fn pdp_record_result(
    state: State<'_, AppState>,
    input: PdpRecordResultInput,
) -> Result<EinvoiceQueueItem, String> {
    db::with_conn(&state, |c| db::einvoice::pdp_record_result(c, &input)).map_err(map_err)
}

#[tauri::command]
pub fn list_organism_send_journal(
    state: State<'_, AppState>,
    channel: Option<String>,
) -> Result<Vec<OrganismSendJournalEntry>, String> {
    db::with_conn(&state, |c| {
        db::einvoice::list_organism_send_journal(c, channel.as_deref())
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn get_tva_edi_profile(state: State<'_, AppState>) -> Result<TvaEdiProfile, String> {
    db::with_conn(&state, db::tva_edi::get_tva_edi_profile).map_err(map_err)
}

#[tauri::command]
pub fn update_tva_edi_profile(
    state: State<'_, AppState>,
    input: UpdateTvaEdiProfileInput,
) -> Result<TvaEdiProfile, String> {
    db::with_conn(&state, |c| db::tva_edi::upsert_tva_edi_profile(c, &input)).map_err(map_err)
}

#[tauri::command]
pub fn list_tva_edi_runs(state: State<'_, AppState>) -> Result<Vec<TvaEdiRun>, String> {
    db::with_conn(&state, db::tva_edi::list_tva_edi_runs).map_err(map_err)
}

#[tauri::command]
pub fn tva_edi_submit(
    state: State<'_, AppState>,
    input: TvaEdiSubmitInput,
) -> Result<TvaEdiRun, String> {
    db::with_conn(&state, |c| db::tva_edi::tva_edi_submit(c, &input)).map_err(map_err)
}

#[tauri::command]
pub fn tva_edi_record_result(
    state: State<'_, AppState>,
    input: TvaEdiRecordResultInput,
) -> Result<TvaEdiRun, String> {
    db::with_conn(&state, |c| db::tva_edi::tva_edi_record_result(c, &input)).map_err(map_err)
}

#[tauri::command]
pub fn get_dsn_deposit_profile(
    state: State<'_, AppState>,
) -> Result<DsnDepositProfile, String> {
    db::with_conn(&state, db::dsn_deposit::get_dsn_deposit_profile).map_err(map_err)
}

#[tauri::command]
pub fn update_dsn_deposit_profile(
    state: State<'_, AppState>,
    input: UpdateDsnDepositProfileInput,
) -> Result<DsnDepositProfile, String> {
    db::with_conn(&state, |c| {
        db::dsn_deposit::upsert_dsn_deposit_profile(c, &input)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn list_dsn_deposit_runs(state: State<'_, AppState>) -> Result<Vec<DsnDepositRun>, String> {
    db::with_conn(&state, db::dsn_deposit::list_dsn_deposit_runs).map_err(map_err)
}

#[tauri::command]
pub fn dsn_deposit_submit(
    state: State<'_, AppState>,
    input: DsnDepositSubmitInput,
) -> Result<DsnDepositRun, String> {
    db::with_conn(&state, |c| db::dsn_deposit::dsn_deposit_submit(c, &input)).map_err(map_err)
}

#[tauri::command]
pub fn dsn_deposit_record_result(
    state: State<'_, AppState>,
    input: DsnDepositRecordResultInput,
) -> Result<DsnDepositRun, String> {
    db::with_conn(&state, |c| {
        db::dsn_deposit::dsn_deposit_record_result(c, &input)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn list_ereporting_batches(
    state: State<'_, AppState>,
) -> Result<Vec<EreportingBatch>, String> {
    db::with_conn(&state, db::einvoice::list_ereporting_batches).map_err(map_err)
}

#[tauri::command]
pub fn build_ereporting_batch(
    state: State<'_, AppState>,
    input: CreateEreportingBatchInput,
) -> Result<EreportingBatch, String> {
    db::with_conn(&state, |c| db::einvoice::build_ereporting_batch(c, &input)).map_err(map_err)
}

#[tauri::command]
pub fn annual_statements(
    state: State<'_, AppState>,
    filter: LedgerFilter,
) -> Result<AnnualStatements, String> {
    db::with_conn(&state, |c| db::statements::build_annual_pack(c, &filter)).map_err(map_err)
}

#[tauri::command]
pub fn export_bilan_csv(
    state: State<'_, AppState>,
    filter: LedgerFilter,
    path: String,
) -> Result<(), String> {
    db::with_conn(&state, |c| {
        let sheet = db::statements::build_balance_sheet(c, &filter)?;
        let csv = db::statements::export_bilan_csv(&sheet);
        db::reporting::write_text_file(std::path::Path::new(&path), &csv)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn export_cr_csv(
    state: State<'_, AppState>,
    filter: LedgerFilter,
    path: String,
) -> Result<(), String> {
    db::with_conn(&state, |c| {
        let cr = db::statements::build_income_statement(c, &filter)?;
        let csv = db::statements::export_cr_csv(&cr);
        db::reporting::write_text_file(std::path::Path::new(&path), &csv)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn export_annexe_csv(
    state: State<'_, AppState>,
    filter: LedgerFilter,
    path: String,
) -> Result<(), String> {
    db::with_conn(&state, |c| {
        let annexe = db::statements::build_annex(c, &filter)?;
        let csv = db::statements::export_annexe_csv(&annexe);
        db::reporting::write_text_file(std::path::Path::new(&path), &csv)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn export_annual_pdf(
    state: State<'_, AppState>,
    filter: LedgerFilter,
    path: String,
) -> Result<(), String> {
    db::with_conn(&state, |c| {
        let pack = db::statements::build_annual_pack(c, &filter)?;
        db::statements::export_annual_pdf(std::path::Path::new(&path), &pack)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn export_annual_pack(
    state: State<'_, AppState>,
    filter: LedgerFilter,
    dir: String,
) -> Result<(), String> {
    db::with_conn(&state, |c| {
        let pack = db::statements::build_annual_pack(c, &filter)?;
        db::statements::export_pack_files(std::path::Path::new(&dir), &pack)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn analyze_document_import(
    state: State<'_, AppState>,
    path: String,
) -> Result<DocumentImport, String> {
    let path_guard = state.path.lock().map_err(|e| e.to_string())?;
    let workspace = path_guard
        .as_ref()
        .ok_or("Aucun workspace ouvert")?
        .clone();
    drop(path_guard);
    db::with_conn(&state, |c| {
        db::documents::analyze_document(c, &workspace, std::path::Path::new(&path))
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn list_document_imports(
    state: State<'_, AppState>,
    status: Option<String>,
) -> Result<Vec<DocumentImport>, String> {
    db::with_conn(&state, |c| {
        db::documents::list_document_imports(c, status.as_deref())
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn get_document_import(
    state: State<'_, AppState>,
    id: i64,
) -> Result<DocumentImport, String> {
    db::with_conn(&state, |c| db::documents::get_document_import(c, id)).map_err(map_err)
}

#[tauri::command]
pub fn read_document_import_file(
    state: State<'_, AppState>,
    id: i64,
) -> Result<DocumentImportFileData, String> {
    db::with_conn(&state, |c| db::documents::read_document_import_file(c, id)).map_err(map_err)
}

#[tauri::command]
pub fn confirm_document_import(
    state: State<'_, AppState>,
    id: i64,
    input: ConfirmDocumentImportInput,
) -> Result<DocumentImport, String> {
    db::with_conn(&state, |c| {
        db::documents::confirm_document_import(c, id, &input)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn discard_document_import(state: State<'_, AppState>, id: i64) -> Result<(), String> {
    db::with_conn(&state, |c| db::documents::discard_document_import(c, id)).map_err(map_err)
}

// —— Phase A : propositions / autonomie ————————————————————————————————

#[tauri::command]
pub fn get_autonomy_level(state: State<'_, AppState>) -> Result<String, String> {
    db::with_conn(&state, db::proposals::get_autonomy_level).map_err(map_err)
}

#[tauri::command]
pub fn set_autonomy_level(state: State<'_, AppState>, level: String) -> Result<String, String> {
    db::with_conn(&state, |c| db::proposals::set_autonomy_level(c, &level)).map_err(map_err)
}

#[tauri::command]
pub fn sync_proposals(state: State<'_, AppState>) -> Result<ProposalInbox, String> {
    db::with_conn(&state, db::proposals::sync_proposals).map_err(map_err)
}

// —— Dossiers période déclaratifs (Phase C) ——————————————————————————————

#[tauri::command]
pub fn list_declaration_dossiers(
    state: State<'_, AppState>,
    kind: Option<String>,
) -> Result<Vec<DeclarationDossier>, String> {
    db::with_conn(&state, |c| {
        db::declarations::list_dossiers(c, kind.as_deref())
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn get_declaration_dossier(
    state: State<'_, AppState>,
    id: i64,
) -> Result<DeclarationDossier, String> {
    db::with_conn(&state, |c| db::declarations::get_dossier(c, id)).map_err(map_err)
}

#[tauri::command]
pub fn ensure_ca3_dossiers(state: State<'_, AppState>) -> Result<Vec<DeclarationDossier>, String> {
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    db::with_conn(&state, |c| db::declarations::ensure_ca3_dossiers(c, &today)).map_err(map_err)
}

#[tauri::command]
pub fn prepare_ca3_dossier(
    state: State<'_, AppState>,
    period_key: Option<String>,
    due_date: Option<String>,
) -> Result<DeclarationDossier, String> {
    db::with_conn(&state, |c| {
        if let Some(due) = due_date.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            return db::declarations::prepare_ca3_for_due_date(c, due);
        }
        if let Some(key) = period_key.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
            let _ = db::declarations::ensure_ca3_dossiers(c, &today)?;
            return db::declarations::prepare_ca3_dossier(c, key);
        }
        let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
        let ensured = db::declarations::ensure_ca3_dossiers(c, &today)?;
        let key = ensured
            .first()
            .map(|d| d.period_key.clone())
            .ok_or_else(|| {
                "Aucun dossier CA3 dans la fenêtre J−N — précisez periodKey ou dueDate".to_string()
            })?;
        db::declarations::prepare_ca3_dossier(c, &key)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn refresh_ca3_dossier(
    state: State<'_, AppState>,
    period_key: String,
) -> Result<DeclarationDossier, String> {
    db::with_conn(&state, |c| {
        db::declarations::refresh_ca3_dossier(c, &period_key)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn ensure_social_dossiers(
    state: State<'_, AppState>,
) -> Result<Vec<DeclarationDossier>, String> {
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    db::with_conn(&state, |c| db::declarations::ensure_social_dossiers(c, &today))
        .map_err(map_err)
}

#[tauri::command]
pub fn prepare_social_dossier(
    state: State<'_, AppState>,
    period_key: Option<String>,
    due_date: Option<String>,
) -> Result<DeclarationDossier, String> {
    db::with_conn(&state, |c| {
        if let Some(due) = due_date.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            return db::declarations::prepare_social_for_due_date(c, due);
        }
        if let Some(key) = period_key.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
            let _ = db::declarations::ensure_social_dossiers(c, &today)?;
            return db::declarations::prepare_social_dossier(c, key);
        }
        let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
        let ensured = db::declarations::ensure_social_dossiers(c, &today)?;
        let key = ensured
            .first()
            .map(|d| d.period_key.clone())
            .ok_or_else(|| {
                "Aucun dossier social dans la fenêtre J−N — précisez periodKey ou dueDate"
                    .to_string()
            })?;
        db::declarations::prepare_social_dossier(c, &key)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn refresh_social_dossier(
    state: State<'_, AppState>,
    period_key: String,
) -> Result<DeclarationDossier, String> {
    db::with_conn(&state, |c| {
        db::declarations::refresh_social_dossier(c, &period_key)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn ensure_closing_dossiers(
    state: State<'_, AppState>,
) -> Result<Vec<DeclarationDossier>, String> {
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    db::with_conn(&state, |c| {
        db::declarations::ensure_closing_dossiers(c, &today)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn prepare_closing_dossier(
    state: State<'_, AppState>,
    period_key: Option<String>,
    due_date: Option<String>,
) -> Result<DeclarationDossier, String> {
    db::with_conn(&state, |c| {
        if let Some(due) = due_date.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            return db::declarations::prepare_closing_for_due_date(c, due);
        }
        if let Some(key) = period_key.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
            let _ = db::declarations::ensure_closing_dossiers(c, &today)?;
            return db::declarations::prepare_closing_dossier(c, key);
        }
        let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
        let ensured = db::declarations::ensure_closing_dossiers(c, &today)?;
        let key = ensured
            .first()
            .map(|d| d.period_key.clone())
            .ok_or_else(|| {
                "Aucun dossier clôture dans la fenêtre J−N — précisez periodKey ou dueDate"
                    .to_string()
            })?;
        db::declarations::prepare_closing_dossier(c, &key)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn refresh_closing_dossier(
    state: State<'_, AppState>,
    period_key: String,
) -> Result<DeclarationDossier, String> {
    db::with_conn(&state, |c| {
        db::declarations::refresh_closing_dossier(c, &period_key)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn ensure_einvoice_dossiers(
    state: State<'_, AppState>,
) -> Result<Vec<DeclarationDossier>, String> {
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    db::with_conn(&state, |c| {
        db::declarations::ensure_einvoice_dossiers(c, &today)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn prepare_einvoice_dossier(
    state: State<'_, AppState>,
    period_key: Option<String>,
    due_date: Option<String>,
) -> Result<DeclarationDossier, String> {
    db::with_conn(&state, |c| {
        if let Some(due) = due_date.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            return db::declarations::prepare_einvoice_for_due_date(c, due);
        }
        if let Some(key) = period_key.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
            let _ = db::declarations::ensure_einvoice_dossiers(c, &today)?;
            return db::declarations::prepare_einvoice_dossier(c, key);
        }
        let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
        let ensured = db::declarations::ensure_einvoice_dossiers(c, &today)?;
        let key = ensured
            .first()
            .map(|d| d.period_key.clone())
            .ok_or_else(|| {
                "Aucun dossier e-facture dans la fenêtre J−N — précisez periodKey ou dueDate"
                    .to_string()
            })?;
        db::declarations::prepare_einvoice_dossier(c, &key)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn refresh_einvoice_dossier(
    state: State<'_, AppState>,
    period_key: String,
) -> Result<DeclarationDossier, String> {
    db::with_conn(&state, |c| {
        db::declarations::refresh_einvoice_dossier(c, &period_key)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn ensure_is_dossiers(state: State<'_, AppState>) -> Result<Vec<DeclarationDossier>, String> {
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    db::with_conn(&state, |c| db::declarations::ensure_is_dossiers(c, &today)).map_err(map_err)
}

#[tauri::command]
pub fn prepare_is_dossier(
    state: State<'_, AppState>,
    period_key: Option<String>,
    due_date: Option<String>,
) -> Result<DeclarationDossier, String> {
    db::with_conn(&state, |c| {
        if let Some(due) = due_date.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            return db::declarations::prepare_is_for_due_date(c, due);
        }
        if let Some(key) = period_key.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
            let _ = db::declarations::ensure_is_dossiers(c, &today)?;
            return db::declarations::prepare_is_dossier(c, key);
        }
        let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
        let ensured = db::declarations::ensure_is_dossiers(c, &today)?;
        let key = ensured
            .first()
            .map(|d| d.period_key.clone())
            .ok_or_else(|| {
                "Aucun dossier IS dans la fenêtre J−N — précisez periodKey ou dueDate".to_string()
            })?;
        db::declarations::prepare_is_dossier(c, &key)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn refresh_is_dossier(
    state: State<'_, AppState>,
    period_key: String,
) -> Result<DeclarationDossier, String> {
    db::with_conn(&state, |c| db::declarations::refresh_is_dossier(c, &period_key)).map_err(map_err)
}

#[tauri::command]
pub fn ensure_liasse_dossiers(
    state: State<'_, AppState>,
) -> Result<Vec<DeclarationDossier>, String> {
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    db::with_conn(&state, |c| {
        db::declarations::ensure_liasse_dossiers(c, &today)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn prepare_liasse_dossier(
    state: State<'_, AppState>,
    period_key: Option<String>,
    due_date: Option<String>,
) -> Result<DeclarationDossier, String> {
    db::with_conn(&state, |c| {
        if let Some(due) = due_date.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            return db::declarations::prepare_liasse_for_due_date(c, due);
        }
        if let Some(key) = period_key.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
            let _ = db::declarations::ensure_liasse_dossiers(c, &today)?;
            return db::declarations::prepare_liasse_dossier(c, key);
        }
        let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
        let ensured = db::declarations::ensure_liasse_dossiers(c, &today)?;
        let key = ensured
            .first()
            .map(|d| d.period_key.clone())
            .ok_or_else(|| {
                "Aucun dossier liasse dans la fenêtre J−N — précisez periodKey ou dueDate"
                    .to_string()
            })?;
        db::declarations::prepare_liasse_dossier(c, &key)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn refresh_liasse_dossier(
    state: State<'_, AppState>,
    period_key: String,
) -> Result<DeclarationDossier, String> {
    db::with_conn(&state, |c| {
        db::declarations::refresh_liasse_dossier(c, &period_key)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn ensure_cfe_dossiers(state: State<'_, AppState>) -> Result<Vec<DeclarationDossier>, String> {
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    db::with_conn(&state, |c| db::declarations::ensure_cfe_dossiers(c, &today)).map_err(map_err)
}

#[tauri::command]
pub fn prepare_cfe_dossier(
    state: State<'_, AppState>,
    period_key: Option<String>,
    due_date: Option<String>,
) -> Result<DeclarationDossier, String> {
    db::with_conn(&state, |c| {
        if let Some(due) = due_date.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            return db::declarations::prepare_cfe_for_due_date(c, due);
        }
        if let Some(key) = period_key.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
            let _ = db::declarations::ensure_cfe_dossiers(c, &today)?;
            return db::declarations::prepare_cfe_dossier(c, key);
        }
        let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
        let ensured = db::declarations::ensure_cfe_dossiers(c, &today)?;
        let key = ensured
            .first()
            .map(|d| d.period_key.clone())
            .ok_or_else(|| {
                "Aucun dossier CFE dans la fenêtre J−N — activez CFE dans Ma SAS et précisez periodKey ou dueDate"
                    .to_string()
            })?;
        db::declarations::prepare_cfe_dossier(c, &key)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn refresh_cfe_dossier(
    state: State<'_, AppState>,
    period_key: String,
) -> Result<DeclarationDossier, String> {
    db::with_conn(&state, |c| db::declarations::refresh_cfe_dossier(c, &period_key))
        .map_err(map_err)
}

#[tauri::command]
pub fn ensure_cvae_dossiers(
    state: State<'_, AppState>,
) -> Result<Vec<DeclarationDossier>, String> {
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    db::with_conn(&state, |c| {
        db::declarations::ensure_cvae_dossiers(c, &today)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn prepare_cvae_dossier(
    state: State<'_, AppState>,
    period_key: Option<String>,
    due_date: Option<String>,
) -> Result<DeclarationDossier, String> {
    db::with_conn(&state, |c| {
        if let Some(due) = due_date.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            return db::declarations::prepare_cvae_for_due_date(c, due);
        }
        if let Some(key) = period_key.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
            let _ = db::declarations::ensure_cvae_dossiers(c, &today)?;
            return db::declarations::prepare_cvae_dossier(c, key);
        }
        let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
        let ensured = db::declarations::ensure_cvae_dossiers(c, &today)?;
        let key = ensured
            .first()
            .map(|d| d.period_key.clone())
            .ok_or_else(|| {
                "Aucun dossier CVAE dans la fenêtre J−N — activez CVAE dans Ma SAS et précisez periodKey ou dueDate"
                    .to_string()
            })?;
        db::declarations::prepare_cvae_dossier(c, &key)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn refresh_cvae_dossier(
    state: State<'_, AppState>,
    period_key: String,
) -> Result<DeclarationDossier, String> {
    db::with_conn(&state, |c| {
        db::declarations::refresh_cvae_dossier(c, &period_key)
    })
    .map_err(map_err)
}

// —— Phase E4 banque / SEPA ————————————————————————————————————————————

#[tauri::command]
pub fn list_bank_match_candidates(
    state: State<'_, AppState>,
) -> Result<Vec<BankMatchCandidate>, String> {
    db::with_conn(&state, db::bank::list_bank_match_candidates).map_err(map_err)
}

#[tauri::command]
pub fn apply_bank_match(
    state: State<'_, AppState>,
    document_import_id: i64,
    invoice_id: i64,
    movement_index: Option<i64>,
) -> Result<BankMatchResult, String> {
    db::with_conn(&state, |c| {
        db::bank::apply_bank_match(c, document_import_id, invoice_id, movement_index)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn list_pending_bank_movements(
    state: State<'_, AppState>,
) -> Result<Vec<BankPendingMovement>, String> {
    db::with_conn(&state, db::bank::list_pending_bank_movements).map_err(map_err)
}

#[tauri::command]
pub fn ignore_bank_movement(
    state: State<'_, AppState>,
    document_import_id: i64,
    movement_index: i64,
    reason: Option<String>,
) -> Result<BankIgnoreResult, String> {
    db::with_conn(&state, |c| {
        db::bank::ignore_bank_movement(
            c,
            document_import_id,
            movement_index,
            reason.as_deref(),
        )
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn restore_bank_movement(
    state: State<'_, AppState>,
    document_import_id: i64,
    movement_index: i64,
) -> Result<BankIgnoreResult, String> {
    db::with_conn(&state, |c| {
        db::bank::restore_bank_movement(c, document_import_id, movement_index)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn bank_reconciliation_snapshot(
    state: State<'_, AppState>,
) -> Result<BankReconciliationSnapshot, String> {
    db::with_conn(&state, db::bank::bank_reconciliation_snapshot).map_err(map_err)
}

#[tauri::command]
pub fn list_bank_balance_ecarts(
    state: State<'_, AppState>,
) -> Result<Vec<BankBalanceEcart>, String> {
    db::with_conn(&state, db::bank::list_bank_balance_ecarts).map_err(map_err)
}

#[tauri::command]
pub fn list_sepa_runs(state: State<'_, AppState>) -> Result<Vec<SepaOutboundRun>, String> {
    db::with_conn(&state, db::bank::list_sepa_runs).map_err(map_err)
}

#[tauri::command]
pub fn list_sepa_payables_hint(
    state: State<'_, AppState>,
) -> Result<Vec<serde_json::Value>, String> {
    db::with_conn(&state, db::bank::list_sepa_payables_hint).map_err(map_err)
}

#[tauri::command]
pub fn export_sepa_credit_transfer(
    state: State<'_, AppState>,
    input: SepaExportInput,
) -> Result<SepaOutboundRun, String> {
    let path = state
        .path
        .lock()
        .map_err(|e| e.to_string())?
        .clone()
        .ok_or_else(|| "Aucun workspace ouvert".to_string())?;
    db::with_conn(&state, |c| {
        db::bank::export_sepa_credit_transfer(c, &path, &input)
    })
    .map_err(map_err)
}

// —— Phase F1 délégation L4 (gate only) ————————————————————————————————

#[tauri::command]
pub fn list_l4_delegations(state: State<'_, AppState>) -> Result<Vec<L4Delegation>, String> {
    db::with_conn(&state, db::l4::list_l4_delegations).map_err(map_err)
}

#[tauri::command]
pub fn l4_delegation_status(
    state: State<'_, AppState>,
    channel: String,
    kind: String,
) -> Result<L4DelegationStatus, String> {
    db::with_conn(&state, |c| db::l4::l4_delegation_status(c, &channel, &kind))
        .map_err(map_err)
}

#[tauri::command]
pub fn enable_l4_delegation(
    state: State<'_, AppState>,
    input: L4DelegationOptInInput,
) -> Result<L4Delegation, String> {
    db::with_conn(&state, |c| db::l4::enable_l4_delegation(c, &input)).map_err(map_err)
}

#[tauri::command]
pub fn disable_l4_delegation(
    state: State<'_, AppState>,
    channel: String,
    kind: String,
) -> Result<L4DelegationStatus, String> {
    db::with_conn(&state, |c| db::l4::disable_l4_delegation(c, &channel, &kind))
        .map_err(map_err)
}

#[tauri::command]
pub fn list_l4_validating_journal(
    state: State<'_, AppState>,
    channel: Option<String>,
) -> Result<Vec<OrganismSendJournalEntry>, String> {
    db::with_conn(&state, |c| {
        db::l4::list_l4_validating_journal(c, channel.as_deref())
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn update_l4_policies(
    state: State<'_, AppState>,
    input: L4PolicyUpdateInput,
) -> Result<L4Delegation, String> {
    db::with_conn(&state, |c| db::l4::update_l4_policies(c, &input)).map_err(map_err)
}

#[tauri::command]
pub fn list_l4_monthly_review(
    state: State<'_, AppState>,
    year_month: Option<String>,
) -> Result<L4MonthlyReview, String> {
    db::with_conn(&state, |c| {
        db::l4::list_l4_monthly_review(c, year_month.as_deref())
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn ack_l4_monthly_review(
    state: State<'_, AppState>,
    year_month: String,
    hitl_confirmed: bool,
) -> Result<L4MonthlyReview, String> {
    db::with_conn(&state, |c| {
        db::l4::ack_l4_monthly_review(c, &year_month, hitl_confirmed)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn list_proposals(
    state: State<'_, AppState>,
    status: Option<String>,
) -> Result<Vec<Proposal>, String> {
    db::with_conn(&state, |c| {
        db::proposals::list_proposals(c, status.as_deref())
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn accept_proposal(state: State<'_, AppState>, id: i64) -> Result<Proposal, String> {
    db::with_conn(&state, |c| db::proposals::accept_proposal(c, id)).map_err(map_err)
}

#[tauri::command]
pub fn snooze_proposal(
    state: State<'_, AppState>,
    id: i64,
    until: String,
) -> Result<Proposal, String> {
    db::with_conn(&state, |c| db::proposals::snooze_proposal(c, id, &until)).map_err(map_err)
}

#[tauri::command]
pub fn dismiss_proposal(
    state: State<'_, AppState>,
    id: i64,
    reason: String,
) -> Result<Proposal, String> {
    db::with_conn(&state, |c| db::proposals::dismiss_proposal(c, id, &reason))
        .map_err(map_err)
}

// —— Hector (ex-cerveau : chat + réglages LLM + recontrôle imports) ————————

#[tauri::command]
pub fn hector_recheck_imports(state: State<'_, AppState>) -> Result<ProposalInbox, String> {
    db::with_conn(&state, db::proposals::hector_recheck_imports).map_err(map_err)
}

#[tauri::command]
pub fn get_brain_settings(state: State<'_, AppState>) -> Result<BrainSettings, String> {
    db::with_conn(&state, db::brain::get_brain_settings).map_err(map_err)
}

#[tauri::command]
pub fn set_brain_settings(
    state: State<'_, AppState>,
    input: BrainSettingsInput,
) -> Result<BrainSettings, String> {
    db::with_conn(&state, |c| db::brain::set_brain_settings(c, &input)).map_err(map_err)
}

#[tauri::command]
pub fn detect_anthropic_cli_credentials() -> Result<AnthropicCliDetectResult, String> {
    Ok(crate::anthropic_cli::detect_anthropic_cli_credentials())
}

#[tauri::command]
pub fn start_anthropic_cli_login() -> Result<AnthropicCliLoginLaunchResult, String> {
    Ok(crate::anthropic_cli::start_anthropic_cli_login())
}

#[tauri::command]
pub fn import_anthropic_cli_credentials(
    state: State<'_, AppState>,
    confirmed: bool,
) -> Result<AnthropicCliImportResult, String> {
    db::with_conn(&state, |c| {
        crate::anthropic_cli::import_anthropic_cli_credentials(c, confirmed)
    })
    .map_err(map_err)
}

#[tauri::command]
pub fn get_brain_context(state: State<'_, AppState>) -> Result<BrainWorkspaceContext, String> {
    db::with_conn(&state, db::brain::build_workspace_context).map_err(map_err)
}

#[tauri::command]
pub fn list_brain_messages(
    state: State<'_, AppState>,
    limit: Option<i64>,
) -> Result<Vec<BrainMessage>, String> {
    db::with_conn(&state, |c| db::brain::list_brain_messages(c, limit)).map_err(map_err)
}

#[tauri::command]
pub fn clear_brain_messages(state: State<'_, AppState>) -> Result<(), String> {
    db::with_conn(&state, db::brain::clear_brain_messages).map_err(map_err)
}

#[tauri::command]
pub fn send_brain_message(
    state: State<'_, AppState>,
    content: String,
    mode: Option<String>,
) -> Result<BrainChatResult, String> {
    let mode = mode.unwrap_or_else(|| "text".into());
    db::with_conn(&state, |c| db::brain::send_brain_message(c, &content, &mode))
        .map_err(map_err)
}
