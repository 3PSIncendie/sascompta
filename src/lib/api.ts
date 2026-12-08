import { invoke } from "@tauri-apps/api/core";
import type {
  Account,
  AnnualStatements,
  Attachment,
  AuxBalanceReport,
  BalanceReport,
  BankBalanceEcart,
  BankIgnoreResult,
  BankMatchCandidate,
  BankMatchResult,
  BankPendingMovement,
  BankReconciliationSnapshot,
  CloseYearResult,
  ClosingChecklist,
  ClosingEventInfo,
  CreateContractInput,
  CreateEmployeeInput,
  CreateEntryInput,
  CreateFixedAssetInput,
  CreateEreportingBatchInput,
  DeclarationDossier,
  CreateInvoiceInput,
  OrganismSendJournalEntry,
  PdpRecordResultInput,
  PdpSubmitInput,
  DsnDepositProfile,
  DsnDepositRecordResultInput,
  DsnDepositRun,
  DsnDepositSubmitInput,
  TvaEdiProfile,
  TvaEdiRecordResultInput,
  TvaEdiRun,
  TvaEdiSubmitInput,
  UpdateDsnDepositProfileInput,
  UpdateTvaEdiProfileInput,
  CreateLeaveRequestInput,
  CreateFactoringInput,
  CreatePaymentInput,
  CreateQuoteInput,
  CreateThirdPartyInput,
  UpdateThirdPartyInput,
  CreateWorkspaceInput,
  DocumentSequenceInfo,
  KnownWorkspace,
  L4Delegation,
  L4DelegationOptInInput,
  L4DelegationStatus,
  L4MonthlyReview,
  L4PolicyUpdateInput,
  EinvoicePartyProfile,
  SetDocumentSequenceInput,
  EinvoiceQueueItem,
  EreportingBatch,
  DepreciationRun,
  DepreciationScheduleRow,
  DsnExportPreview,
  DsnExportRun,
  Employee,
  EmploymentContract,
  Entry,
  FiscalYear,
  FixedAsset,
  GenerateDepreciationResult,
  Invoice,
  Organization,
  Journal,
  LeaveBalance,
  LeaveRequest,
  LedgerFilter,
  LedgerMovement,
  Payment,
  Payslip,
  PublicationPackMeta,
  Quote,
  CustomerOrder,
  CreateCustomerOrderInput,
  Reminder,
  SepaExportInput,
  SepaOutboundRun,
  SocialRateTable,
  ThirdParty,
  UpdateEinvoiceProfileInput,
  UpdateOrganizationInput,
  VatCode,
  VatReport,
  WorkspaceInfo,
} from "./types";
import type { CompanionStatus } from "./companion";
import type { FolderWatchStatus } from "./folderWatch";
import type {
  ConfirmDocumentImportInput,
  DocumentImport,
  DocumentImportFileData,
} from "./documentImport";
import type { Proposal, ProposalInbox } from "./proposals";
import type {
  AnthropicCliDetectResult,
  AnthropicCliImportResult,
  AnthropicCliLoginLaunchResult,
  BrainChatResult,
  BrainMessage,
  BrainSettings,
  BrainSettingsInput,
  BrainWorkspaceContext,
} from "./brain";

export const api = {
  listKnownWorkspaces: () => invoke<KnownWorkspace[]>("list_known_workspaces"),
  forgetKnownWorkspace: (path: string) =>
    invoke<void>("forget_known_workspace", { path }),
  createWorkspace: (input: CreateWorkspaceInput) =>
    invoke<WorkspaceInfo>("create_workspace", { input }),
  openWorkspace: (path: string, password: string) =>
    invoke<WorkspaceInfo>("open_workspace", { path, password }),
  createDemoWorkspace: (path?: string | null) =>
    invoke<WorkspaceInfo>("create_demo_workspace", { path: path ?? null }),
  getWorkspaceInfo: () => invoke<WorkspaceInfo>("get_workspace_info"),
  updateOrganization: (input: UpdateOrganizationInput) =>
    invoke<WorkspaceInfo>("update_organization", { input }),
  setInvoiceBillingNotes: (notes: string | null) =>
    invoke<Organization>("set_invoice_billing_notes", { notes }),
  closeWorkspace: () => invoke<void>("close_workspace"),

  listAccounts: () => invoke<Account[]>("list_accounts"),
  createAccount: (number: string, label: string, accountType: string) =>
    invoke<Account>("create_account", {
      number,
      label,
      accountType,
    }),
  updateAccount: (id: number, label: string, active: boolean) =>
    invoke<void>("update_account", { id, label, active }),
  deleteAccount: (id: number) => invoke<void>("delete_account", { id }),

  listJournals: () => invoke<Journal[]>("list_journals"),

  listEntries: () => invoke<Entry[]>("list_entries"),
  getEntry: (id: number) => invoke<Entry>("get_entry", { id }),
  createEntry: (input: CreateEntryInput) =>
    invoke<Entry>("create_entry", { input }),
  updateEntry: (id: number, input: CreateEntryInput) =>
    invoke<Entry>("update_entry", { id, input }),
  deleteEntry: (id: number) => invoke<void>("delete_entry", { id }),
  postEntry: (id: number) => invoke<Entry>("post_entry", { id }),
  reverseEntry: (id: number) => invoke<Entry>("reverse_entry", { id }),
  addAttachment: (
    entryId: number,
    fileName: string,
    filePath: string,
    mimeType?: string | null,
  ) =>
    invoke<Attachment>("add_attachment", {
      entryId,
      fileName,
      filePath,
      mimeType: mimeType ?? null,
    }),

  ledgerMovements: (filter: LedgerFilter) =>
    invoke<LedgerMovement[]>("ledger_movements", { filter }),
  balanceReport: (filter: LedgerFilter) =>
    invoke<BalanceReport>("balance_report", { filter }),
  exportBalanceCsv: (filter: LedgerFilter, path: string) =>
    invoke<void>("export_balance_csv", { filter, path }),
  exportLedgerCsv: (filter: LedgerFilter, path: string) =>
    invoke<void>("export_ledger_csv", { filter, path }),
  exportLedgerPdf: (filter: LedgerFilter, path: string, title: string) =>
    invoke<void>("export_ledger_pdf", { filter, path, title }),
  exportBalancePdf: (filter: LedgerFilter, path: string, title: string) =>
    invoke<void>("export_balance_pdf", { filter, path, title }),

  listVatCodes: () => invoke<VatCode[]>("list_vat_codes"),
  listThirdParties: () => invoke<ThirdParty[]>("list_third_parties"),
  createThirdParty: (input: CreateThirdPartyInput) =>
    invoke<ThirdParty>("create_third_party", { input }),
  updateThirdParty: (id: number, input: UpdateThirdPartyInput) =>
    invoke<ThirdParty>("update_third_party", { id, input }),
  vatReport: (fromDate: string, toDate: string) =>
    invoke<VatReport>("vat_report", { fromDate, toDate }),
  auxiliaryBalance: (fromDate?: string | null, toDate?: string | null) =>
    invoke<AuxBalanceReport>("auxiliary_balance", { fromDate, toDate }),
  exportVatCsv: (fromDate: string, toDate: string, path: string) =>
    invoke<void>("export_vat_csv", { fromDate, toDate, path }),
  exportAuxCsv: (
    fromDate: string | null | undefined,
    toDate: string | null | undefined,
    path: string,
  ) => invoke<void>("export_aux_csv", { fromDate, toDate, path }),

  listFixedAssets: () => invoke<FixedAsset[]>("list_fixed_assets"),
  createFixedAsset: (input: CreateFixedAssetInput) =>
    invoke<FixedAsset>("create_fixed_asset", { input }),
  updateFixedAsset: (
    id: number,
    label: string,
    active: boolean,
    notes?: string | null,
  ) =>
    invoke<FixedAsset>("update_fixed_asset", {
      id,
      label,
      active,
      notes: notes ?? null,
    }),
  assetSchedule: (assetId: number) =>
    invoke<DepreciationScheduleRow[]>("asset_schedule", { assetId }),
  listDepreciationRuns: (assetId?: number | null) =>
    invoke<DepreciationRun[]>("list_depreciation_runs", {
      assetId: assetId ?? null,
    }),
  generateDepreciation: (
    periodLabel: string,
    periodStart: string,
    periodEnd: string,
  ) =>
    invoke<GenerateDepreciationResult>("generate_depreciation", {
      periodLabel,
      periodStart,
      periodEnd,
    }),
  exportAssetsCsv: (path: string) =>
    invoke<void>("export_assets_csv", { path }),
  exportScheduleCsv: (assetId: number, path: string) =>
    invoke<void>("export_schedule_csv", { assetId, path }),

  annualStatements: (filter: LedgerFilter) =>
    invoke<AnnualStatements>("annual_statements", { filter }),
  exportBilanCsv: (filter: LedgerFilter, path: string) =>
    invoke<void>("export_bilan_csv", { filter, path }),
  exportCrCsv: (filter: LedgerFilter, path: string) =>
    invoke<void>("export_cr_csv", { filter, path }),
  exportAnnexeCsv: (filter: LedgerFilter, path: string) =>
    invoke<void>("export_annexe_csv", { filter, path }),
  exportAnnualPdf: (filter: LedgerFilter, path: string) =>
    invoke<void>("export_annual_pdf", { filter, path }),
  exportAnnualPack: (filter: LedgerFilter, dir: string) =>
    invoke<void>("export_annual_pack", { filter, dir }),

  closingChecklist: () => invoke<ClosingChecklist>("closing_checklist"),
  closeFiscalYear: () => invoke<CloseYearResult>("close_fiscal_year"),
  /** Rouvre un exercice clôturé (rattrapage d’imports) — HITL. */
  reopenFiscalYear: (fiscalYearId: number) =>
    invoke<FiscalYear>("reopen_fiscal_year", { fiscalYearId }),
  /** Crée / rouvre les exercices civils 2024→2027 (rattrapage factures). */
  ensureCatchupFiscalYears: () =>
    invoke<FiscalYear[]>("ensure_catchup_fiscal_years"),
  listFiscalYears: () => invoke<FiscalYear[]>("list_fiscal_years"),
  exportFecDraft: (filter: LedgerFilter, path: string) =>
    invoke<void>("export_fec_draft", { filter, path }),
  exportPublicationZip: (fiscalYearId: number, path: string) =>
    invoke<PublicationPackMeta>("export_publication_zip", {
      fiscalYearId,
      path,
    }),
  lastClosingEvent: () =>
    invoke<ClosingEventInfo | null>("last_closing_event"),

  listQuotes: () => invoke<Quote[]>("list_quotes"),
  getQuote: (id: number) => invoke<Quote>("get_quote", { id }),
  createQuote: (input: CreateQuoteInput) =>
    invoke<Quote>("create_quote", { input }),
  updateQuote: (id: number, input: CreateQuoteInput) =>
    invoke<Quote>("update_quote", { id, input }),
  setQuoteStatus: (id: number, status: string) =>
    invoke<Quote>("set_quote_status", { id, status }),
  deleteQuote: (id: number) => invoke<void>("delete_quote", { id }),
  listCustomerOrders: () => invoke<CustomerOrder[]>("list_customer_orders"),
  getCustomerOrder: (id: number) =>
    invoke<CustomerOrder>("get_customer_order", { id }),
  createCustomerOrder: (input: CreateCustomerOrderInput) =>
    invoke<CustomerOrder>("create_customer_order", { input }),
  updateCustomerOrder: (id: number, input: CreateCustomerOrderInput) =>
    invoke<CustomerOrder>("update_customer_order", { id, input }),
  setCustomerOrderStatus: (id: number, status: string) =>
    invoke<CustomerOrder>("set_customer_order_status", { id, status }),
  deleteCustomerOrder: (id: number) =>
    invoke<void>("delete_customer_order", { id }),
  exportCustomerOrderPdf: (id: number, path: string) =>
    invoke<void>("export_customer_order_pdf", { id, path }),
  exportQuotePdf: (id: number, path: string) =>
    invoke<void>("export_quote_pdf", { id, path }),

  /** Sans `fiscalYearId` : toutes les factures. Avec id : payées limitées à l’exercice. */
  listInvoices: (fiscalYearId?: number | null) =>
    invoke<Invoice[]>("list_invoices", {
      fiscalYearId: fiscalYearId ?? null,
    }),
  getInvoice: (id: number) => invoke<Invoice>("get_invoice", { id }),
  createInvoice: (input: CreateInvoiceInput) =>
    invoke<Invoice>("create_invoice", { input }),
  updateInvoice: (id: number, input: CreateInvoiceInput) =>
    invoke<Invoice>("update_invoice", { id, input }),
  /** Corrige uniquement la date facture / compta (et l’écriture liée). */
  updateInvoiceIssueDate: (id: number, issueDate: string) =>
    invoke<Invoice>("update_invoice_issue_date", { id, issueDate }),
  /**
   * Corrige une facture importée (y compris payée) : tiers, montants/TVA, dates,
   * classification. Si VTE postée impactée, rappeler avec `confirmLedgerResync`.
   */
  updateImportedInvoice: (
    id: number,
    input: CreateInvoiceInput,
    confirmLedgerResync = false,
  ) =>
    invoke<Invoice>("update_imported_invoice", {
      id,
      input,
      confirmLedgerResync,
    }),
  deleteInvoice: (id: number) => invoke<void>("delete_invoice", { id }),
  issueInvoice: (id: number) => invoke<Invoice>("issue_invoice", { id }),
  unvalidateInvoice: (id: number) =>
    invoke<Invoice>("unvalidate_invoice", { id }),
  createCreditNote: (invoiceId: number) =>
    invoke<Invoice>("create_credit_note", { invoiceId }),
  createDepositInvoice: (
    parentInvoiceId: number,
    amountHtCents: number,
    vatRateBp: number,
    vatCode?: string | null,
  ) =>
    invoke<Invoice>("create_deposit_invoice", {
      parentInvoiceId,
      amountHtCents,
      vatRateBp,
      vatCode: vatCode ?? null,
    }),
  exportInvoicePdf: (id: number, path: string) =>
    invoke<void>("export_invoice_pdf", { id, path }),
  convertQuoteToInvoice: (quoteId: number) =>
    invoke<Invoice>("convert_quote_to_invoice", { quoteId }),
  convertOrderToInvoice: (orderId: number) =>
    invoke<Invoice>("convert_order_to_invoice", { orderId }),
  buildInvoiceEntryDraft: (invoiceId: number) =>
    invoke<Entry>("build_invoice_entry_draft", { invoiceId }),

  listPayments: (invoiceId?: number | null) =>
    invoke<Payment[]>("list_payments", { invoiceId: invoiceId ?? null }),
  recordPayment: (input: CreatePaymentInput) =>
    invoke<Payment>("record_payment", { input }),
  recordFactoring: (input: CreateFactoringInput) =>
    invoke<Payment>("record_factoring", { input }),
  listReminders: () => invoke<Reminder[]>("list_reminders"),
  generateDueReminders: () => invoke<Reminder[]>("generate_due_reminders"),
  markReminderSent: (id: number) =>
    invoke<Reminder>("mark_reminder_sent", { id }),
  exportReminderPdf: (id: number, path: string) =>
    invoke<void>("export_reminder_pdf", { id, path }),

  listDocumentSequences: () =>
    invoke<DocumentSequenceInfo[]>("list_document_sequences"),
  setDocumentSequences: (inputs: SetDocumentSequenceInput[]) =>
    invoke<DocumentSequenceInfo[]>("set_document_sequences", { inputs }),

  getEinvoiceProfile: () =>
    invoke<EinvoicePartyProfile>("get_einvoice_profile"),
  updateEinvoiceProfile: (input: UpdateEinvoiceProfileInput) =>
    invoke<EinvoicePartyProfile>("update_einvoice_profile", { input }),
  listEinvoiceQueue: () =>
    invoke<EinvoiceQueueItem[]>("list_einvoice_queue"),
  exportFacturx: (invoiceId: number, destDir: string) =>
    invoke<EinvoiceQueueItem>("export_facturx", { invoiceId, destDir }),
  importEinvoiceFile: (path: string) =>
    invoke<EinvoiceQueueItem>("import_einvoice_file", { path }),
  analyzeDocumentImport: (path: string) =>
    invoke<DocumentImport>("analyze_document_import", { path }),
  listDocumentImports: (status?: string | null) =>
    invoke<DocumentImport[]>("list_document_imports", {
      status: status ?? null,
    }),
  getDocumentImport: (id: number) =>
    invoke<DocumentImport>("get_document_import", { id }),
  readDocumentImportFile: (id: number) =>
    invoke<DocumentImportFileData>("read_document_import_file", { id }),
  confirmDocumentImport: (id: number, input: ConfirmDocumentImportInput) =>
    invoke<DocumentImport>("confirm_document_import", { id, input }),
  discardDocumentImport: (id: number) =>
    invoke<void>("discard_document_import", { id }),

  companionStart: () => invoke<CompanionStatus>("companion_start"),
  companionStop: () => invoke<CompanionStatus>("companion_stop"),
  companionStatus: () => invoke<CompanionStatus>("companion_status"),
  companionRotatePairing: () =>
    invoke<CompanionStatus>("companion_rotate_pairing"),
  companionSetAdvertisedHost: (host: string) =>
    invoke<CompanionStatus>("companion_set_advertised_host", { host }),

  folderWatchDefaultPath: () => invoke<string>("folder_watch_default_path"),
  folderWatchStart: (paths?: string[] | null, path?: string | null) =>
    invoke<FolderWatchStatus>("folder_watch_start", {
      paths: paths ?? null,
      path: path ?? null,
    }),
  folderWatchStop: () => invoke<FolderWatchStatus>("folder_watch_stop"),
  folderWatchStatus: () => invoke<FolderWatchStatus>("folder_watch_status"),
  folderWatchSetPaths: (paths: string[]) =>
    invoke<FolderWatchStatus>("folder_watch_set_paths", { paths }),
  folderWatchAddPath: (path: string) =>
    invoke<FolderWatchStatus>("folder_watch_add_path", { path }),
  folderWatchRemovePath: (path: string) =>
    invoke<FolderWatchStatus>("folder_watch_remove_path", { path }),

  pdpStubSubmit: (queueId: number) =>
    invoke<EinvoiceQueueItem>("pdp_stub_submit", { queueId }),
  pdpSubmit: (input: PdpSubmitInput) =>
    invoke<EinvoiceQueueItem>("pdp_submit", { input }),
  pdpRecordResult: (input: PdpRecordResultInput) =>
    invoke<EinvoiceQueueItem>("pdp_record_result", { input }),
  listOrganismSendJournal: (channel?: string | null) =>
    invoke<OrganismSendJournalEntry[]>("list_organism_send_journal", {
      channel: channel ?? null,
    }),
  getTvaEdiProfile: () => invoke<TvaEdiProfile>("get_tva_edi_profile"),
  updateTvaEdiProfile: (input: UpdateTvaEdiProfileInput) =>
    invoke<TvaEdiProfile>("update_tva_edi_profile", { input }),
  listTvaEdiRuns: () => invoke<TvaEdiRun[]>("list_tva_edi_runs"),
  tvaEdiSubmit: (input: TvaEdiSubmitInput) =>
    invoke<TvaEdiRun>("tva_edi_submit", { input }),
  tvaEdiRecordResult: (input: TvaEdiRecordResultInput) =>
    invoke<TvaEdiRun>("tva_edi_record_result", { input }),
  getDsnDepositProfile: () =>
    invoke<DsnDepositProfile>("get_dsn_deposit_profile"),
  updateDsnDepositProfile: (input: UpdateDsnDepositProfileInput) =>
    invoke<DsnDepositProfile>("update_dsn_deposit_profile", { input }),
  listDsnDepositRuns: () => invoke<DsnDepositRun[]>("list_dsn_deposit_runs"),
  dsnDepositSubmit: (input: DsnDepositSubmitInput) =>
    invoke<DsnDepositRun>("dsn_deposit_submit", { input }),
  dsnDepositRecordResult: (input: DsnDepositRecordResultInput) =>
    invoke<DsnDepositRun>("dsn_deposit_record_result", { input }),
  listEreportingBatches: () =>
    invoke<EreportingBatch[]>("list_ereporting_batches"),
  buildEreportingBatch: (input: CreateEreportingBatchInput) =>
    invoke<EreportingBatch>("build_ereporting_batch", { input }),

  listEmployees: () => invoke<Employee[]>("list_employees"),
  getEmployee: (id: number) => invoke<Employee>("get_employee", { id }),
  createEmployee: (input: CreateEmployeeInput) =>
    invoke<Employee>("create_employee", { input }),
  updateEmployee: (id: number, input: CreateEmployeeInput) =>
    invoke<Employee>("update_employee", { id, input }),
  deleteEmployee: (id: number) => invoke<void>("delete_employee", { id }),

  listContracts: (employeeId?: number | null) =>
    invoke<EmploymentContract[]>("list_contracts", {
      employeeId: employeeId ?? null,
    }),
  createContract: (input: CreateContractInput) =>
    invoke<EmploymentContract>("create_contract", { input }),
  updateContract: (id: number, input: CreateContractInput) =>
    invoke<EmploymentContract>("update_contract", { id, input }),
  deleteContract: (id: number) => invoke<void>("delete_contract", { id }),

  listLeaveBalances: (year?: number | null) =>
    invoke<LeaveBalance[]>("list_leave_balances", { year: year ?? null }),
  upsertLeaveBalance: (
    employeeId: number,
    year: number,
    acquiredDaysBp: number,
  ) =>
    invoke<LeaveBalance>("upsert_leave_balance", {
      employeeId,
      year,
      acquiredDaysBp,
    }),
  listLeaveRequests: (employeeId?: number | null) =>
    invoke<LeaveRequest[]>("list_leave_requests", {
      employeeId: employeeId ?? null,
    }),
  createLeaveRequest: (input: CreateLeaveRequestInput) =>
    invoke<LeaveRequest>("create_leave_request", { input }),
  setLeaveStatus: (id: number, status: string) =>
    invoke<LeaveRequest>("set_leave_status", { id, status }),
  deleteLeaveRequest: (id: number) =>
    invoke<void>("delete_leave_request", { id }),

  listSocialRates: () => invoke<SocialRateTable[]>("list_social_rates"),
  upsertSocialRate: (
    validFrom: string,
    employeeRateBp: number,
    employerRateBp: number,
    label: string,
  ) =>
    invoke<SocialRateTable>("upsert_social_rate", {
      validFrom,
      employeeRateBp,
      employerRateBp,
      label,
    }),
  listPayslips: (periodYm?: string | null) =>
    invoke<Payslip[]>("list_payslips", { periodYm: periodYm ?? null }),
  getPayslip: (id: number) => invoke<Payslip>("get_payslip", { id }),
  computePayslip: (
    employeeId: number,
    periodYm: string,
    pasRateBp?: number | null,
  ) =>
    invoke<Payslip>("compute_payslip", {
      employeeId,
      periodYm,
      pasRateBp: pasRateBp ?? null,
    }),
  generatePeriodPayslips: (periodYm: string) =>
    invoke<Payslip[]>("generate_period_payslips", { periodYm }),
  validatePayslip: (id: number) => invoke<Payslip>("validate_payslip", { id }),
  deletePayslip: (id: number) => invoke<void>("delete_payslip", { id }),
  buildPayslipEntryDraft: (payslipId: number) =>
    invoke<Entry>("build_payslip_entry_draft", { payslipId }),
  previewDsnExport: (periodYm: string) =>
    invoke<DsnExportPreview>("preview_dsn_export", { periodYm }),
  exportDsnOriented: (periodYm: string, path: string) =>
    invoke<DsnExportRun>("export_dsn_oriented", { periodYm, path }),

  getAutonomyLevel: () => invoke<string>("get_autonomy_level"),
  setAutonomyLevel: (level: string) =>
    invoke<string>("set_autonomy_level", { level }),
  syncProposals: () => invoke<ProposalInbox>("sync_proposals"),
  listProposals: (status?: string | null) =>
    invoke<Proposal[]>("list_proposals", { status: status ?? null }),
  acceptProposal: (id: number) => invoke<Proposal>("accept_proposal", { id }),
  snoozeProposal: (id: number, until: string) =>
    invoke<Proposal>("snooze_proposal", { id, until }),
  dismissProposal: (id: number, reason: string) =>
    invoke<Proposal>("dismiss_proposal", { id, reason }),

  listDeclarationDossiers: (kind?: string | null) =>
    invoke<DeclarationDossier[]>("list_declaration_dossiers", {
      kind: kind ?? null,
    }),
  getDeclarationDossier: (id: number) =>
    invoke<DeclarationDossier>("get_declaration_dossier", { id }),
  ensureCa3Dossiers: () =>
    invoke<DeclarationDossier[]>("ensure_ca3_dossiers"),
  prepareCa3Dossier: (input?: {
    periodKey?: string | null;
    dueDate?: string | null;
  }) =>
    invoke<DeclarationDossier>("prepare_ca3_dossier", {
      periodKey: input?.periodKey ?? null,
      dueDate: input?.dueDate ?? null,
    }),
  refreshCa3Dossier: (periodKey: string) =>
    invoke<DeclarationDossier>("refresh_ca3_dossier", { periodKey }),
  ensureSocialDossiers: () =>
    invoke<DeclarationDossier[]>("ensure_social_dossiers"),
  prepareSocialDossier: (input?: {
    periodKey?: string | null;
    dueDate?: string | null;
  }) =>
    invoke<DeclarationDossier>("prepare_social_dossier", {
      periodKey: input?.periodKey ?? null,
      dueDate: input?.dueDate ?? null,
    }),
  refreshSocialDossier: (periodKey: string) =>
    invoke<DeclarationDossier>("refresh_social_dossier", { periodKey }),
  ensureClosingDossiers: () =>
    invoke<DeclarationDossier[]>("ensure_closing_dossiers"),
  prepareClosingDossier: (input?: {
    periodKey?: string | null;
    dueDate?: string | null;
  }) =>
    invoke<DeclarationDossier>("prepare_closing_dossier", {
      periodKey: input?.periodKey ?? null,
      dueDate: input?.dueDate ?? null,
    }),
  refreshClosingDossier: (periodKey: string) =>
    invoke<DeclarationDossier>("refresh_closing_dossier", { periodKey }),
  ensureEinvoiceDossiers: () =>
    invoke<DeclarationDossier[]>("ensure_einvoice_dossiers"),
  prepareEinvoiceDossier: (input?: {
    periodKey?: string | null;
    dueDate?: string | null;
  }) =>
    invoke<DeclarationDossier>("prepare_einvoice_dossier", {
      periodKey: input?.periodKey ?? null,
      dueDate: input?.dueDate ?? null,
    }),
  refreshEinvoiceDossier: (periodKey: string) =>
    invoke<DeclarationDossier>("refresh_einvoice_dossier", { periodKey }),
  ensureIsDossiers: () => invoke<DeclarationDossier[]>("ensure_is_dossiers"),
  prepareIsDossier: (input?: {
    periodKey?: string | null;
    dueDate?: string | null;
  }) =>
    invoke<DeclarationDossier>("prepare_is_dossier", {
      periodKey: input?.periodKey ?? null,
      dueDate: input?.dueDate ?? null,
    }),
  refreshIsDossier: (periodKey: string) =>
    invoke<DeclarationDossier>("refresh_is_dossier", { periodKey }),
  ensureLiasseDossiers: () =>
    invoke<DeclarationDossier[]>("ensure_liasse_dossiers"),
  prepareLiasseDossier: (input?: {
    periodKey?: string | null;
    dueDate?: string | null;
  }) =>
    invoke<DeclarationDossier>("prepare_liasse_dossier", {
      periodKey: input?.periodKey ?? null,
      dueDate: input?.dueDate ?? null,
    }),
  refreshLiasseDossier: (periodKey: string) =>
    invoke<DeclarationDossier>("refresh_liasse_dossier", { periodKey }),
  ensureCfeDossiers: () => invoke<DeclarationDossier[]>("ensure_cfe_dossiers"),
  prepareCfeDossier: (input?: {
    periodKey?: string | null;
    dueDate?: string | null;
  }) =>
    invoke<DeclarationDossier>("prepare_cfe_dossier", {
      periodKey: input?.periodKey ?? null,
      dueDate: input?.dueDate ?? null,
    }),
  refreshCfeDossier: (periodKey: string) =>
    invoke<DeclarationDossier>("refresh_cfe_dossier", { periodKey }),
  ensureCvaeDossiers: () =>
    invoke<DeclarationDossier[]>("ensure_cvae_dossiers"),
  prepareCvaeDossier: (input?: {
    periodKey?: string | null;
    dueDate?: string | null;
  }) =>
    invoke<DeclarationDossier>("prepare_cvae_dossier", {
      periodKey: input?.periodKey ?? null,
      dueDate: input?.dueDate ?? null,
    }),
  refreshCvaeDossier: (periodKey: string) =>
    invoke<DeclarationDossier>("refresh_cvae_dossier", { periodKey }),

  listBankMatchCandidates: () =>
    invoke<BankMatchCandidate[]>("list_bank_match_candidates"),
  applyBankMatch: (
    documentImportId: number,
    invoiceId: number,
    movementIndex?: number | null,
  ) =>
    invoke<BankMatchResult>("apply_bank_match", {
      documentImportId,
      invoiceId,
      movementIndex: movementIndex ?? null,
    }),
  listPendingBankMovements: () =>
    invoke<BankPendingMovement[]>("list_pending_bank_movements"),
  ignoreBankMovement: (
    documentImportId: number,
    movementIndex: number,
    reason?: string | null,
  ) =>
    invoke<BankIgnoreResult>("ignore_bank_movement", {
      documentImportId,
      movementIndex,
      reason: reason ?? null,
    }),
  restoreBankMovement: (documentImportId: number, movementIndex: number) =>
    invoke<BankIgnoreResult>("restore_bank_movement", {
      documentImportId,
      movementIndex,
    }),
  bankReconciliationSnapshot: () =>
    invoke<BankReconciliationSnapshot>("bank_reconciliation_snapshot"),
  listBankBalanceEcarts: () =>
    invoke<BankBalanceEcart[]>("list_bank_balance_ecarts"),
  listSepaRuns: () => invoke<SepaOutboundRun[]>("list_sepa_runs"),
  listSepaPayablesHint: () =>
    invoke<Record<string, unknown>[]>("list_sepa_payables_hint"),
  exportSepaCreditTransfer: (input: SepaExportInput) =>
    invoke<SepaOutboundRun>("export_sepa_credit_transfer", { input }),

  listL4Delegations: () => invoke<L4Delegation[]>("list_l4_delegations"),
  l4DelegationStatus: (channel: string, kind: string) =>
    invoke<L4DelegationStatus>("l4_delegation_status", { channel, kind }),
  enableL4Delegation: (input: L4DelegationOptInInput) =>
    invoke<L4Delegation>("enable_l4_delegation", { input }),
  disableL4Delegation: (channel: string, kind: string) =>
    invoke<L4DelegationStatus>("disable_l4_delegation", { channel, kind }),
  listL4ValidatingJournal: (channel?: string | null) =>
    invoke<OrganismSendJournalEntry[]>("list_l4_validating_journal", {
      channel: channel ?? null,
    }),
  updateL4Policies: (input: L4PolicyUpdateInput) =>
    invoke<L4Delegation>("update_l4_policies", { input }),
  listL4MonthlyReview: (yearMonth?: string | null) =>
    invoke<L4MonthlyReview>("list_l4_monthly_review", {
      yearMonth: yearMonth ?? null,
    }),
  ackL4MonthlyReview: (yearMonth: string, hitlConfirmed: boolean) =>
    invoke<L4MonthlyReview>("ack_l4_monthly_review", {
      yearMonth,
      hitlConfirmed,
    }),

  hectorRecheckImports: () =>
    invoke<ProposalInbox>("hector_recheck_imports"),
  getBrainSettings: () => invoke<BrainSettings>("get_brain_settings"),
  setBrainSettings: (input: BrainSettingsInput) =>
    invoke<BrainSettings>("set_brain_settings", { input }),
  detectAnthropicCliCredentials: () =>
    invoke<AnthropicCliDetectResult>("detect_anthropic_cli_credentials"),
  startAnthropicCliLogin: () =>
    invoke<AnthropicCliLoginLaunchResult>("start_anthropic_cli_login"),
  importAnthropicCliCredentials: (confirmed: boolean) =>
    invoke<AnthropicCliImportResult>("import_anthropic_cli_credentials", {
      confirmed,
    }),
  getBrainContext: () => invoke<BrainWorkspaceContext>("get_brain_context"),
  listBrainMessages: (limit?: number | null) =>
    invoke<BrainMessage[]>("list_brain_messages", { limit: limit ?? null }),
  clearBrainMessages: () => invoke<void>("clear_brain_messages"),
  sendBrainMessage: (content: string, mode?: string | null) =>
    invoke<BrainChatResult>("send_brain_message", {
      content,
      mode: mode ?? "text",
    }),
};
