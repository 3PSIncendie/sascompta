import { useEffect, useMemo, useState } from "react";
import { api } from "../lib/api";
import { formatEuros } from "../lib/money";
import { organismActionLabel } from "../lib/organismSend";
import { isTauriRuntime } from "../lib/updater";
import type { L4MonthlyReview } from "../lib/types";

const PREVIEW =
  typeof window !== "undefined" &&
  new URLSearchParams(window.location.search).has("preview");

function ymShift(ym: string, delta: number): string {
  const [ys, ms] = ym.split("-");
  let y = Number(ys);
  let m = Number(ms) + delta;
  while (m < 1) {
    m += 12;
    y -= 1;
  }
  while (m > 12) {
    m -= 12;
    y += 1;
  }
  return `${y.toString().padStart(4, "0")}-${m.toString().padStart(2, "0")}`;
}

function currentYmLocal(): string {
  const d = new Date();
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}`;
}

/**
 * Revue mensuelle L4 — « ce que j’ai fait en ton nom » (Phase F3).
 */
export function L4MonthlyReviewPanel() {
  const [ym, setYm] = useState(currentYmLocal);
  const [review, setReview] = useState<L4MonthlyReview | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  async function load(month = ym) {
    setError(null);
    if (PREVIEW || !isTauriRuntime()) {
      setReview({
        yearMonth: month,
        actions: [],
        totalNetCents: 0,
        reviewAcked: false,
        previousMonthPending: false,
        notes: "Aperçu — revue L4 en bureau.",
      });
      setLoading(false);
      return;
    }
    setLoading(true);
    try {
      setReview(await api.listL4MonthlyReview(month));
    } catch (e) {
      setError(String(e));
      setReview(null);
    } finally {
      setLoading(false);
    }
  }

  useEffect(() => {
    void load(ym);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [ym]);

  const submits = useMemo(
    () =>
      review?.actions.filter((a) => a.action === "l4_delegated_submit") ?? [],
    [review],
  );

  return (
    <div className="l4-monthly-review">
      <header className="page-head" style={{ marginBottom: "0.5rem" }}>
        <div>
          <h2 className="section-title" style={{ margin: 0 }}>
            Revue L4 — ce que j’ai fait en ton nom
          </h2>
          <p className="muted small">
            Envois CA3 délégués du mois. Ack HITL optionnel (ne bloque pas
            l’auto). Plafonds dans Ma SAS.
          </p>
        </div>
        <div className="btn-row">
          <button
            type="button"
            className="ghost"
            onClick={() => setYm((m) => ymShift(m, -1))}
          >
            Mois −
          </button>
          <strong>{ym}</strong>
          <button
            type="button"
            className="ghost"
            onClick={() => setYm((m) => ymShift(m, 1))}
          >
            Mois +
          </button>
        </div>
      </header>
      {error && <p className="error-banner">{error}</p>}
      {review?.previousMonthPending && (
        <p className="ok-banner" role="status">
          Mois précédent à relire — passez à « Mois − » puis marquez comme lu.
        </p>
      )}
      {loading && !review ? (
        <p className="muted">Chargement de la revue L4…</p>
      ) : (
        <>
          <p className="muted small">
            {submits.length} envoi(s) délégué(s) · total net{" "}
            {formatEuros(review?.totalNetCents ?? 0)}
            {review?.reviewAcked ? " · revue lue" : ""}
          </p>
          {submits.length === 0 ? (
            <p className="muted">Aucun envoi L4 ce mois-ci.</p>
          ) : (
            <ul className="plain-list">
              {review!.actions.slice(0, 12).map((a) => (
                <li key={a.journalId}>
                  #{a.journalId} · {organismActionLabel(a.action)} ·{" "}
                  {a.periodKey ?? "—"} ·{" "}
                  {a.netCents != null ? formatEuros(a.netCents) : "—"} ·{" "}
                  {a.status} · {a.createdAt.slice(0, 10)}
                </li>
              ))}
            </ul>
          )}
          <div className="btn-row" style={{ marginTop: "0.5rem" }}>
            <button
              type="button"
              className="ghost"
              disabled={loading}
              onClick={() => void load()}
            >
              Rafraîchir
            </button>
            <button
              type="button"
              className="primary"
              disabled={busy || !!review?.reviewAcked}
              onClick={() => {
                void (async () => {
                  setBusy(true);
                  setError(null);
                  try {
                    if (PREVIEW || !isTauriRuntime()) {
                      setReview((r) =>
                        r ? { ...r, reviewAcked: true } : r,
                      );
                      return;
                    }
                    setReview(await api.ackL4MonthlyReview(ym, true));
                  } catch (e) {
                    setError(String(e));
                  } finally {
                    setBusy(false);
                  }
                })();
              }}
            >
              J’ai lu cette revue
            </button>
          </div>
        </>
      )}
    </div>
  );
}
