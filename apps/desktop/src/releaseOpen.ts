/** A release a task asked to open, for the milestones page to answer. */
export interface ReleaseRequest {
  milestoneId: string;
  releaseId: string;
}

let pending: ReleaseRequest | null = null;

/**
 * Asks the milestones page to open a release. The task panel and the page are
 * never on screen together, so the request waits here until the page mounts;
 * a newer request replaces an older one.
 */
export function requestRelease(request: ReleaseRequest): void {
  pending = request;
}

/** Whether a release request is waiting. */
export function releaseWaiting(): boolean {
  return pending !== null;
}

/** The waiting request, handed over once. */
export function takeRequest(): ReleaseRequest | null {
  const request = pending;
  pending = null;
  return request;
}
