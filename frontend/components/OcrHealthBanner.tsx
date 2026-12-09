"use client";

/**
 * OCR engine health strip (spec 6.6).
 *
 * Reads GET /api/ocr-health (the same verdict the launcher writes) and shows
 * a Persian warning with a working Fix button when the engine cannot run.
 * The Fix button drives the launcher's install_ai command through Tauri IPC;
 * in a plain browser (LAN / source mode) the hint replaces the button.
 */

import { useCallback, useEffect, useRef, useState } from "react";
import { AlertTriangle, Loader2, Wrench } from "lucide-react";
import { api } from "@/lib/api";
import { useI18n, type DictKey } from "@/lib/i18n";

interface Health {
  status: string;
  reason?: string | null;
  detail?: string | null;
}

interface AiEventPayload {
  stage?: string;
  progress?: number | null;
  ai?: { comment?: string } | null;
}

interface NoticePayload {
  kind?: string;
}

interface TauriGlobal {
  core: {
    invoke: (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;
  };
  event: {
    listen: <T>(
      name: string,
      cb: (e: { payload: T }) => void,
    ) => Promise<() => void>;
  };
}

function tauriGlobal(): TauriGlobal | undefined {
  return (window as unknown as { __TAURI__?: TauriGlobal }).__TAURI__;
}

function reasonKey(reason?: string | null): DictKey {
  switch (reason) {
    case "not_installed":
      return "ws.ocrHealth.notInstalled";
    case "avx_missing":
      return "ws.ocrHealth.avx";
    case "models_missing":
      return "ws.ocrHealth.models";
    case "python_runtime_missing":
      return "ws.ocrHealth.runtime";
    case "paddle_import_failed":
    case "paddleocr_import_failed":
      return "ws.ocrHealth.broken";
    default:
      return "ws.ocrHealth.unknown";
  }
}

export function OcrHealthBanner() {
  const { t } = useI18n();
  const [health, setHealth] = useState<Health | null>(null);
  const [checking, setChecking] = useState(true);
  const [fixing, setFixing] = useState(false);
  const [fixComment, setFixComment] = useState("");
  const [notice, setNotice] = useState(false);
  const [ipcMissing, setIpcMissing] = useState(false);
  const aiUnlisten = useRef<(() => void) | null>(null);

  const load = useCallback(async () => {
    setChecking(true);
    try {
      setHealth(await api.get<Health>("/api/ocr-health"));
    } catch {
      // api.ts already turned a dead backend into a readable toast.
    } finally {
      setChecking(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  // Restart notice from the launcher's supervision loop (spec 6.8).
  useEffect(() => {
    const tauri = tauriGlobal();
    if (!tauri) return;
    let disposed = false;
    let unlisten: (() => void) | null = null;
    let timer: ReturnType<typeof setTimeout> | null = null;
    tauri.event
      .listen<NoticePayload>("vira://notice", (event) => {
        if (event.payload?.kind !== "backend_restarted") return;
        setNotice(true);
        if (timer) clearTimeout(timer);
        timer = setTimeout(() => setNotice(false), 10_000);
      })
      .then((fn) => {
        if (disposed) fn();
        else unlisten = fn;
      })
      .catch(() => {});
    return () => {
      disposed = true;
      if (timer) clearTimeout(timer);
      unlisten?.();
    };
  }, []);

  // Always release the AI-progress listener, whatever unmounts us.
  useEffect(
    () => () => {
      aiUnlisten.current?.();
      aiUnlisten.current = null;
    },
    [],
  );

  const fix = async () => {
    const tauri = tauriGlobal();
    if (!tauri) {
      setIpcMissing(true);
      return;
    }
    setIpcMissing(false);
    setFixing(true);
    setFixComment("");
    try {
      // Listen first: install_ai starts emitting progress immediately.
      aiUnlisten.current?.();
      aiUnlisten.current = await tauri.event.listen<AiEventPayload>(
        "vira://event",
        (event) => {
          const payload = event.payload;
          if (payload.ai?.comment) setFixComment(payload.ai.comment);
          const done =
            payload.progress === 100 ||
            (payload.stage === "ai_install" && (payload.progress ?? 0) >= 100);
          if (done) {
            aiUnlisten.current?.();
            aiUnlisten.current = null;
            setFixing(false);
            void load();
          }
        },
      );
      await tauri.core.invoke("install_ai", { force: true });
    } catch {
      // Capability denied / IPC unavailable: show the hint, never a dead button.
      aiUnlisten.current?.();
      aiUnlisten.current = null;
      setFixing(false);
      setIpcMissing(true);
    }
  };

  if (health === null) return null;

  const noticeLine = notice ? (
    <span className="text-xs text-muted">{t("ws.ocrHealth.restarted")}</span>
  ) : null;

  if (health.status === "ok") {
    if (!noticeLine) return null;
    return (
      <div className="flex items-center gap-2 border-b border-line bg-panel px-4 py-2">
        <AlertTriangle size={14} className="text-muted" />
        {noticeLine}
      </div>
    );
  }

  const canFix =
    health.reason !== "avx_missing" &&
    health.reason !== "python_runtime_missing";

  return (
    <div
      role="status"
      className="flex flex-wrap items-center gap-x-3 gap-y-2 border-b border-warning/25 bg-warning/10 px-4 py-2 text-sm text-warning"
    >
      <AlertTriangle size={15} className="shrink-0" />
      {checking ? (
        <span className="flex items-center gap-2">
          <Loader2 size={13} className="animate-spin" />
          {t("ws.ocrHealth.checking")}
        </span>
      ) : (
        <>
          <span className="min-w-0">
            {t(reasonKey(health.reason))}
            {health.detail && (
              <span
                className="ms-2 text-xs text-warning/70"
                title={health.detail}
              >
                {health.detail.length > 120
                  ? `${health.detail.slice(0, 119)}…`
                  : health.detail}
              </span>
            )}
          </span>
          {noticeLine}
          {fixing ? (
            <span className="ms-auto flex items-center gap-2 text-xs">
              <Loader2 size={13} className="animate-spin" />
              {fixComment || t("ws.ocrHealth.checking")}
            </span>
          ) : canFix && !ipcMissing ? (
            <button
              onClick={fix}
              className="btn btn-ghost ms-auto h-8 border border-warning/40 px-3 text-xs text-warning"
            >
              <Wrench size={13} />
              {health.reason === "not_installed"
                ? t("ws.ocrHealth.fixInstall")
                : t("ws.ocrHealth.fixRetry")}
            </button>
          ) : (
            <span className="ms-auto text-xs text-muted">
              {t("ws.ocrHealth.hint")}
            </span>
          )}
        </>
      )}
    </div>
  );
}
