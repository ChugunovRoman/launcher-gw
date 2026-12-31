// Machine codes returned by backend commands (plans/launcher/
// engine-distribution-fixes-plan.md §2, §5) and their localization keys.
// The backend returns a bare code (or a text containing it); anything else
// is shown as is.

/// Error codes of commands -> `app.backendErrors.<CODE>`.
export const BACKEND_ERROR_CODES = [
  "STALE_DEV_BUILD",
  "DEV_UPLOAD_TOKEN_REQUIRED",
  "PATCH_REBUILD_GIT_REQUIRED",
  "PATCH_REBUILD_INCOMPLETE",
  "PATCH_REBUILD_STALE",
  "DEV_PATCH_INDEX_MISMATCH",
  "DEV_PATCH_SOURCE_REQUIRED",
  "SNAPSHOT_INVALID_TAG",
  "SNAPSHOT_FULL_GAME_REQUIRED",
  "SNAPSHOT_INCOMPLETE",
  "SNAPSHOT_PYTHON_REQUIRED",
  "SNAPSHOT_FAILED",
  "SNAPSHOT_MISSING",
  "ENGINE_OPERATION_ALREADY_RUNNING",
  "GAME_IS_RUNNING",
  "PACK_OUTPUT_IN_SOURCE",
  "INSTALL_DIR_NOT_EMPTY",
  "RELEASE_CHANGED",
  "VERSION_NOT_DELETABLE",
  "UNPACK_MISSING_PART",
  "UNPACK_HASH_MISMATCH",
  "UNPACK_OVERLAP",
  "REPAIR_PENDING",
  "RELEASE_NO_ASSETS",
  "RELEASE_ASSETS_SHRUNK",
  "INSTALL_SESSION_MISSING",
  "UPLOAD_IN_PROGRESS",
  "UPLOAD_ALREADY_RUNNING",
  "UPLOAD_PROVIDER_CHANGED",
  "UPLOAD_MANIFEST_CHANGED",
  "DOWNLOAD_ALREADY_RUNNING",
  "PATCH_INSTALL_IS_RUNNING",
  "PATCH_INSTALL_ALREADY_RUNNING",
  "VERIFY_IS_RUNNING",
  "ENGINE_NOT_AVAILABLE_FOR_PLATFORM",
  "ENGINE_NOT_SUPPORTED",
  "ENGINE_PUBLISH_ALREADY_RUNNING",
  "ENGINE_BINARY_NOT_FOUND",
  "ENGINE_VERSION_INVALID",
  "USER_CANCELLED",
  "LAUNCHER_MIRROR_ALREADY_RUNNING",
  "LAUNCHER_MIRROR_NEEDS_GITLAB",
] as const;

/// Engine pin warnings of the patch upload / release pack
/// (`patch-upload-stage` code, `PackResult.engineWarnings`) -> `app.engineWarnings.<CODE>`.
export const ENGINE_WARNING_CODES = [
  "ENGINE_NOT_PUBLISHED",
  "ENGINE_NOT_RELEASE_BUILD",
  "ENGINE_PIN_MISMATCH",
  "ENGINE_PIN_MISSING",
  "ENGINE_DETECT_FAILED",
] as const;

type Translate = (key: string, options?: any) => string;

/// Text of an invoke rejection (string, Error or anything else).
export function errorText(e: unknown): string {
  return typeof e === "string" ? e : String((e as any)?.message ?? e);
}

/// The error carries `code` (exact reply or a text containing it).
export function hasErrorCode(e: unknown, code: string): boolean {
  return errorText(e).includes(code);
}

/// Known backend code of an error, or undefined.
export function backendErrorCode(e: unknown): string | undefined {
  const text = errorText(e).trim();
  return BACKEND_ERROR_CODES.find((c) => text === c) ?? BACKEND_ERROR_CODES.find((c) => text.includes(c));
}

/// Localized text of a backend error: the translation of its code, else the raw text.
export function translateBackendError(e: unknown, t: Translate): string {
  const code = backendErrorCode(e);
  if (code === "UNPACK_MISSING_PART" || code === "UNPACK_HASH_MISMATCH" || code === "SNAPSHOT_FAILED" || code === "SNAPSHOT_INCOMPLETE" || code === "SNAPSHOT_MISSING") {
    const detail = errorText(e).split(code + ": ")[1];
    if (detail) return t("app.backendErrors." + code) + " " + detail;
  }
  return code ? t(`app.backendErrors.${code}`) : errorText(e);
}

/// Localized text of an engine pin warning: the translation of its code,
/// else the backend's (English) message.
export function translateEngineWarning(w: { code?: string | null; message?: string | null }, t: Translate): string {
  const code = ENGINE_WARNING_CODES.find((c) => c === w.code);
  return code ? t(`app.engineWarnings.${code}`) : (w.message ?? "");
}

export function isEngineWarningCode(code: string | null | undefined): boolean {
  return !!code && (ENGINE_WARNING_CODES as readonly string[]).includes(code);
}
