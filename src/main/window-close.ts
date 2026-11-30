/**
 * Tracks the close handshake for the main window: the main process holds a close
 * until the renderer has saved open drafts, then the renderer confirms or cancels it.
 *
 * Electron can emit a window's `closed` event after `activate` has already created
 * the next window, so each event names the window it came from and events from a
 * replaced window are ignored instead of resetting the current window's state.
 */
export class WindowCloseState<TWindow> {
  #window: TWindow | undefined;
  #rendererReady = false;
  #confirmed = false;
  #pending = false;

  open(window: TWindow): void {
    this.#window = window;
    this.#rendererReady = false;
    this.#confirmed = false;
    this.#pending = false;
  }

  rendererLoaded(window: TWindow): void {
    if (window === this.#window) this.#rendererReady = true;
  }

  /** Returns false when the event came from a window that has been replaced. */
  rendererGone(window: TWindow): boolean {
    if (window !== this.#window) return false;
    this.#rendererReady = false;
    return true;
  }

  /** Returns true when the close should wait for the renderer to save its drafts. */
  holdClose(window: TWindow): boolean {
    if (window !== this.#window || this.#confirmed || !this.#rendererReady) return false;
    this.#pending = true;
    return true;
  }

  /** Returns false when the event came from a window that has been replaced. */
  closed(window: TWindow): boolean {
    if (window !== this.#window) return false;
    this.#window = undefined;
    this.#rendererReady = false;
    this.#pending = false;
    return true;
  }

  /** Lets the next close go through without asking the renderer. */
  allowClose(): void {
    this.#confirmed = true;
  }

  cancelClose(): void {
    this.#pending = false;
  }

  /** Returns the window to close when a held close is waiting for confirmation. */
  confirmClose(): TWindow | undefined {
    if (!this.#pending || !this.#window) return undefined;
    this.#pending = false;
    this.#confirmed = true;
    return this.#window;
  }
}
