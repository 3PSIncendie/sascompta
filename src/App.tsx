import { useState } from "react";
import { AppShell } from "./components/AppShell";
import { DeadlineReminders } from "./components/DeadlineReminders";
import { HectorWakeListener } from "./components/HectorWakeListener";
import { UpdateChecker } from "./components/UpdateChecker";
import { WelcomeScreen } from "./screens/WelcomeScreen";
import { HomeScreen } from "./screens/HomeScreen";
import { GuideScreen } from "./screens/GuideScreen";
import { MaSasScreen } from "./screens/MaSasScreen";
import { BrainScreen } from "./screens/BrainScreen";
import { ChartScreen } from "./screens/ChartScreen";
import { JournalsScreen } from "./screens/JournalsScreen";
import { EntriesScreen } from "./screens/EntriesScreen";
import { DocumentImportScreen } from "./screens/DocumentImportScreen";
import { BankScreen } from "./screens/BankScreen";
import { LedgerScreen } from "./screens/LedgerScreen";
import { TaxScreen } from "./screens/TaxScreen";
import { AssetsScreen } from "./screens/AssetsScreen";
import { StatementsScreen } from "./screens/StatementsScreen";
import { ClosingScreen } from "./screens/ClosingScreen";
import { QuotesScreen } from "./screens/QuotesScreen";
import { OrdersScreen } from "./screens/OrdersScreen";
import { InvoicesScreen } from "./screens/InvoicesScreen";
import { RemindersScreen } from "./screens/RemindersScreen";
import { EInvoiceScreen } from "./screens/EInvoiceScreen";
import { EmployeesScreen } from "./screens/EmployeesScreen";
import { LeaveScreen } from "./screens/LeaveScreen";
import { PayrollScreen } from "./screens/PayrollScreen";
import { api } from "./lib/api";
import type { NavId, WorkspaceInfo } from "./lib/types";

const PREVIEW_NAV_IDS: NavId[] = [
  "accueil",
  "guide",
  "cerveau",
  "ma-sas",
  "plan",
  "journaux",
  "ecritures",
  "import-docs",
  "banque",
  "grand-livre",
  "tva",
  "immos",
  "etats",
  "cloture",
  "devis",
  "commandes",
  "factures",
  "relances",
  "einvoice",
  "salaries",
  "conges",
  "paie",
];

/** Aperçu UI navigateur (`?preview` ou `?preview=devis`) — sans backend Tauri. */
function previewWorkspace(): WorkspaceInfo | null {
  if (typeof window === "undefined") return null;
  if (!new URLSearchParams(window.location.search).has("preview")) return null;
  return {
    path: "/preview/demo.sascompta",
    organization: {
      id: 1,
      name: "Atelier Lumière SAS",
      siren: "123456782",
      siret: "12345678200002",
      legalForm: "SAS",
      vatRegime: "reel_mensuel",
      address: "12 rue des Lilas\n75011 Paris",
      capitalCents: 1_000_00,
      email: "contact@atelier-lumiere.fr",
      iban: "FR7616958000014398156414622",
      bic: "QNTOFRP1XXX",
      invoiceBillingNotes:
        "Paiement à 45 jours fin de mois. Pénalités de retard : taux BCE + 10 points.",
      cfeEnabled: false,
      cvaeEnabled: false,
    },
    fiscalYear: {
      id: 1,
      label: "2026",
      startDate: "2026-01-01",
      endDate: "2026-12-31",
      status: "open",
    },
    profile: { id: 1, displayName: "Dirigeant" },
  };
}

function previewNav(): NavId {
  if (typeof window === "undefined") return "accueil";
  const raw = new URLSearchParams(window.location.search).get("preview");
  if (raw && PREVIEW_NAV_IDS.includes(raw as NavId)) return raw as NavId;
  return "accueil";
}

export default function App() {
  const [workspace, setWorkspace] = useState<WorkspaceInfo | null>(
    () => previewWorkspace(),
  );
  const [nav, setNav] = useState<NavId>(() =>
    previewWorkspace() ? previewNav() : "accueil",
  );

  async function handleClose() {
    if (previewWorkspace()) {
      setWorkspace(null);
      setNav("accueil");
      return;
    }
    try {
      await api.closeWorkspace();
    } catch {
      /* ignore */
    }
    setWorkspace(null);
    setNav("accueil");
  }

  function handleOpened(info: WorkspaceInfo) {
    setWorkspace(info);
    setNav("accueil");
  }

  if (!workspace) {
    return (
      <div className="app-shell welcome">
        <UpdateChecker checkOnStartup variant="banner" />
        <WelcomeScreen onOpened={handleOpened} />
      </div>
    );
  }

  return (
    <AppShell
      workspace={workspace}
      nav={nav}
      onNav={setNav}
      onClose={() => void handleClose()}
    >
      <HectorWakeListener
        enabled
        onActivate={() => setNav("cerveau")}
      />
      <UpdateChecker checkOnStartup variant="banner" />
      {nav !== "guide" && (
        <DeadlineReminders
          workspace={workspace}
          variant="banner"
          onNavigate={setNav}
        />
      )}
      {nav === "accueil" && (
        <HomeScreen workspace={workspace} onNavigate={setNav} />
      )}
      {nav === "guide" && (
        <GuideScreen workspace={workspace} onNavigate={setNav} />
      )}
      {nav === "cerveau" && (
        <BrainScreen workspace={workspace} onNavigate={setNav} />
      )}
      {nav === "ma-sas" && (
        <MaSasScreen
          workspace={workspace}
          onWorkspaceChange={setWorkspace}
        />
      )}
      {nav === "plan" && <ChartScreen />}
      {nav === "journaux" && <JournalsScreen />}
      {nav === "ecritures" && <EntriesScreen onNavigate={setNav} />}
      {nav === "import-docs" && (
        <DocumentImportScreen onNavigate={setNav} />
      )}
      {nav === "banque" && (
        <BankScreen organization={workspace.organization} />
      )}
      {nav === "grand-livre" && <LedgerScreen />}
      {nav === "tva" && (
        <TaxScreen organization={workspace.organization} />
      )}
      {nav === "immos" && <AssetsScreen />}
      {nav === "etats" && <StatementsScreen />}
      {nav === "cloture" && workspace && (
        <ClosingScreen
          workspace={workspace}
          onWorkspaceChange={setWorkspace}
        />
      )}
      {nav === "devis" && (
        <QuotesScreen
          organization={workspace.organization}
          onNavigate={setNav}
        />
      )}
      {nav === "commandes" && (
        <OrdersScreen
          organization={workspace.organization}
          onNavigate={setNav}
        />
      )}
      {nav === "factures" && (
        <InvoicesScreen
          organization={workspace.organization}
          fiscalYear={workspace.fiscalYear}
          onOrganizationChange={(organization) =>
            setWorkspace((w) => (w ? { ...w, organization } : w))
          }
          onNavigate={setNav}
        />
      )}
      {nav === "relances" && <RemindersScreen />}
      {nav === "einvoice" && <EInvoiceScreen />}
      {nav === "salaries" && <EmployeesScreen />}
      {nav === "conges" && <LeaveScreen />}
      {nav === "paie" && <PayrollScreen />}
    </AppShell>
  );
}
