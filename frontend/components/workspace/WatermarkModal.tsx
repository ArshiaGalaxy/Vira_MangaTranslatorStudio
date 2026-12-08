"use client";

import { useEffect, useRef, useState, type CSSProperties } from "react";
import { FileImage, LoaderCircle, Stamp, Trash2 } from "lucide-react";
import { Modal } from "@/components/ui";
import { api } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { Page, WATERMARK_POSITIONS, WatermarkPosition } from "@/lib/types";

/* ── Watermark modal ───────────────────────────────────────────────────
   Per-page stamp (image + one of the nine grid cells) plus the
   project-level "also stamp cleaned pages" toggle. The image is uploaded
   as soon as it is picked; Apply / Remove / the toggle each hit the API
   immediately and the parent refetches the project so the preview
   (and the clean ZIP on the next export) reflects the change. */

const ACCEPT = "image/png,image/jpeg,image/webp,image/gif,image/bmp";

const POSITION_KEYS = {
  "top-left": "ws.posTopLeft",
  "top-center": "ws.posTopCenter",
  "top-right": "ws.posTopRight",
  "mid-left": "ws.posMidLeft",
  center: "ws.posCenter",
  "mid-right": "ws.posMidRight",
  "bottom-left": "ws.posBottomLeft",
  "bottom-center": "ws.posBottomCenter",
  "bottom-right": "ws.posBottomRight",
} as const satisfies Record<WatermarkPosition, string>;

/** Physical grid placement for a picker cell. The grid auto-flows
    right-to-left under dir="rtl", which made the clicked corner differ from
    the stored value — so every cell is placed explicitly from its value. */
function gridPlace(position: WatermarkPosition): CSSProperties {
  const [row = "center", col = "center"] = position.split("-");
  return {
    gridRow: row === "top" ? 1 : row === "bottom" ? 3 : 2,
    gridColumn: col === "left" ? 1 : col === "right" ? 3 : 2,
  };
}

/** Park the little dot in the corner its cell stands for — physical CSS
    only (logical start/end would flip under dir="rtl"; the block axis is
    unaffected, so start/end stay fine for rows). */
function dotAlign(position: WatermarkPosition): CSSProperties {
  const [row = "center", col = "center"] = position.split("-");
  return {
    justifySelf:
      col === "left" ? "left" : col === "right" ? "right" : "center",
    alignSelf:
      row === "top" ? "start" : row === "bottom" ? "end" : "center",
  };
}

export function WatermarkModal({
  projectId,
  page,
  onCleaned,
  onClose,
  onSaved,
}: {
  projectId: string;
  page: Page | null;
  onCleaned: boolean;
  onClose: () => void;
  /** Refetch the project so the canvas preview picks the change up. */
  onSaved: () => void;
}) {
  const { t } = useI18n();
  const inputRef = useRef<HTMLInputElement>(null);

  const [image, setImage] = useState(page?.watermark_image_url ?? "");
  const [position, setPosition] = useState<WatermarkPosition>(
    (page?.watermark_position as WatermarkPosition) ?? "bottom-right",
  );
  // Local preview of the file just picked (replaced by the stored URL).
  const [preview, setPreview] = useState<string>("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(
    () => () => {
      if (preview) URL.revokeObjectURL(preview);
    },
    [preview],
  );

  // Keep the modal in step with the page underneath it. The workspace's
  // arrow-key handler has no modal guard, so ArrowLeft/Right can change
  // `selectedPage` while this is open — without a resync "Apply to this
  // page" would write page A's stamp onto page B.
  useEffect(() => {
    setImage(page?.watermark_image_url ?? "");
    setPosition((page?.watermark_position as WatermarkPosition) ?? "bottom-right");
    setPreview((old) => {
      if (old) URL.revokeObjectURL(old);
      return "";
    });
  }, [page?.id, page?.watermark_image_url, page?.watermark_position]);

  async function pick(file: File | undefined) {
    if (!file) return;
    setError("");
    const local = URL.createObjectURL(file);
    setPreview((old) => {
      if (old) URL.revokeObjectURL(old);
      return local;
    });
    setBusy(true);
    try {
      const body = new FormData();
      body.append("image", file, file.name);
      const res = await api.uploadForm<{ url: string }>(
        `/api/projects/${projectId}/watermarks`,
        body,
      );
      setImage(res.url);
    } catch (e) {
      // Nothing was stored — drop the blob preview so the thumbnail can't
      // show a file the project doesn't actually have.
      setPreview((old) => {
        if (old) URL.revokeObjectURL(old);
        return "";
      });
      setError(e instanceof Error ? e.message : t("toast.actionFailed"));
    } finally {
      setBusy(false);
    }
  }

  async function post(payload: Record<string, unknown>, close: boolean) {
    setBusy(true);
    setError("");
    try {
      await api.post(`/api/projects/${projectId}/watermark`, payload);
      onSaved();
      if (close) onClose();
    } catch (e) {
      setError(e instanceof Error ? e.message : t("toast.actionFailed"));
    } finally {
      setBusy(false);
    }
  }

  const apply = (pages: "all" | string[]) =>
    post({ pages, image, position }, true);
  // Deliberately project-wide (the button says so): one click cannot wipe a
  // single page's stamp by surprise. Per-page clearing goes through Apply to
  // this page with an empty image.
  const remove = () => {
    if (!window.confirm(t("ws.watermarkRemoveConfirm"))) return;
    post({ pages: "all", image: "" }, true);
  };
  const toggleCleaned = (next: boolean) => post({ on_cleaned: next }, false);

  const shown = preview || image;

  return (
    <Modal
      title={t("ws.watermarkTitle")}
      onClose={() => {
        if (!busy) onClose();
      }}
    >
      <div className="space-y-4">
        <input
          ref={inputRef}
          type="file"
          accept={ACCEPT}
          disabled={busy}
          className="sr-only"
          aria-label={t("ws.watermarkFile")}
          onChange={(e) => {
            void pick(e.target.files?.[0]);
            e.target.value = "";
          }}
        />

        <div className="flex items-center gap-3">
          <button
            type="button"
            onClick={() => inputRef.current?.click()}
            disabled={busy}
            className="btn btn-ghost shrink-0 px-3 py-2 text-sm"
          >
            {busy && !shown ? (
              <LoaderCircle size={15} className="animate-spin" />
            ) : (
              <FileImage size={15} />
            )}
            {t("ws.watermarkFile")}
          </button>

          {shown ? (
            <div className="grid h-16 w-16 shrink-0 place-items-center overflow-hidden rounded-lg border border-line bg-surface2">
              {/* eslint-disable-next-line @next/next/no-img-element */}
              <img
                src={shown}
                alt={t("ws.watermark")}
                className="max-h-full max-w-full object-contain"
              />
            </div>
          ) : (
            <span className="text-xs text-muted">{t("ws.watermarkHint")}</span>
          )}
        </div>

        <div>
          <span className="mb-2 block text-xs font-bold uppercase tracking-wider text-muted">
            {t("ws.watermarkPosition")}
          </span>
          {/* The 3x3 picker is a spatial control: forced LTR so both the
              auto-flow and the explicit grid lines are physical (in RTL the
              first column line sits at the right edge, which is exactly how
              "click bottom-right, store bottom-left" happened). Labels stay
              localized; only the geometry is pinned. */}
          <div
            role="group"
            dir="ltr"
            aria-label={t("ws.watermarkPosition")}
            className="grid w-40 grid-cols-3 gap-1.5"
          >
            {WATERMARK_POSITIONS.map((pos) => {
              const active = position === pos;
              return (
                <button
                  key={pos}
                  type="button"
                  onClick={() => setPosition(pos)}
                  aria-pressed={active}
                  aria-label={t(POSITION_KEYS[pos])}
                  title={t(POSITION_KEYS[pos])}
                  style={gridPlace(pos)}
                  className={`grid h-9 place-items-center rounded-lg border transition-colors ${
                    active
                      ? "border-primary bg-primary/15 text-primary"
                      : "border-line bg-surface2 text-muted hover:border-line-strong"
                  }`}
                >
                  <span
                    style={dotAlign(pos)}
                    className="block h-1.5 w-1.5 rounded-full bg-current"
                  />
                </button>
              );
            })}
          </div>
        </div>

        <label className="flex cursor-pointer items-center gap-2 text-sm">
          <input
            type="checkbox"
            checked={onCleaned}
            disabled={busy}
            onChange={(e) => void toggleCleaned(e.target.checked)}
            className="h-4 w-4"
          />
          <span>{t("ws.watermarkCleaned")}</span>
        </label>

        {error && (
          <p role="alert" className="text-sm text-danger">
            {error}
          </p>
        )}

        <div className="flex flex-wrap justify-end gap-2 border-t border-line pt-3">
          <button
            type="button"
            onClick={() => void remove()}
            disabled={busy}
            className="btn btn-ghost px-3 py-2 text-sm"
          >
            <Trash2 size={14} />
            {t("ws.watermarkRemove")}
          </button>
          <button
            type="button"
            // Empty image = clear this page's stamp (the API accepts it).
            onClick={() => void apply([page?.id ?? ""])}
            disabled={busy || !page}
            className="btn btn-ghost px-3 py-2 text-sm"
          >
            <Stamp size={14} />
            {t("ws.watermarkApplyPage")}
          </button>
          <button
            type="button"
            onClick={() => void apply("all")}
            disabled={busy || !image}
            className="btn btn-primary px-3 py-2 text-sm"
          >
            <Stamp size={14} />
            {t("ws.watermarkApplyAll")}
          </button>
        </div>
      </div>
    </Modal>
  );
}
