use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Organization {
    pub id: i64,
    pub name: String,
    pub siren: String,
    pub siret: Option<String>,
    pub legal_form: String,
    pub vat_regime: String,
    pub address: Option<String>,
    pub capital_cents: i64,
    /// E-mail société (bloc émetteur PDF / aperçu).
    #[serde(default)]
    pub email: Option<String>,
    /// IBAN société (bandeau « Détails du paiement » facture).
    #[serde(default)]
    pub iban: Option<String>,
    /// BIC société (bandeau paiement facture).
    #[serde(default)]
    pub bic: Option<String>,
    /// Note permanente « conditions de facturation » (préremplit les nouvelles factures).
    #[serde(default)]
    pub invoice_billing_notes: Option<String>,
    /// CFE paramétrée → calendrier + dossier (Phase E3). Défaut off.
    #[serde(default)]
    pub cfe_enabled: bool,
    /// CVAE paramétrée → calendrier + dossier (Phase E3). Défaut off.
    #[serde(default)]
    pub cvae_enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateOrganizationInput {
    pub name: String,
    pub siren: String,
    pub siret: Option<String>,
    pub legal_form: String,
    pub vat_regime: String,
    pub address: Option<String>,
    pub capital_cents: i64,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub iban: Option<String>,
    #[serde(default)]
    pub bic: Option<String>,
    pub display_name: String,
    pub fiscal_year_label: String,
    pub start_date: String,
    pub end_date: String,
    /// Active le calendrier / dossiers CFE.
    #[serde(default)]
    pub cfe_enabled: bool,
    /// Active le calendrier / dossiers CVAE.
    #[serde(default)]
    pub cvae_enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalProfile {
    pub id: i64,
    pub display_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FiscalYear {
    pub id: i64,
    pub label: String,
    pub start_date: String,
    pub end_date: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceInfo {
    pub path: String,
    pub organization: Organization,
    pub fiscal_year: FiscalYear,
    pub profile: LocalProfile,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateWorkspaceInput {
    /// Si omis / vide : fichier créé sous le dossier app data (workspaces/).
    #[serde(default)]
    pub path: Option<String>,
    pub password: String,
    pub org_name: String,
    pub siren: String,
    pub fiscal_year_label: String,
    pub start_date: String,
    pub end_date: String,
    pub display_name: String,
}

/// Entrée du registre local (sociétés déjà créées / ouvertes sur cette machine).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KnownWorkspace {
    pub id: String,
    pub name: String,
    pub siren: String,
    pub path: String,
    pub last_opened_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub id: i64,
    pub number: String,
    pub label: String,
    pub class: i32,
    pub account_type: String,
    pub is_auxiliary: bool,
    pub is_custom: bool,
    pub active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Journal {
    pub id: i64,
    pub code: String,
    pub label: String,
    pub journal_type: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryLineInput {
    pub account_number: String,
    pub label: Option<String>,
    pub debit_cents: i64,
    pub credit_cents: i64,
    pub vat_code: Option<String>,
    pub third_party_id: Option<i64>,
    pub comp_aux_type: Option<String>,
    pub comp_aux_num: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryLine {
    pub id: i64,
    pub entry_id: i64,
    pub line_no: i32,
    pub account_number: String,
    pub account_label: String,
    pub label: Option<String>,
    pub debit_cents: i64,
    pub credit_cents: i64,
    pub vat_code: Option<String>,
    pub third_party_id: Option<i64>,
    pub third_party_code: Option<String>,
    pub third_party_name: Option<String>,
    pub comp_aux_type: Option<String>,
    pub comp_aux_num: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub id: i64,
    pub journal_code: String,
    pub entry_date: String,
    pub piece_ref: String,
    pub label: String,
    pub status: String,
    pub fiscal_year_id: i64,
    pub ecriture_num: Option<String>,
    pub reversal_of_id: Option<i64>,
    pub created_at: String,
    pub posted_at: Option<String>,
    pub lines: Vec<EntryLine>,
    pub attachments: Vec<Attachment>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateEntryInput {
    pub journal_code: String,
    pub entry_date: String,
    pub piece_ref: String,
    pub label: String,
    pub lines: Vec<EntryLineInput>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Attachment {
    pub id: i64,
    pub entry_id: i64,
    pub file_name: String,
    pub file_path: String,
    pub mime_type: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VatCode {
    pub code: String,
    pub label: String,
    pub rate_bp: i32,
    pub direction: String,
    pub active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThirdParty {
    pub id: i64,
    pub code: String,
    pub name: String,
    pub kind: String,
    pub account_number: String,
    pub active: bool,
    #[serde(default)]
    pub siret: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub address: Option<String>,
    #[serde(default)]
    pub routing_id: Option<String>,
    /// IBAN créditeur (fournisseur) — préremplit SEPA HITL, jamais auto-pay.
    #[serde(default)]
    pub iban: Option<String>,
    #[serde(default)]
    pub bic: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateThirdPartyInput {
    pub code: String,
    pub name: String,
    pub kind: String,
    #[serde(default)]
    pub siret: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub address: Option<String>,
    #[serde(default)]
    pub routing_id: Option<String>,
    #[serde(default)]
    pub iban: Option<String>,
    #[serde(default)]
    pub bic: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateThirdPartyInput {
    pub name: String,
    pub active: bool,
    #[serde(default)]
    pub siret: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub address: Option<String>,
    #[serde(default)]
    pub routing_id: Option<String>,
    #[serde(default)]
    pub iban: Option<String>,
    #[serde(default)]
    pub bic: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LedgerFilter {
    pub from_date: Option<String>,
    pub to_date: Option<String>,
    pub journal_code: Option<String>,
    pub account_number: Option<String>,
    /// When set, only entries attached to this exercice (independent of date range).
    #[serde(default)]
    pub fiscal_year_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LedgerMovement {
    pub entry_id: i64,
    pub entry_date: String,
    pub journal_code: String,
    pub piece_ref: String,
    pub ecriture_num: Option<String>,
    pub entry_label: String,
    pub account_number: String,
    pub account_label: String,
    pub line_label: Option<String>,
    pub debit_cents: i64,
    pub credit_cents: i64,
    pub vat_code: Option<String>,
    pub third_party_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BalanceRow {
    pub account_number: String,
    pub account_label: String,
    pub class: i32,
    pub debit_cents: i64,
    pub credit_cents: i64,
    pub solde_debit_cents: i64,
    pub solde_credit_cents: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BalanceReport {
    pub rows: Vec<BalanceRow>,
    pub total_debit_cents: i64,
    pub total_credit_cents: i64,
    pub ecart_cents: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VatReportLine {
    pub code: String,
    pub label: String,
    pub direction: String,
    pub rate_bp: i32,
    pub base_cents: i64,
    pub vat_cents: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VatReport {
    pub lines: Vec<VatReportLine>,
    pub collected_cents: i64,
    pub deductible_cents: i64,
    pub net_cents: i64,
    pub from_date: String,
    pub to_date: String,
}

/// Période CA3 dérivée d’une échéance (Phase C).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Ca3Period {
    pub period_key: String,
    pub period_from: String,
    pub period_to: String,
    pub due_date: String,
}

/// Pièce / prérequis manquant pour un dossier déclaratif.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MissingPiece {
    pub code: String,
    pub label: String,
    pub detail: Option<String>,
    pub nav_target: Option<String>,
}

/// Dossier période déclaratif (CA3, plus tard social / clôture / greffe).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeclarationDossier {
    pub id: i64,
    pub kind: String,
    pub period_key: String,
    pub period_from: String,
    pub period_to: String,
    pub due_date: String,
    pub status: String,
    pub checklist: Vec<ChecklistItem>,
    pub summary: serde_json::Value,
    pub missing: Vec<MissingPiece>,
    pub diff: Option<serde_json::Value>,
    pub baseline: Option<serde_json::Value>,
    pub prepared_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuxBalanceRow {
    pub account_number: String,
    pub account_label: String,
    pub aux_code: String,
    pub aux_label: String,
    pub debit_cents: i64,
    pub credit_cents: i64,
    pub solde_debit_cents: i64,
    pub solde_credit_cents: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuxBalanceReport {
    pub rows: Vec<AuxBalanceRow>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FixedAsset {
    pub id: i64,
    pub code: String,
    pub label: String,
    pub account_number: String,
    pub amort_account: String,
    pub expense_account: String,
    pub acquisition_date: String,
    pub service_date: String,
    pub base_cents: i64,
    pub residual_cents: i64,
    pub useful_life_years: i32,
    pub method: String,
    pub active: bool,
    pub notes: Option<String>,
    pub annual_dotation_cents: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateFixedAssetInput {
    pub code: String,
    pub label: String,
    pub account_number: String,
    pub amort_account: Option<String>,
    pub expense_account: Option<String>,
    pub acquisition_date: String,
    pub service_date: String,
    pub base_cents: i64,
    pub residual_cents: i64,
    pub useful_life_years: i32,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DepreciationScheduleRow {
    pub year_index: i32,
    pub period_label: String,
    pub amount_cents: i64,
    pub cumulative_cents: i64,
    pub net_book_value_cents: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DepreciationRun {
    pub id: i64,
    pub asset_id: i64,
    pub asset_code: String,
    pub asset_label: String,
    pub period_label: String,
    pub period_start: String,
    pub period_end: String,
    pub amount_cents: i64,
    pub entry_id: Option<i64>,
    pub ecriture_num: Option<String>,
    pub journal_code: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerateDepreciationResult {
    pub period_label: String,
    pub created: Vec<DepreciationRun>,
    pub skipped: Vec<String>,
    pub total_amount_cents: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatementLine {
    pub code: String,
    pub label: String,
    pub amount_cents: i64,
    pub accounts: Vec<String>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BalanceSheet {
    pub as_of: String,
    pub from_date: String,
    pub to_date: String,
    pub actif: Vec<StatementLine>,
    pub passif: Vec<StatementLine>,
    pub total_actif_cents: i64,
    pub total_passif_cents: i64,
    pub ecart_cents: i64,
    pub resultat_cents: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IncomeStatement {
    pub from_date: String,
    pub to_date: String,
    pub charges: Vec<StatementLine>,
    pub produits: Vec<StatementLine>,
    pub total_charges_cents: i64,
    pub total_produits_cents: i64,
    pub resultat_cents: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnexAssetRow {
    pub code: String,
    pub label: String,
    pub account_number: String,
    pub gross_cents: i64,
    pub cumulative_amort_cents: i64,
    pub net_cents: i64,
    pub useful_life_years: i32,
    pub method: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnexDebtRow {
    pub account_number: String,
    pub label: String,
    pub amount_cents: i64,
    pub nature: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnualAnnex {
    pub as_of: String,
    pub methods: Vec<String>,
    pub immobilisations: Vec<AnnexAssetRow>,
    pub dettes: Vec<AnnexDebtRow>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnualStatements {
    pub organization_name: String,
    pub siren: String,
    pub bilan: BalanceSheet,
    pub compte_resultat: IncomeStatement,
    pub annexe: AnnualAnnex,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChecklistItem {
    pub code: String,
    pub label: String,
    pub ok: bool,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClosingChecklist {
    pub fiscal_year: FiscalYear,
    pub items: Vec<ChecklistItem>,
    pub all_ok: bool,
    pub resultat_cents: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloseYearResult {
    pub closed_year: FiscalYear,
    pub next_year: FiscalYear,
    pub an_entry_id: i64,
    pub an_ecriture_num: Option<String>,
    pub resultat_cents: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicationPackMeta {
    pub organization_name: String,
    pub siren: String,
    pub fiscal_year_label: String,
    pub from_date: String,
    pub to_date: String,
    pub fy_status: String,
    pub resultat_cents: i64,
    pub total_actif_cents: i64,
    pub total_passif_cents: i64,
    pub balance_ecart_cents: i64,
    pub generated_at: String,
    pub disclaimer: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClosingEventInfo {
    pub id: i64,
    pub fiscal_year_id: i64,
    pub closed_at: String,
    pub an_entry_id: Option<i64>,
    pub next_fiscal_year_id: Option<i64>,
    pub pack_path: Option<String>,
    pub notes: Option<String>,
}

/* ——— Commercial / billing ——— */

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuoteLine {
    pub id: i64,
    pub quote_id: i64,
    pub line_no: i32,
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
    pub quantity_milli: i64,
    pub unit: String,
    pub unit_price_cents: i64,
    pub ht_cents: i64,
    pub vat_rate_bp: i32,
    pub vat_code: Option<String>,
    pub account_number: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuoteLineInput {
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
    pub quantity_milli: i64,
    pub unit: String,
    pub unit_price_cents: i64,
    #[serde(default)]
    pub ht_cents: i64,
    pub vat_rate_bp: i32,
    pub vat_code: Option<String>,
    pub account_number: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Quote {
    pub id: i64,
    pub number: String,
    pub third_party_id: i64,
    pub third_party_code: String,
    pub third_party_name: String,
    pub status: String,
    pub issue_date: String,
    pub valid_until: Option<String>,
    pub currency: String,
    pub ht_cents: i64,
    pub vat_cents: i64,
    pub ttc_cents: i64,
    pub vat_mode: String,
    pub notes: Option<String>,
    pub legal_mentions: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    /// `native` (saisie) ou `import` (PDF devis confirmé).
    #[serde(default = "default_quote_source")]
    pub source: String,
    #[serde(default)]
    pub document_import_id: Option<i64>,
    #[serde(default)]
    pub pdf_path: Option<String>,
    pub lines: Vec<QuoteLine>,
}

fn default_quote_source() -> String {
    "native".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateQuoteInput {
    pub third_party_id: i64,
    pub issue_date: String,
    pub valid_until: Option<String>,
    pub vat_mode: String,
    pub notes: Option<String>,
    pub legal_mentions: Option<String>,
    pub lines: Vec<QuoteLineInput>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomerOrderLine {
    pub id: i64,
    pub order_id: i64,
    pub line_no: i32,
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
    pub quantity_milli: i64,
    pub unit: String,
    pub unit_price_cents: i64,
    pub ht_cents: i64,
    pub vat_rate_bp: i32,
    pub vat_code: Option<String>,
    pub account_number: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomerOrderLineInput {
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
    pub quantity_milli: i64,
    pub unit: String,
    pub unit_price_cents: i64,
    #[serde(default)]
    pub ht_cents: i64,
    pub vat_rate_bp: i32,
    pub vat_code: Option<String>,
    pub account_number: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomerOrder {
    pub id: i64,
    pub number: String,
    pub third_party_id: i64,
    pub third_party_code: String,
    pub third_party_name: String,
    pub status: String,
    pub issue_date: String,
    pub currency: String,
    pub ht_cents: i64,
    pub vat_cents: i64,
    pub ttc_cents: i64,
    pub vat_mode: String,
    pub notes: Option<String>,
    pub legal_mentions: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    /// `native` (saisie) ou `import` (PDF commande confirmé).
    #[serde(default = "default_order_source")]
    pub source: String,
    #[serde(default)]
    pub document_import_id: Option<i64>,
    #[serde(default)]
    pub pdf_path: Option<String>,
    /// Facture créée par `convert_order_to_invoice` (si déjà convertie).
    #[serde(default)]
    pub invoice_id: Option<i64>,
    pub lines: Vec<CustomerOrderLine>,
}

fn default_order_source() -> String {
    "native".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateCustomerOrderInput {
    pub third_party_id: i64,
    pub issue_date: String,
    pub vat_mode: String,
    pub notes: Option<String>,
    pub legal_mentions: Option<String>,
    pub lines: Vec<CustomerOrderLineInput>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InvoiceLine {
    pub id: i64,
    pub invoice_id: i64,
    pub line_no: i32,
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
    pub quantity_milli: i64,
    pub unit: String,
    pub unit_price_cents: i64,
    pub ht_cents: i64,
    pub vat_rate_bp: i32,
    pub vat_code: Option<String>,
    pub account_number: String,
    pub analytic_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Invoice {
    pub id: i64,
    pub number: Option<String>,
    pub kind: String,
    pub third_party_id: i64,
    pub third_party_code: String,
    pub third_party_name: String,
    pub quote_id: Option<i64>,
    pub parent_invoice_id: Option<i64>,
    /// Commande client d’origine (conversion commande → facture).
    #[serde(default)]
    pub customer_order_id: Option<i64>,
    pub status: String,
    pub issue_date: String,
    pub due_date: Option<String>,
    pub service_date: Option<String>,
    pub ht_cents: i64,
    pub vat_cents: i64,
    pub ttc_cents: i64,
    pub paid_cents: i64,
    pub vat_mode: String,
    pub vat_code: Option<String>,
    pub einvoice_profile: String,
    pub einvoice_status: String,
    pub entry_id: Option<i64>,
    pub pdf_path: Option<String>,
    pub facturx_path: Option<String>,
    pub notes: Option<String>,
    pub legal_mentions: Option<String>,
    /// Numéro de bon de commande client (saisie manuelle, PDF / aperçu).
    #[serde(default)]
    pub purchase_order_number: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    /// `native` (saisie SasCompta) ou `import` (PDF client confirmé).
    #[serde(default = "default_invoice_source")]
    pub source: String,
    /// Import document d’origine (si `source = import`).
    #[serde(default)]
    pub document_import_id: Option<i64>,
    pub lines: Vec<InvoiceLine>,
}

fn default_invoice_source() -> String {
    "native".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InvoiceLineInput {
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
    pub quantity_milli: i64,
    pub unit: String,
    pub unit_price_cents: i64,
    #[serde(default)]
    pub ht_cents: i64,
    pub vat_rate_bp: i32,
    pub vat_code: Option<String>,
    pub account_number: String,
    pub analytic_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateInvoiceInput {
    pub kind: String,
    pub third_party_id: i64,
    pub quote_id: Option<i64>,
    pub parent_invoice_id: Option<i64>,
    pub issue_date: String,
    pub due_date: Option<String>,
    pub service_date: Option<String>,
    pub vat_mode: String,
    pub notes: Option<String>,
    pub legal_mentions: Option<String>,
    /// Numéro de bon de commande (saisie manuelle).
    #[serde(default)]
    pub purchase_order_number: Option<String>,
    pub lines: Vec<InvoiceLineInput>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Payment {
    pub id: i64,
    pub invoice_id: i64,
    pub invoice_number: Option<String>,
    pub third_party_code: String,
    pub third_party_name: String,
    pub paid_on: String,
    pub amount_cents: i64,
    pub method: String,
    pub bank_ref: Option<String>,
    pub entry_id: Option<i64>,
    pub lettre: Option<String>,
    /// Commission affacturage (0 si encaissement banque classique).
    #[serde(default)]
    pub fee_cents: i64,
    /// Compte de frais (ex. 622) — renseigné pour l’affacturage.
    #[serde(default)]
    pub fee_account: Option<String>,
    /// Écriture OD de cession 467/411 (affacturage).
    #[serde(default)]
    pub cession_entry_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatePaymentInput {
    pub invoice_id: i64,
    pub paid_on: String,
    pub amount_cents: i64,
    pub method: String,
    /// Numéro / réf. de virement bancaire — **optionnel** (import historique sans VIR).
    #[serde(default)]
    pub bank_ref: Option<String>,
}

/// Affacturage : cession 467/411 + règlement factor 512/frais/467.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateFactoringInput {
    pub invoice_id: i64,
    pub paid_on: String,
    /// Montant cédé (part factor) — solde 411 pour ce montant.
    pub amount_cents: i64,
    /// Commission / frais factor.
    pub fee_cents: i64,
    /// Compte de charge pour la commission (défaut 622).
    #[serde(default)]
    pub fee_account: Option<String>,
    pub bank_ref: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reminder {
    pub id: i64,
    pub invoice_id: i64,
    pub invoice_number: Option<String>,
    pub third_party_code: String,
    pub third_party_name: String,
    pub level: i32,
    pub due_date: Option<String>,
    pub days_overdue: i32,
    pub amount_due_cents: i64,
    pub sent_at: Option<String>,
    pub channel: String,
    pub body_snapshot: Option<String>,
}

// —— RH (M8/M9) ——————————————————————————————————————————————————————————

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Employee {
    pub id: i64,
    pub code: String,
    pub first_name: String,
    pub last_name: String,
    pub birth_date: Option<String>,
    pub address: Option<String>,
    pub email: Option<String>,
    pub iban_ref: Option<String>,
    /// Taux PAS par défaut (points de base, 350 = 3,50 %) — saisie L1, pas API DGFiP.
    pub default_pas_rate_bp: Option<i32>,
    pub active: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateEmployeeInput {
    pub code: String,
    pub first_name: String,
    pub last_name: String,
    pub birth_date: Option<String>,
    pub address: Option<String>,
    pub email: Option<String>,
    pub iban_ref: Option<String>,
    #[serde(default)]
    pub default_pas_rate_bp: Option<i32>,
    #[serde(default = "default_true")]
    pub active: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmploymentContract {
    pub id: i64,
    pub employee_id: i64,
    pub employee_code: String,
    pub employee_name: String,
    pub kind: String,
    pub start_date: String,
    pub end_date: Option<String>,
    pub job_title: String,
    pub weekly_hours_bp: i64,
    pub gross_monthly_cents: i64,
    pub convention_ref: Option<String>,
    pub status: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateContractInput {
    pub employee_id: i64,
    pub kind: String,
    pub start_date: String,
    pub end_date: Option<String>,
    pub job_title: String,
    pub weekly_hours_bp: i64,
    pub gross_monthly_cents: i64,
    pub convention_ref: Option<String>,
    #[serde(default = "default_active_status")]
    pub status: String,
}

fn default_active_status() -> String {
    "active".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LeaveBalance {
    pub employee_id: i64,
    pub employee_code: String,
    pub employee_name: String,
    pub year: i32,
    pub acquired_days_bp: i64,
    pub taken_days_bp: i64,
    pub remaining_days_bp: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LeaveRequest {
    pub id: i64,
    pub employee_id: i64,
    pub employee_code: String,
    pub employee_name: String,
    pub from_date: String,
    pub to_date: String,
    pub days_bp: i64,
    pub status: String,
    pub notes: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateLeaveRequestInput {
    pub employee_id: i64,
    pub from_date: String,
    pub to_date: String,
    pub days_bp: i64,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SocialRateTable {
    pub id: i64,
    pub valid_from: String,
    pub payload_json: String,
    pub label: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PayslipLine {
    pub id: i64,
    pub payslip_id: i64,
    pub line_no: i32,
    pub code: String,
    pub label: String,
    pub base_cents: i64,
    pub rate_bp: i32,
    pub employee_cents: i64,
    pub employer_cents: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Payslip {
    pub id: i64,
    pub employee_id: i64,
    pub employee_code: String,
    pub employee_name: String,
    pub contract_id: Option<i64>,
    pub period_ym: String,
    pub status: String,
    pub gross_cents: i64,
    pub employee_charges_cents: i64,
    pub employer_charges_cents: i64,
    pub net_cents: i64,
    pub pas_rate_bp: Option<i32>,
    pub pas_cents: i64,
    pub entry_id: Option<i64>,
    pub pdf_path: Option<String>,
    pub notes: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub lines: Vec<PayslipLine>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DsnExportRun {
    pub id: i64,
    pub period_ym: String,
    pub status: String,
    pub path: Option<String>,
    pub checklist_json: String,
    pub created_at: String,
}

/// Aperçu M10 — checklist + totaux avant écriture fichier (HITL, zéro dépôt).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DsnExportPreview {
    pub period_ym: String,
    pub schema: String,
    pub disclaimer: String,
    pub checklist: Vec<ChecklistItem>,
    pub all_blocking_ok: bool,
    pub employee_count: i64,
    pub contract_count: i64,
    pub payslip_count: i64,
    pub validated_count: i64,
    pub od_count: i64,
    pub gross_cents: i64,
    pub employee_charges_cents: i64,
    pub employer_charges_cents: i64,
    pub net_cents: i64,
    pub pas_cents: i64,
    pub organization_name: String,
    pub siren: String,
    pub siret: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EinvoicePartyProfile {
    pub organization_id: i64,
    pub siret: Option<String>,
    pub siren: Option<String>,
    pub vat_number: Option<String>,
    pub legal_name: Option<String>,
    pub address_structured: Option<String>,
    pub routing_scheme: Option<String>,
    pub routing_id: Option<String>,
    pub obligation_phase: String,
    pub obligation_receive_from: Option<String>,
    pub obligation_emit_from: Option<String>,
    pub pdp_provider: Option<String>,
    pub pdp_api_base: Option<String>,
    pub pdp_tech_id: Option<String>,
    pub certificate_ref: Option<String>,
    /// `local_stub` | `partner_outbox`
    pub pdp_connector_mode: String,
    pub pdp_outbox_dir: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateEinvoiceProfileInput {
    pub siret: Option<String>,
    pub siren: Option<String>,
    pub vat_number: Option<String>,
    pub legal_name: Option<String>,
    pub address_structured: Option<String>,
    pub routing_scheme: Option<String>,
    pub routing_id: Option<String>,
    pub obligation_phase: String,
    pub obligation_receive_from: Option<String>,
    pub obligation_emit_from: Option<String>,
    pub pdp_provider: Option<String>,
    pub pdp_api_base: Option<String>,
    pub pdp_tech_id: Option<String>,
    pub certificate_ref: Option<String>,
    pub pdp_connector_mode: Option<String>,
    pub pdp_outbox_dir: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DsnDepositProfile {
    pub organization_id: i64,
    pub provider: Option<String>,
    /// `local_stub` | `partner_outbox`
    pub connector_mode: String,
    pub outbox_dir: Option<String>,
    pub tech_id: Option<String>,
    pub partner_ref: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateDsnDepositProfileInput {
    pub provider: Option<String>,
    pub connector_mode: Option<String>,
    pub outbox_dir: Option<String>,
    pub tech_id: Option<String>,
    pub partner_ref: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DsnDepositRun {
    pub id: i64,
    pub dossier_id: i64,
    pub period_key: String,
    pub status: String,
    pub mode: String,
    pub payload_path: Option<String>,
    pub export_run_id: Option<i64>,
    pub summary: Option<String>,
    pub hitl_confirmed: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DsnDepositSubmitInput {
    pub dossier_id: i64,
    pub hitl_confirmed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DsnDepositRecordResultInput {
    pub run_id: i64,
    /// `accepted` | `refused`
    pub outcome: String,
    pub hitl_confirmed: bool,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TvaEdiProfile {
    pub organization_id: i64,
    pub provider: Option<String>,
    /// `local_stub` | `partner_outbox`
    pub connector_mode: String,
    pub outbox_dir: Option<String>,
    pub tech_id: Option<String>,
    pub partner_ref: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateTvaEdiProfileInput {
    pub provider: Option<String>,
    pub connector_mode: Option<String>,
    pub outbox_dir: Option<String>,
    pub tech_id: Option<String>,
    pub partner_ref: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TvaEdiRun {
    pub id: i64,
    pub dossier_id: i64,
    pub period_key: String,
    pub status: String,
    pub mode: String,
    pub payload_path: Option<String>,
    pub summary: Option<String>,
    pub hitl_confirmed: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TvaEdiSubmitInput {
    pub dossier_id: i64,
    pub hitl_confirmed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TvaEdiRecordResultInput {
    pub run_id: i64,
    /// `accepted` | `refused`
    pub outcome: String,
    pub hitl_confirmed: bool,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdpSubmitInput {
    pub queue_id: i64,
    pub hitl_confirmed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdpRecordResultInput {
    pub queue_id: i64,
    /// `accepted` | `refused`
    pub outcome: String,
    pub hitl_confirmed: bool,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrganismSendJournalEntry {
    pub id: i64,
    pub channel: String,
    pub action: String,
    pub ref_kind: String,
    pub ref_id: i64,
    pub status: String,
    pub hitl_confirmed: bool,
    pub provider: Option<String>,
    pub detail_json: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EinvoiceQueueItem {
    pub id: i64,
    pub direction: String,
    pub invoice_id: Option<i64>,
    pub entry_id: Option<i64>,
    pub payload_path: Option<String>,
    pub format: String,
    pub lifecycle_status: String,
    pub last_error: Option<String>,
    pub attempts: i32,
    pub summary: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EreportingBatch {
    pub id: i64,
    pub period_from: String,
    pub period_to: String,
    pub kind: String,
    pub status: String,
    pub payload_path: Option<String>,
    pub entry_count: i64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentSequenceInfo {
    pub kind: String,
    pub label: String,
    pub fiscal_year_id: i64,
    pub fiscal_year_label: String,
    pub next_num: i64,
    pub min_next_num: i64,
    pub preview: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetDocumentSequenceInput {
    pub kind: String,
    pub next_num: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateEreportingBatchInput {
    pub period_from: String,
    pub period_to: String,
    pub kind: String,
    pub dest_path: String,
}

/// Import document (PDF/image) — revue humaine avant brouillon d’écriture.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentImport {
    pub id: i64,
    pub doc_type: String,
    pub source_file_name: String,
    pub stored_path: String,
    pub mime_type: Option<String>,
    pub extraction_method: String,
    pub extraction: serde_json::Value,
    pub confidence: f64,
    pub status: String,
    pub entry_id: Option<i64>,
    /// Facture client créée à la confirmation (customer_invoice uniquement).
    #[serde(default)]
    pub invoice_id: Option<i64>,
    /// Devis client créé à la confirmation (customer_quote uniquement).
    #[serde(default)]
    pub quote_id: Option<i64>,
    /// Commande client créée à la confirmation (customer_order uniquement).
    #[serde(default)]
    pub order_id: Option<i64>,
    pub created_at: String,
    pub confirmed_at: Option<String>,
    /// SHA-256 hex du contenu source (idempotence dossier / re-dépôt).
    #[serde(default)]
    pub source_fingerprint: Option<String>,
    /// Chemin d’origine absolu (dossier surveillé), si connu.
    #[serde(default)]
    pub source_origin_path: Option<String>,
}

/// Contenu binaire d’une pièce importée pour l’aperçu revue (PDF / image).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentImportFileData {
    pub file_name: String,
    pub mime_type: String,
    /// Contenu fichier encodé base64 (STANDARD).
    pub base64: String,
    pub byte_len: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmDocumentImportInput {
    pub doc_type: String,
    pub entry_date: String,
    pub piece_ref: String,
    pub label: String,
    pub journal_code: String,
    pub ht_cents: i64,
    #[serde(default)]
    pub vat_cents: Option<i64>,
    pub rate_bp: i32,
    pub vat_mode: String,
    pub vat_code: String,
    pub ht_account: String,
    /// Contrepartie (401 / 411 / 512 / 530 / 471…) — frais, tickets, relevés.
    #[serde(default)]
    pub counterpart_account: Option<String>,
    /// Relevé bancaire : `debit` = sortie (crédit 512), `credit` = entrée (débit 512).
    #[serde(default)]
    pub bank_direction: Option<String>,
    #[serde(default)]
    pub third_party_id: Option<i64>,
    /// Création tiers (fournisseur ou client selon le type) — nom historique lot 1.
    #[serde(default)]
    pub create_supplier_name: Option<String>,
    #[serde(default)]
    pub create_supplier_code: Option<String>,
    #[serde(default)]
    pub create_supplier_siret: Option<String>,
    /// Avoir / credit note — inverse le sens des lignes ACH/VTE (sélection manuelle en revue).
    #[serde(default)]
    pub is_credit_note: bool,
}

// —— Phase A : propositions / autonomie ————————————————————————————————

/// Proposition persistée (file « À traiter » Accueil + Parcours).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Proposal {
    pub id: i64,
    #[serde(rename = "type")]
    pub proposal_type: String,
    pub title: String,
    pub rationale: String,
    pub rationale_detail: Option<String>,
    pub impact: serde_json::Value,
    /// `high` | `medium` | `low` — OCR basse → jamais auto L2.
    pub confidence: String,
    /// `open` | `snoozed` | `accepted` | `dismissed` | `auto_applied`
    pub status: String,
    pub provenance: String,
    pub provenance_key: String,
    pub domain: String,
    pub payload: serde_json::Value,
    pub nav_target: Option<String>,
    pub risk_if_ignored: Option<String>,
    pub snooze_until: Option<String>,
    pub dismiss_reason: Option<String>,
    pub resolved_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LedgerHealth {
    pub draft_count: i64,
    pub posted_count: i64,
    pub pending_imports: i64,
    pub bilan_ecart_cents: i64,
    pub ok: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposalInbox {
    pub autonomy_level: String,
    pub proposals: Vec<Proposal>,
    pub health: LedgerHealth,
    pub auto_applied_count: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrainMessage {
    pub id: i64,
    pub role: String,
    pub content: String,
    /// `text` | `voice`
    pub mode: String,
    pub meta: serde_json::Value,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrainSettings {
    pub api_base: String,
    pub api_model: String,
    /// La clé n’est jamais renvoyée — seulement un booléen.
    pub has_api_key: bool,
    pub tts_enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrainSettingsInput {
    #[serde(default)]
    pub api_base: Option<String>,
    #[serde(default)]
    pub api_model: Option<String>,
    /// `Some("")` efface la clé ; `None` ne change pas.
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub tts_enabled: Option<bool>,
}

/// Résultat de détection CLI Anthropic / Claude Code — jamais de secret en clair.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnthropicCliDetectResult {
    pub found: bool,
    pub source: Option<String>,
    pub source_label: Option<String>,
    /// `api_key` | `oauth`
    pub auth_kind: Option<String>,
    /// Masque type `sk-ant-…abcd` (derniers caractères seulement).
    pub hint: Option<String>,
    pub cli_ant_present: bool,
    pub cli_claude_present: bool,
    pub message: String,
}

/// Lancement de la fenêtre de connexion Claude (`ant auth login` / console clés).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnthropicCliLoginLaunchResult {
    /// `ant_auth_login` | `console_keys` | `none`
    pub method: String,
    pub launched: bool,
    pub cli_ant_present: bool,
    pub used_wsl: bool,
    /// URL console clés à ouvrir côté UI si OAuth CLI impossible.
    pub open_url: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnthropicCliImportResult {
    pub settings: BrainSettings,
    pub source_label: String,
    pub auth_kind: String,
    pub hint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrainWorkspaceContext {
    pub organization_name: String,
    pub siren: String,
    pub fiscal_year_label: String,
    pub autonomy_level: String,
    pub open_proposal_count: i32,
    pub summary: String,
    pub health: LedgerHealth,
}

/// Action UI / préparation exécutable par Hector (hors ledger irréversible).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrainUiAction {
    /// navigate | recheckImports | prepareDossier | startFolderWatch | stopFolderWatch
    #[serde(rename = "type")]
    pub action_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nav: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dossier_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Déjà appliqué côté serveur (ex. prepareDossier, recheckImports).
    #[serde(default)]
    pub done: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrainChatResult {
    pub user_message: BrainMessage,
    pub assistant_message: BrainMessage,
    pub degraded: bool,
    pub context: BrainWorkspaceContext,
    pub created_proposals: Vec<Proposal>,
    pub settings: BrainSettings,
    #[serde(default)]
    pub ui_actions: Vec<BrainUiAction>,
}


// —— Phase E4 : banque avancée (match relevé + SEPA HITL) ————————————————

/// Candidat de lettrage relevé bancaire ↔ facture client ouverte (montant exact).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BankMatchCandidate {
    pub document_import_id: i64,
    pub source_file_name: String,
    pub amount_cents: i64,
    pub bank_direction: String,
    pub issue_date: Option<String>,
    pub invoice_id: i64,
    pub invoice_number: Option<String>,
    pub invoice_remaining_cents: i64,
    pub third_party_id: i64,
    pub third_party_code: String,
    pub third_party_name: String,
    /// `high` si tiers OCR = client facture ; sinon `medium`.
    pub confidence: String,
    pub party_matched: bool,
    /// Index du mouvement dans `bankMovements` (OFX/CSV multi-lignes) ; `None` = mono-ligne legacy.
    #[serde(default)]
    pub movement_index: Option<i64>,
    #[serde(default)]
    pub movement_label: Option<String>,
}

/// Résultat d’acceptation d’un match banque (BQ postée + paiement lié, sans 2ᵉ BQ).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BankMatchResult {
    pub document_import_id: i64,
    pub invoice_id: i64,
    pub entry_id: i64,
    pub payment: Payment,
    /// Index mouvement lettré (multi-lignes) ; `None` si mono-ligne.
    #[serde(default)]
    pub movement_index: Option<i64>,
    /// `true` si le relevé reste en revue (autres mouvements pending).
    #[serde(default)]
    pub import_still_pending: bool,
}

/// Mouvement OFX/CSV encore `pending` (ou récemment `ignored`) pour revue HITL.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BankPendingMovement {
    pub document_import_id: i64,
    pub source_file_name: String,
    pub movement_index: i64,
    pub amount_cents: i64,
    pub bank_direction: String,
    #[serde(default)]
    pub movement_date: Option<String>,
    #[serde(default)]
    pub movement_label: Option<String>,
    /// `pending` | `ignored` (liste UI ; matched exclus).
    pub status: String,
    #[serde(default)]
    pub ignore_reason: Option<String>,
    /// `true` s’il existe déjà un candidat `match_bank` pour ce mouvement.
    pub has_match_candidate: bool,
}

/// Résultat ignore / restore mouvement — **aucun** post ledger.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BankIgnoreResult {
    pub document_import_id: i64,
    pub movement_index: i64,
    pub status: String,
    /// `true` si le relevé reste en revue (autres mouvements pending).
    pub import_still_pending: bool,
    #[serde(default)]
    pub import_status: String,
}

/// Instantané léger rapprochement 512 (+ file multi-mouvements OFX/CSV).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BankReconciliationSnapshot {
    pub bank_account: String,
    pub ledger_debit_cents: i64,
    pub ledger_credit_cents: i64,
    pub ledger_balance_cents: i64,
    pub pending_bank_imports: i64,
    pub open_match_candidates: i64,
    pub sepa_runs_count: i64,
    /// Mouvements OFX/CSV encore `pending` (tous relevés en revue).
    #[serde(default)]
    pub pending_bank_movements: i64,
    /// Nombre d’écarts solde relevé ↔ ledger (propositions HITL).
    #[serde(default)]
    pub open_balance_ecarts: i64,
    /// Premier écart significatif (statement − ledger), si présent.
    #[serde(default)]
    pub primary_balance_ecart_cents: Option<i64>,
    #[serde(default)]
    pub primary_statement_balance_cents: Option<i64>,
    pub notes: String,
}

/// Écart solde de clôture relevé vs ledger banque (512 ou compte configuré).
/// HITL only — jamais d’auto-post OD.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BankBalanceEcart {
    pub document_import_id: i64,
    pub source_file_name: String,
    pub import_status: String,
    pub bank_account: String,
    pub statement_balance_cents: i64,
    pub statement_balance_date: Option<String>,
    pub ledger_balance_cents: i64,
    /// `statement − ledger` (positif = relevé > ledger).
    pub ecart_cents: i64,
    pub pending_movements: i64,
}

/// Export SEPA credit transfer — **toujours** HITL (`hitl_confirmed` obligatoire).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SepaExportInput {
    pub creditor_name: String,
    pub creditor_iban: String,
    #[serde(default)]
    pub creditor_bic: Option<String>,
    pub amount_cents: i64,
    #[serde(default)]
    pub remittance: Option<String>,
    #[serde(default)]
    pub execution_date: Option<String>,
    /// Chemin fichier de sortie (sinon `sepa/` à côté du workspace).
    #[serde(default)]
    pub output_path: Option<String>,
    /// Doit être `true` — aucun export silencieux.
    pub hitl_confirmed: bool,
    #[serde(default)]
    pub invoice_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SepaOutboundRun {
    pub id: i64,
    pub created_at: String,
    pub execution_date: String,
    pub amount_cents: i64,
    pub creditor_name: String,
    pub creditor_iban: String,
    pub creditor_bic: Option<String>,
    pub remittance: Option<String>,
    pub payload_path: String,
    pub hitl_confirmed: bool,
    pub status: String,
    pub invoice_id: Option<i64>,
    pub end_to_end_id: String,
}

// —— Phase F1 : délégation L4 opt-in (gate, pas d’auto-envoi) ——————————————

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct L4Delegation {
    pub id: i64,
    pub channel: String,
    pub kind: String,
    pub period_type: String,
    pub enabled: bool,
    pub opted_in_at: Option<String>,
    pub opt_in_hitl: bool,
    pub requires_connector_mode: String,
    pub last_validated_journal_id: Option<i64>,
    pub max_net_cents: Option<i64>,
    /// Plafond |Δ net| vs période précédente (cents). None = pas de gate écart.
    #[serde(default)]
    pub max_delta_cents: Option<i64>,
    /// Flag préparatif (pas d’actuator L4 tiers en F3).
    #[serde(default)]
    pub block_new_tiers: bool,
    pub notes: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct L4DelegationStatus {
    pub channel: String,
    pub kind: String,
    pub period_type: String,
    pub eligible: bool,
    pub enabled: bool,
    pub blocking_reasons: Vec<String>,
    pub connector_mode: Option<String>,
    pub validating_journal_id: Option<i64>,
    pub delegation: Option<L4Delegation>,
    /// Toujours false en F1 — renouvellement auto = F2.
    pub auto_send_armed: bool,
    pub notes: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct L4DelegationOptInInput {
    pub channel: String,
    pub kind: String,
    pub hitl_confirmed: bool,
    #[serde(default)]
    pub max_net_cents: Option<i64>,
    #[serde(default)]
    pub max_delta_cents: Option<i64>,
    #[serde(default)]
    pub block_new_tiers: Option<bool>,
    #[serde(default)]
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct L4PolicyUpdateInput {
    pub channel: String,
    pub kind: String,
    pub hitl_confirmed: bool,
    #[serde(default)]
    pub max_net_cents: Option<i64>,
    #[serde(default)]
    pub max_delta_cents: Option<i64>,
    #[serde(default)]
    pub block_new_tiers: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct L4MonthlyReviewItem {
    pub journal_id: i64,
    pub action: String,
    pub status: String,
    pub created_at: String,
    pub period_key: Option<String>,
    pub net_cents: Option<i64>,
    pub provider: Option<String>,
    pub dossier_id: Option<i64>,
    pub run_id: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct L4MonthlyReview {
    pub year_month: String,
    pub actions: Vec<L4MonthlyReviewItem>,
    pub total_net_cents: i64,
    pub review_acked: bool,
    pub previous_month_pending: bool,
    pub notes: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct L4AutopilotReport {
    pub attempted: i32,
    pub submitted_run_ids: Vec<i64>,
    pub skipped: Vec<L4AutopilotSkip>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct L4AutopilotSkip {
    pub dossier_id: i64,
    pub period_key: String,
    pub reason: String,
}
