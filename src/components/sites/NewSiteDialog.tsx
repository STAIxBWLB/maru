import { X } from "lucide-react";
import { useEffect, useState } from "react";
import { useTranslation } from "../../lib/i18n";
import { ACON_RESIDENT_CONNECTION, ACON_SITE_LAUNCH, newSiteId, normalizeSiteUrl, type ExternalUiOpenPolicy, type SiteEntry } from "../../lib/sites";
import { LEGACY_ACON_SITE_LAUNCH, LOCAL_CONSOLE_PLACEHOLDER_URL } from "../../lib/siteLaunch";
import { Button } from "../ui/Button";
import {
  DialogSurface,
  DialogSurfaceClose,
  DialogSurfaceTitle,
} from "../ui/DialogSurface";

interface NewSiteDialogProps {
  open: boolean;
  /** null → create mode; SiteEntry → edit mode. */
  initial: SiteEntry | null;
  nextOrder: number;
  onClose: () => void;
  onSave: (entry: SiteEntry) => void;
}

export function NewSiteDialog({ open, initial, nextOrder, onClose, onSave }: NewSiteDialogProps) {
  const { t } = useTranslation();
  const [label, setLabel] = useState("");
  const [url, setUrl] = useState("");
  const [category, setCategory] = useState("");
  const [devUrl, setDevUrl] = useState("");
  const [localPath, setLocalPath] = useState("");
  const [notes, setNotes] = useState("");
  const [launch, setLaunch] = useState<string | null>(null);
  const [openPolicy, setOpenPolicy] = useState<ExternalUiOpenPolicy>("embedded");
  const fixedConnection = initial?.connection?.kind === "managed-launcher"
    || (initial?.connection?.kind === "resident-loopback" && (initial.providerKey !== "family:acon" || !initial.launch));
  const [error, setError] = useState<string | null>(null);

  // Re-seed fields whenever the dialog (re)opens for a different target.
  useEffect(() => {
    if (!open) return;
    setOpenPolicy(initial?.openPolicy ?? "embedded");
    setLabel(initial?.label ?? "");
    setUrl(initial?.url ?? "");
    setCategory(initial?.category ?? "");
    setDevUrl(initial?.devUrl ?? "");
    setLocalPath(initial?.localPath ?? "");
    setNotes(initial?.notes ?? "");
    const storedLaunch = initial?.launch?.trim() ?? null;
    setLaunch(storedLaunch === LEGACY_ACON_SITE_LAUNCH ? ACON_SITE_LAUNCH : storedLaunch);
    setError(null);
  }, [open, initial]);

  const submit = () => {
    if (!label.trim()) {
      setError(t("sites.dialog.labelRequired"));
      return;
    }
    if (launch !== null && launch !== ACON_SITE_LAUNCH) { setError(t("sites.dialog.launchInvalid")); return; }
    const normalizedUrl = url.trim() ? normalizeSiteUrl(url) : (launch ? LOCAL_CONSOLE_PLACEHOLDER_URL : null);
    if (!normalizedUrl) {
      setError(t("sites.dialog.urlInvalid"));
      return;
    }
    const normalizedDevUrl = devUrl.trim() ? normalizeSiteUrl(devUrl) : null;
    if (devUrl.trim() && !normalizedDevUrl) {
      setError(t("sites.dialog.urlInvalid"));
      return;
    }
    const connection = fixedConnection ? initial?.connection
      : launch ? (initial?.connection?.kind === "resident-loopback" ? initial.connection : ACON_RESIDENT_CONNECTION)
      : {
          kind: "static-url" as const,
          url: normalizedUrl,
          devUrl: normalizedDevUrl,
          ...(initial?.connection?.kind === "static-url" && initial.connection.preferDev && normalizedDevUrl
            ? { preferDev: true } : {}),
        };
    onSave({
      ...initial,
      id: initial?.id ?? newSiteId(),
      label: label.trim(),
      url: normalizedUrl,
      category: category.trim() || null,
      favicon: initial?.favicon ?? null,
      localPath: localPath.trim() || null,
      devUrl: normalizedDevUrl,
      order: initial?.order ?? nextOrder,
      createdAt: initial?.createdAt ?? new Date().toISOString(),
      lastUsedAt: initial?.lastUsedAt ?? null,
      notes: notes.trim() || null,
      connection,
      openPolicy,
      launch: fixedConnection ? initial?.launch ?? undefined : launch
        ?? (initial?.launch != null || initial?.connection?.kind === "resident-loopback" ? null : undefined),
    });
    onClose();
  };

  return (
    <DialogSurface
      open={open}
      onOpenChange={(nextOpen) => {
        if (!nextOpen) onClose();
      }}
      className="site-dialog task-new-dialog"
    >
        <header>
          <div>
            <DialogSurfaceTitle>
              {initial ? t("sites.dialog.edit.title") : t("sites.dialog.new.title")}
            </DialogSurfaceTitle>
            <p>
              {initial
                ? t("sites.dialog.edit.description")
                : t("sites.dialog.new.description")}
            </p>
          </div>
          <DialogSurfaceClose>
            <button
              type="button"
              className="icon-button"
              title={t("app.close")}
              aria-label={t("app.close")}
            >
              <X size={16} />
            </button>
          </DialogSurfaceClose>
        </header>
        {error ? <div className="inbox-error">{error}</div> : null}
        <div className="settings-form">
          <label className="field">
            <span>{t("sites.dialog.field.label")}</span>
            <input value={label} onChange={(event) => setLabel(event.target.value)} autoFocus />
          </label>
          {!fixedConnection && <label className="field">
            <span>{t("sites.dialog.field.launch")}</span>
            <select value={launch ?? ""} onChange={(event) => {
              setLaunch(event.target.value || null);
              if (event.target.value) setOpenPolicy("embedded");
            }}>
              <option value="">{t("sites.dialog.launch.manual")}</option>
              <option value={ACON_SITE_LAUNCH}>{t("sites.dialog.launch.acon")}</option>
              {launch !== null && launch !== ACON_SITE_LAUNCH ? <option value={launch} disabled>{t("sites.dialog.launchInvalid")}</option> : null}
            </select>
          </label>}
          <label className="field">
            <span>{t("sites.dialog.field.openPolicy")}</span>
            <select value={openPolicy} onChange={(event) => setOpenPolicy(event.target.value as ExternalUiOpenPolicy)}>
              <option value="embedded">{t("sites.policy.embedded")}</option>
              <option value="system-browser" disabled={(Boolean(launch) && !fixedConnection) || initial?.connection?.kind === "managed-launcher"}>{t("sites.policy.system-browser")}</option>
              <option value="safari-passkey" disabled={(Boolean(launch) && !fixedConnection) || initial?.connection?.kind === "managed-launcher"}>{t("sites.policy.safari-passkey")}</option>
            </select>
          </label>
          <label className="field">
            <span>{t("sites.dialog.field.url")}</span>
            <input
              value={url}
              readOnly={fixedConnection}
              onChange={(event) => setUrl(event.target.value)}
              placeholder={launch ? t("sites.dialog.launch.urlOptional") : "https://example.com"}
              inputMode="url"
            />
          </label>
          <div className="settings-grid two">
            <label className="field">
              <span>{t("sites.dialog.field.category")}</span>
              <input value={category} onChange={(event) => setCategory(event.target.value)} />
            </label>
            <label className="field">
              <span>{t("sites.dialog.field.devUrl")}</span>
              <input
                value={devUrl}
                readOnly={fixedConnection || Boolean(launch)}
                onChange={(event) => setDevUrl(event.target.value)}
                placeholder="http://localhost:4321"
                inputMode="url"
              />
            </label>
          </div>
          <label className="field">
            <span>{t("sites.dialog.field.localPath")}</span>
            <input value={localPath} onChange={(event) => setLocalPath(event.target.value)} />
          </label>
          <label className="field">
            <span>{t("sites.dialog.field.notes")}</span>
            <input value={notes} onChange={(event) => setNotes(event.target.value)} />
          </label>
        </div>
        <footer>
          <Button size="sm" variant="ghost" onClick={onClose}>
            {t("dialog.cancel")}
          </Button>
          <Button size="sm" variant="primary" onClick={submit}>
            {initial ? t("sites.dialog.save") : t("sites.dialog.create")}
          </Button>
        </footer>
    </DialogSurface>
  );
}
