import type { ApiError, ApiResult } from "../../types/contracts";

/** Error wrapper retaining the stable backend code for state components. */
export class ApiResponseError extends Error {
  readonly code: ApiError["code"];
  readonly retryable: boolean;

  constructor(error: ApiError) {
    super(error.message);
    this.name = "ApiResponseError";
    this.code = error.code;
    this.retryable = error.retryable;
  }
}

export function unwrapResult<T>(result: ApiResult<T>): T {
  if (!result.ok) throw new ApiResponseError(result.error);
  return result.data;
}

/** Converts IPC failures and unexpected thrown values into useful UI text. */
export function apiErrorLabel(error: unknown): string {
  if (error instanceof Error) {
    const code = "code" in error ? String(error.code) : "";
    return code ? `${code}: ${error.message}` : error.message;
  }
  if (error && typeof error === "object") {
    const value = error as { code?: unknown; message?: unknown };
    const code = typeof value.code === "string" ? value.code : "";
    const message =
      typeof value.message === "string" ? value.message : "Operation failed.";
    return code ? `${code}: ${message}` : message;
  }
  return typeof error === "string" ? error : "Operation failed.";
}
