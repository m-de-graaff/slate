import { errorMessage } from "../api";

/**
 * The text of an error on the phone's screens. The phone's commands fail with a sentence meant
 * for the person holding it ("Could not pair with the desktop: …"), and the camera with an
 * Error; both are shown as they are. A bare code is not a sentence: it goes through the
 * desktop's table, which ends in "Something went wrong."
 */
export function phoneErrorMessage(e: unknown): string {
  const text = e instanceof Error ? e.message : e;
  if (typeof text === "string" && /\s/.test(text.trim())) return text.trim();
  return errorMessage(text);
}
