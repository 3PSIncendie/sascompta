import { useEffect, useMemo, useState } from "react";
import { api } from "../lib/api";
import type { DocumentImport } from "../lib/documentImport";
import { isTauriRuntime } from "../lib/updater";

type Props = {
  doc: DocumentImport;
  /** Mode aperçu navigateur (`?preview`) — pas de lecture fichier locale. */
  previewMode?: boolean;
};

function isImageMime(mime: string | null | undefined, fileName: string): boolean {
  const m = (mime || "").toLowerCase();
  if (m.startsWith("image/")) return true;
  return /\.(png|jpe?g|webp|gif|tif{1,2})$/i.test(fileName);
}

function isPdfMime(mime: string | null | undefined, fileName: string): boolean {
  const m = (mime || "").toLowerCase();
  if (m.includes("pdf")) return true;
  return /\.pdf$/i.test(fileName);
}

/**
 * Aperçu PDF / image de la pièce importée — nécessaire pour corriger date,
 * tiers et montants à la revue.
 */
export function ImportDocumentPreview({ doc, previewMode }: Props) {
  const [url, setUrl] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const kind = useMemo(() => {
    if (isPdfMime(doc.mimeType, doc.sourceFileName)) return "pdf" as const;
    if (isImageMime(doc.mimeType, doc.sourceFileName)) return "image" as const;
    return "other" as const;
  }, [doc.mimeType, doc.sourceFileName]);

  useEffect(() => {
    let revoked: string | null = null;
    let cancelled = false;

    async function load() {
      setError(null);
      setUrl(null);
      if (previewMode || !isTauriRuntime()) {
        return;
      }
      setBusy(true);
      try {
        const data = await api.readDocumentImportFile(doc.id);
        if (cancelled) return;
        const binary = atob(data.base64);
        const bytes = new Uint8Array(binary.length);
        for (let i = 0; i < binary.length; i += 1) {
          bytes[i] = binary.charCodeAt(i);
        }
        const blob = new Blob([bytes], {
          type: data.mimeType || "application/octet-stream",
        });
        const objectUrl = URL.createObjectURL(blob);
        revoked = objectUrl;
        setUrl(objectUrl);
      } catch (e) {
        if (!cancelled) setError(String(e));
      } finally {
        if (!cancelled) setBusy(false);
      }
    }

    void load();
    return () => {
      cancelled = true;
      if (revoked) URL.revokeObjectURL(revoked);
    };
  }, [doc.id, previewMode]);

  return (
    <aside className="import-doc-preview" aria-label="Aperçu du document importé">
      <header className="import-doc-preview-head">
        <strong>Document</strong>
        <span className="muted tiny" title={doc.sourceFileName}>
          {doc.sourceFileName}
        </span>
      </header>
      <div className="import-doc-preview-frame">
        {previewMode || !isTauriRuntime() ? (
          <div className="import-doc-preview-placeholder">
            <p>
              Aperçu {kind === "pdf" ? "PDF" : kind === "image" ? "image" : "fichier"} —
              disponible dans l’app desktop.
            </p>
            <p className="muted tiny">
              Ouvrez SasCompta desktop pour afficher la pièce à côté des champs
              éditables.
            </p>
          </div>
        ) : busy ? (
          <p className="muted import-doc-preview-placeholder">Chargement de l’aperçu…</p>
        ) : error ? (
          <p className="error import-doc-preview-placeholder">{error}</p>
        ) : url && kind === "pdf" ? (
          <iframe
            className="import-doc-preview-embed"
            title={`Aperçu PDF ${doc.sourceFileName}`}
            src={url}
          />
        ) : url && kind === "image" ? (
          <img
            className="import-doc-preview-image"
            src={url}
            alt={`Pièce ${doc.sourceFileName}`}
          />
        ) : url ? (
          <div className="import-doc-preview-placeholder">
            <p>Type non prévisualisable ({doc.mimeType || "inconnu"}).</p>
            <a className="linkish" href={url} download={doc.sourceFileName}>
              Télécharger le fichier
            </a>
          </div>
        ) : (
          <p className="muted import-doc-preview-placeholder">
            Aucun aperçu disponible.
          </p>
        )}
      </div>
    </aside>
  );
}
