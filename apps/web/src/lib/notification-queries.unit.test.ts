import { describe, expect, it } from "vitest";
import { subjectHref } from "./notification-queries";

type Notification = Parameters<typeof subjectHref>[0];

const notification = (overrides: Partial<Notification> = {}): Notification => ({
  id: "n1",
  reason: "issue_comment",
  subject_kind: "release",
  subject_repo_id: "r1",
  owner: "ada",
  repo: "hello",
  subject_number: 0,
  subject_title: "Release",
  subject_ref: null,
  actor_id: "u1",
  actor_username: "bob",
  created_at: "2026-09-16T00:00:00Z",
  read_at: null,
  ...overrides,
});

describe("subjectHref", () => {
  it("encodes release tags as a single segment, including slashes and percent signs", () => {
    expect(subjectHref(notification({ subject_ref: "release/v1%candidate" }))).toBe(
      "/ada/hello/releases/release%2Fv1%25candidate",
    );
  });

  it("encodes workflow refs as a single segment", () => {
    expect(
      subjectHref(
        notification({
          subject_kind: "workflow_run",
          subject_ref: "refs/pull/42/head",
        }),
      ),
    ).toBe("/ada/hello/actions/refs%2Fpull%2F42%2Fhead");
  });

  it("keeps push ref separators while encoding each segment", () => {
    expect(
      subjectHref(
        notification({
          subject_kind: "push",
          subject_ref: "refs/heads/release%",
        }),
      ),
    ).toBe("/ada/hello/commits/refs/heads/release%25");
  });

  it("uses collection routes when a release or workflow ref is absent", () => {
    expect(subjectHref(notification({ subject_ref: null }))).toBe("/ada/hello/releases");
    expect(subjectHref(notification({ subject_kind: "workflow_run", subject_ref: null }))).toBe(
      "/ada/hello/actions",
    );
  });
});
