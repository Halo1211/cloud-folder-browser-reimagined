/** Tracks credential dialogs by backend request ID and closes only canceled requests. */
export class CredentialDialogLifecycle {
  private readonly dialogs = new Map<string, () => void>();
  private readonly canceledBeforeOpen = new Set<string>();

  open(requestId: string, createDismiss: () => () => void): boolean {
    if (this.canceledBeforeOpen.delete(requestId)) return false;
    this.dialogs.set(requestId, createDismiss());
    return true;
  }

  cancel(requestId: string): void {
    const dismiss = this.dialogs.get(requestId);
    if (dismiss === undefined) {
      this.canceledBeforeOpen.add(requestId);
      return;
    }

    this.dialogs.delete(requestId);
    dismiss();
  }

  complete(requestId: string): void {
    this.dialogs.delete(requestId);
  }

  registeredCount(): number {
    return this.dialogs.size;
  }
}
