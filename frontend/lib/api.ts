"use client";

/** API client with session cookies + CSRF handling. */

function getCookie(name: string): string {
  if (typeof document === "undefined") return "";
  const m = document.cookie.match(new RegExp(`(?:^|; )${name}=([^;]*)`));
  return m ? decodeURIComponent(m[1]) : "";
}

export class ApiError extends Error {
  status: number;
  constructor(status: number, message: string) {
    super(message);
    this.status = status;
  }
}

// Spec 6.6 mandates this Persian copy; api.ts has no locale context, so it is
// hard-coded here (the banner itself is translated via i18n).
const NETWORK_ERROR = "اتصال به سرور برقرار نشد. چند لحظه بعد دوباره تلاش کنید.";
const SERVER_ERROR = "خطای داخلی سرور — لاگ برنامه را ببینید";

/** The server's own sentence, when it sent one (`{ "error": "…" }`). */
function serverSentence(data: unknown): string | null {
  if (
    typeof data === "object" &&
    data !== null &&
    typeof (data as { error?: unknown }).error === "string"
  ) {
    return (data as { error: string }).error;
  }
  return null;
}

/** The old `k: v · k: v` rendering, or null when there is nothing to show. */
function joinedDetail(data: unknown): string | null {
  if (typeof data !== "object" || data === null) {
    return data == null ? null : String(data);
  }
  return (
    Object.entries(data)
      .map(([k, v]) => `${k}: ${Array.isArray(v) ? v.join(", ") : v}`)
      .join(" · ") || null
  );
}

async function request<T>(
  path: string,
  options: RequestInit & { json?: unknown } = {},
): Promise<T> {
  // Routes are registered without trailing slashes (the dev proxy strips
  // them anyway); normalizing keeps direct-backend usage consistent too.
  const normalized =
    path.length > 1 && path.endsWith("/") ? path.slice(0, -1) : path;
  const { json, ...rest } = options;
  const headers: Record<string, string> = {
    ...(rest.headers as Record<string, string>),
  };
  if (json !== undefined) headers["Content-Type"] = "application/json";
  const method = (rest.method ?? "GET").toUpperCase();
  if (method !== "GET" && method !== "HEAD") {
    const token = getCookie("csrftoken");
    if (token) headers["X-CSRFToken"] = token;
  }

  let res: Response;
  try {
    res = await fetch(normalized, {
      ...rest,
      method,
      headers,
      credentials: "include",
      body: json !== undefined ? JSON.stringify(json) : rest.body,
    });
  } catch {
    throw new ApiError(0, NETWORK_ERROR);
  }

  if (!res.ok) {
    let detail = `${res.status} ${res.statusText}`;
    try {
      const data = await res.json();
      detail = serverSentence(data) ?? joinedDetail(data) ?? detail;
    } catch {
      if (res.status >= 500) detail = SERVER_ERROR;
    }
    throw new ApiError(res.status, detail);
  }
  // 204 No Content (e.g. DRF DELETE) has an empty body — nothing to parse.
  if (res.status === 204) return undefined as T;
  return res.json() as Promise<T>;
}

export const api = {
  get: <T>(path: string) => request<T>(path),
  post: <T>(path: string, json?: unknown) =>
    request<T>(path, { method: "POST", json }),
  patch: <T>(path: string, json?: unknown) =>
    request<T>(path, { method: "PATCH", json }),
  put: <T>(path: string, json?: unknown) =>
    request<T>(path, { method: "PUT", json }),
  delete: <T>(path: string) => request<T>(path, { method: "DELETE" }),

  uploadForm: async <T>(path: string, form: FormData): Promise<T> => {
    const token = getCookie("csrftoken");
    const normalized =
      path.length > 1 && path.endsWith("/") ? path.slice(0, -1) : path;
    let res: Response;
    try {
      res = await fetch(normalized, {
        method: "POST",
        credentials: "include",
        headers: {
          ...(token ? { "X-CSRFToken": token } : {}),
        },
        body: form,
      });
    } catch {
      throw new ApiError(0, NETWORK_ERROR);
    }
    if (!res.ok) {
      let detail = `${res.status} ${res.statusText}`;
      const text = await res.text();
      try {
        const data = JSON.parse(text);
        detail = serverSentence(data) ?? joinedDetail(data) ?? detail;
      } catch {
        if (res.status >= 500) detail = SERVER_ERROR;
        else if (text) detail = `${detail} — ${text.slice(0, 300)}`;
      }
      throw new ApiError(res.status, detail);
    }
    return res.json() as Promise<T>;
  },
};
