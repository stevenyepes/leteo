/**
 * Copies `text` with the DOM Async Clipboard API — not Tauri — and resolves `true`
 * once it is written. It resolves `false`, and never throws, when the API is absent
 * or rejects the write.
 *
 * Whether WebKitGTK allows the write in the app is unverified (wry leaves clipboard
 * access off by default), so a caller must keep the text selectable by hand.
 */
export async function copyText(text: string): Promise<boolean> {
  if (!navigator.clipboard?.writeText) return false;
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    return false;
  }
}
