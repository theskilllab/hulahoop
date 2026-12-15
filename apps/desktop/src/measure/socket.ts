/**
 * A live connection that is always up and never says anything new, so the
 * measuring check's screens draw no "connection lost" banner of their own.
 */
export class FakeSocket extends EventTarget {
  static readonly CONNECTING = 0;
  static readonly OPEN = 1;
  static readonly CLOSING = 2;
  static readonly CLOSED = 3;
  readonly CONNECTING = 0;
  readonly OPEN = 1;
  readonly CLOSING = 2;
  readonly CLOSED = 3;
  readyState = 0;
  protocol = "graphql-transport-ws";
  onopen: ((event: Event) => void) | null = null;
  onmessage: ((event: MessageEvent) => void) | null = null;
  onclose: ((event: CloseEvent) => void) | null = null;
  onerror: ((event: Event) => void) | null = null;
  private pinger: ReturnType<typeof setInterval> | undefined;

  constructor(readonly url: string) {
    super();
    setTimeout(() => {
      this.readyState = 1;
      this.onopen?.(new Event("open"));
      // A ping now and then keeps a subscription's "went quiet" timer from firing.
      this.pinger = setInterval(() => this.say({ type: "ping" }), 2_000);
    }, 0);
  }

  private say(message: Record<string, unknown>) {
    this.onmessage?.(new MessageEvent("message", { data: JSON.stringify(message) }));
  }

  send(data: string) {
    const message = JSON.parse(data) as { type: string };
    if (message.type === "connection_init") setTimeout(() => this.say({ type: "connection_ack" }), 0);
  }

  close() {
    clearInterval(this.pinger);
    this.readyState = 3;
    this.onclose?.(new CloseEvent("close", { code: 1000 }));
  }
}
