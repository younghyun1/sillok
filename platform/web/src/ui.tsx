import { onSettled, type Element as JSXElement } from "solid-js";
import { X, type IconNode } from "lucide";

// Lucide exports trusted SVG primitives. No HTML injection or dynamic remote assets.
export function Icon(props: { name: IconNode; size?: number }) {
  return <svg width={props.size ?? 18} height={props.size ?? 18} viewBox="0 0 24 24"
    fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"
    aria-hidden="true" class="icon" ref={svg => {
      for (const [tag, attributes] of props.name) {
        const shape = document.createElementNS("http://www.w3.org/2000/svg", tag);
        for (const [key, value] of Object.entries(attributes))
          if (value !== undefined) shape.setAttribute(key, String(value));
        svg.append(shape);
      }
    }} />;
}

export function Mark(props: { large?: boolean }) {
  return <span class={["brand", { large: props.large }]}>
    <img src={props.large ? "/brand/sillok-192.png" : "/brand/sillok-64.png"}
      alt="" width={props.large ? 84 : 38} height={props.large ? 84 : 38} />
    <span>Sillok</span>
  </span>;
}

export function Dialog(props: { title: string; close: () => void; children: JSXElement; narrow?: boolean }) {
  let dialog: HTMLDialogElement | undefined;
  onSettled(() => {
    dialog?.showModal();
    dialog?.querySelector<HTMLElement>("[data-initial]")?.focus();
    return () => dialog?.close();
  });
  return <dialog class={["dialog", { narrow: props.narrow }]} aria-label={props.title}
    ref={value => { dialog = value; }} onCancel={e => { e.preventDefault(); props.close(); }}>
    <div class="dialog-top">
      <h2>{props.title}</h2>
      <button class="square" type="button" aria-label="Close" onClick={() => props.close()}><Icon name={X} /></button>
    </div>
    {props.children}
  </dialog>;
}

const codes: Readonly<Record<string, string>> = {
  unlock_expired: "Your trusted unlock ended. Enter your local password to continue.",
  unlock_cleanup: "Could not confirm removal of the trusted unlock. Check site storage before leaving this browser.",
  unlock_unavailable: "This browser could not save a trusted unlock. You’ll need your local password next time.",
  vault_unavailable: "The vault could not be unlocked. Check your password or recovery kit.",
  storage_integrity: "Sillok could not verify all blocks. Keep the original file and try a known backup.",
  invalid_request: "Check the fields and try again.",
  no_storage: "This browser cannot provide a durable, single-writer vault. Open an export in read-only mode.",
  other_tab: "This vault is open in another tab. Lock all tabs, then unlock here.",
  already_exists: "A vault already exists in this browser. Unlock it to continue.",
  save_failed: "The last save was not confirmed. Unlock again to check the last durable revision.",
  backup_required: "Export the current encrypted vault before removing it.",
  busy: "Sillok is busy. Please try again shortly.",
  limit_exceeded: "This operation exceeds the local size limit. Narrow the selection or export a backup.",
  quota: "No space left for an encrypted write. Free space, then unlock to check your last save.",
  verify_archive: "The membership proof did not match. Check the codes over a separate channel.",
  verification_failed: "Sillok could not verify the data. Keep your vault and retry the operation.",
  history_format: "The download was incomplete or out of sequence. Choose Sync now to retry from the last saved change.",
  history_proof: "A downloaded page failed authentication. The page was rejected. Check the archive on another device.",
  history_apply: "The browser could not apply this update. Your saved history is intact. Choose Sync now to retry.",
  work_assignment_conflict: "This invitation contains Work history. Sillok could not safely reassign the archives. Keep both copies and check for drafts or existing Work entries.",
  nonempty_archive: "This archive already has data. Choose a separate private list to keep both.",
  storage_full: "The browser vault reached its size limit. Your last checkpoint is safe. Open the full archive on desktop.",
  store_error: "The browser could not update its local database. Keep your encrypted export and try unlocking again.",
  sign_in_required: "Sign in to the service again. Local changes are saved.",
  service_unavailable: "The sync service is unavailable. Your local changes are queued.",
  stale_stream: "The shared archive changed. Sync and review its latest version first.",
  access_denied: "This account or device does not have permission.",
  account_mismatch: "An existing vault belongs to another account. Use an empty vault to join.",
  unsupported_transport: "WebTransport is unavailable. Choose SSE in settings.",
  read_only: "This export is open in read-only mode.",
  worker_stopped: "The vault closed unexpectedly. Unlock to check the last durable save.",
  permission: "Allow notifications in your browser settings before enabling Web Push.",
  private_channel: "This browser cannot coordinate secure sign-in across tabs.",
  missing_reference: "A category, parent or archive is unavailable. Edit the saved view to repair it.",
  edit_conflict: "A newer edit is available. Reopen this item before saving.",
  conflict: "A newer edit is available. Reopen the item or save a private copy.",
};

export function explain(reason: unknown): string {
  const code = reason instanceof Error ? reason.message : String(reason);
  if (Object.hasOwn(codes, code)) return codes[code] ?? "Please try again.";
  if (/^[A-Z][\w .,':#-]{4,157}\.$/.test(code)) return code;
  return "The operation could not be completed. Review the fields and try again.";
}

export function download(blob: Blob, name: string): void {
  const url = URL.createObjectURL(blob);
  const anchor = document.createElement("a");
  anchor.href = url;
  anchor.download = name;
  anchor.click();
  setTimeout(() => URL.revokeObjectURL(url), 20_000);
}
