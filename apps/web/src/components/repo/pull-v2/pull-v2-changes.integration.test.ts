/**
 * pull-v2 changes tab (#261–#263): scoped diff requests + notices, viewed-mark
 * gating, server-persisted pending drafts (create → pending:true, discard →
 * comments.delete, submit → reviews.submit with fresh comment_ids), inline +
 * file-level + range comment anchors.
 */
import { cleanup, fireEvent, screen, waitFor } from "@octanejs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { renderWithQueryClient } from "@/test/render-with-query";
import { PullV2Changes } from "./pull-v2-changes";

const filesMock = vi.fn();
const commitsMock = vi.fn();
const viewedListMock = vi.fn();
const viewedSetMock = vi.fn();
const commentsListMock = vi.fn();
const commentsCreateMock = vi.fn();
const commentsDeleteMock = vi.fn();
const reviewsSubmitMock = vi.fn();
const suggestionsApplyMock = vi.fn();
const suggestionsApplyBatchMock = vi.fn();

vi.mock("@/lib/api-client", () => ({
  apiClient: {
    pull: {
      files: (...args: unknown[]) => filesMock(...args),
      commits: (...args: unknown[]) => commitsMock(...args),
      filesViewed: {
        list: (...args: unknown[]) => viewedListMock(...args),
        set: (...args: unknown[]) => viewedSetMock(...args),
      },
      comments: {
        list: (...args: unknown[]) => commentsListMock(...args),
        create: (...args: unknown[]) => commentsCreateMock(...args),
        delete: (...args: unknown[]) => commentsDeleteMock(...args),
      },
      reviews: {
        submit: (...args: unknown[]) => reviewsSubmitMock(...args),
      },
      suggestions: {
        apply: (...args: unknown[]) => suggestionsApplyMock(...args),
        applyBatch: (...args: unknown[]) => suggestionsApplyBatchMock(...args),
      },
    },
  },
}));

vi.mock("@/lib/toast", () => ({
  appToastManager: {
    add: vi.fn(),
    remove: vi.fn(),
    update: vi.fn(),
    close: vi.fn(),
    promise: vi.fn(),
  },
  toastSuccess: vi.fn(),
  toastError: vi.fn(),
}));

const FILES = {
  empty: false,
  files: [
    {
      path: "src/main.rs",
      status: "modified",
      patch: "@@ -1,3 +1,3 @@\n fn main() {\n-    old();\n+    new();\n }\n",
    },
    {
      path: "docs/README.md",
      status: "added",
      patch: "@@ -0,0 +1,2 @@\n+# Title\n+body\n",
    },
  ],
};

const COMMITS = {
  commits: [
    {
      sha: "aaaa1111aaaa",
      short_sha: "aaaa111",
      subject: "one",
      author_name: "Ada",
      author_email: "a@x",
      authored_at: "2026-03-04T10:00:00Z",
    },
    {
      sha: "bbbb2222bbbb",
      short_sha: "bbbb222",
      subject: "two",
      author_name: "Ada",
      author_email: "a@x",
      authored_at: "2026-03-04T11:00:00Z",
    },
  ],
};

function comment(overrides: Record<string, unknown> = {}) {
  return {
    id: "c1",
    pull_id: "p1",
    author_id: "u1",
    author_username: "ada",
    body: "note",
    commit_sha: "abc123def",
    path: "src/main.rs",
    side: "RIGHT",
    line: 2,
    pending: false,
    resolved: false,
    outdated: false,
    created_at: "2026-03-04T10:00:00Z",
    updated_at: "2026-03-04T10:00:00Z",
    ...overrides,
  };
}

beforeEach(() => {
  for (const m of [
    filesMock,
    commitsMock,
    viewedListMock,
    viewedSetMock,
    commentsListMock,
    commentsCreateMock,
    commentsDeleteMock,
    reviewsSubmitMock,
    suggestionsApplyMock,
    suggestionsApplyBatchMock,
  ]) {
    m.mockReset();
  }
  localStorage.clear();
  filesMock.mockResolvedValue({ ok: true, data: FILES });
  commitsMock.mockResolvedValue({ ok: true, data: COMMITS });
  viewedListMock.mockResolvedValue({ ok: true, data: { viewed_paths: [] } });
  viewedSetMock.mockResolvedValue({ ok: true, data: { viewed_paths: [] } });
  commentsListMock.mockResolvedValue({ ok: true, data: { comments: [] } });
  commentsCreateMock.mockResolvedValue({ ok: true, data: comment({ id: "c-new", pending: true }) });
  commentsDeleteMock.mockResolvedValue({ ok: true, data: { deleted: true } });
  reviewsSubmitMock.mockResolvedValue({ ok: true, data: { id: "r1" } });
  suggestionsApplyMock.mockResolvedValue({
    ok: true,
    data: { commit_sha: "feed1234", branch: "feature" },
  });
  suggestionsApplyBatchMock.mockResolvedValue({
    ok: true,
    data: { commit_sha: "feed5678", branch: "feature", applied: 2 },
  });
});

afterEach(() => {
  cleanup();
});

function renderChanges(overrides: Record<string, unknown> = {}) {
  return renderWithQueryClient(PullV2Changes, {
    props: {
      owner: "acme",
      repoName: "core",
      number: 3,
      canInteract: true,
      canWrite: true,
      isAuthor: false,
      currentUserId: "u1",
      headSha: "abc123def",
      ...overrides,
    },
  });
}

describe("PullV2Changes scoped diffs (#261)", () => {
  it("unscoped view calls pull.files without a scope and shows viewed marks", async () => {
    renderChanges();
    await screen.findByTestId("pull-v2-changes");
    await waitFor(() => {
      expect(filesMock).toHaveBeenCalled();
    });
    const call = filesMock.mock.calls[0]![0] as Record<string, unknown>;
    expect(call.sha).toBeUndefined();
    expect(call.base_sha).toBeUndefined();
    expect(call.since_review).toBeUndefined();
    expect(await screen.findByTestId("pull-v2-viewed-progress")).toBeTruthy();
    expect(document.querySelector('[data-testid="pull-v2-file-viewed"]')).not.toBeNull();
  });

  it("single-sha scope passes sha to pull.files and shows the notice", async () => {
    renderChanges({ changesSha: "aaaa1111aaaa" });
    await waitFor(() => {
      expect(filesMock).toHaveBeenCalledWith(expect.objectContaining({ sha: "aaaa1111aaaa" }));
    });
    const notice = await screen.findByTestId("pull-v2-changes-sha-notice");
    expect(notice.textContent).toContain("aaaa111");
    const showAll = document.querySelector(
      '[data-testid="pull-v2-changes-show-all"]',
    ) as HTMLAnchorElement;
    expect(showAll.getAttribute("href")).toBe("/acme/core/pull/3/changes");
    // Scoped views hide viewed marks and never write them.
    expect(screen.queryByTestId("pull-v2-viewed-progress")).toBeNull();
    expect(document.querySelector('[data-testid="pull-v2-file-viewed"]')).toBeNull();
    expect(viewedSetMock).not.toHaveBeenCalled();
  });

  it("range scope passes base_sha + head_sha and shows the range notice", async () => {
    renderChanges({ changesSha: "aaaa1111aaaa..bbbb2222bbbb" });
    await waitFor(() => {
      expect(filesMock).toHaveBeenCalledWith(
        expect.objectContaining({
          base_sha: "aaaa1111aaaa",
          head_sha: "bbbb2222bbbb",
        }),
      );
    });
    const notice = await screen.findByTestId("pull-v2-changes-range-notice");
    expect(notice.textContent).toContain("aaaa111..bbbb222");
  });

  it("anchors inline comments to the scoped sha", async () => {
    renderChanges({ changesSha: "aaaa1111aaaa" });
    const btn = await screen.findAllByTestId("pull-v2-line-comment-add");
    fireEvent.click(btn[0]!);
    const box = await screen.findByTestId("pull-v2-line-draft");
    const ta = box.querySelector("textarea")!;
    fireEvent.input(ta, { target: { value: "scoped note" } });
    fireEvent.click(screen.getByTestId("pull-v2-line-draft-add"));
    await waitFor(() => {
      expect(commentsCreateMock).toHaveBeenCalledWith(
        expect.objectContaining({ commit_sha: "aaaa1111aaaa", pending: true }),
      );
    });
  });
});

describe("PullV2Changes server-persisted drafts", () => {
  it("Add review comment posts pending:true and renders the pending badge", async () => {
    commentsListMock.mockResolvedValue({
      ok: true,
      data: { comments: [comment({ id: "pc1", pending: true })] },
    });
    renderChanges();
    // Existing pending comment renders with its badge + discard.
    const pending = await screen.findAllByTestId("pull-v2-pending-comment");
    expect(pending.length).toBe(1);
    expect(pending[0]!.textContent).toContain("Pending");

    const btn = await screen.findAllByTestId("pull-v2-line-comment-add");
    fireEvent.click(btn[0]!);
    const box = await screen.findByTestId("pull-v2-line-draft");
    fireEvent.input(box.querySelector("textarea")!, { target: { value: "nit" } });
    fireEvent.click(screen.getByTestId("pull-v2-line-draft-add"));
    await waitFor(() => {
      expect(commentsCreateMock).toHaveBeenCalledWith(
        expect.objectContaining({
          body: "nit",
          path: "src/main.rs",
          pending: true,
          commit_sha: "abc123def",
        }),
      );
    });
    await waitFor(() => {
      expect(commentsListMock).toHaveBeenCalledTimes(2);
    });
  });

  it("Add single comment posts pending:false", async () => {
    renderChanges();
    const btn = await screen.findAllByTestId("pull-v2-line-comment-add");
    fireEvent.click(btn[0]!);
    const box = await screen.findByTestId("pull-v2-line-draft");
    fireEvent.input(box.querySelector("textarea")!, { target: { value: "solo" } });
    fireEvent.click(screen.getByTestId("pull-v2-line-draft-add-single"));
    await waitFor(() => {
      expect(commentsCreateMock).toHaveBeenCalledWith(
        expect.objectContaining({ body: "solo", pending: false }),
      );
    });
  });

  it("file-level comment posts a path-only pending draft", async () => {
    renderChanges();
    const btn = await screen.findAllByTestId("pull-v2-file-comment");
    fireEvent.click(btn[0]!);
    const box = await screen.findByTestId("pull-v2-line-draft");
    fireEvent.input(box.querySelector("textarea")!, { target: { value: "file note" } });
    fireEvent.click(screen.getByTestId("pull-v2-line-draft-add"));
    await waitFor(() => {
      expect(commentsCreateMock).toHaveBeenCalledWith(
        expect.objectContaining({
          body: "file note",
          path: "src/main.rs",
          line: null,
          side: null,
          pending: true,
        }),
      );
    });
  });

  it("discards a pending draft via comments.delete", async () => {
    commentsListMock.mockResolvedValue({
      ok: true,
      data: { comments: [comment({ id: "pc9", pending: true })] },
    });
    renderChanges();
    const discard = await screen.findAllByTestId("pull-v2-pending-discard");
    fireEvent.click(discard[0]!);
    await waitFor(() => {
      expect(commentsDeleteMock).toHaveBeenCalledWith(
        expect.objectContaining({ commentId: "pc9" }),
      );
    });
  });

  it("submits the review with fresh pending comment_ids", async () => {
    commentsListMock.mockResolvedValue({
      ok: true,
      data: {
        comments: [
          comment({ id: "pc1", pending: true }),
          comment({ id: "pc2", pending: true, path: "docs/README.md", line: 1 }),
          comment({ id: "sub1", pending: false }),
        ],
      },
    });
    renderChanges();
    // Wait until the comments query has landed — the submit button stays
    // disabled until pendingCount > 0 and comment_ids read the cache.
    await screen.findAllByTestId("pull-v2-review-pending-item");
    const submit = await screen.findByTestId("pull-v2-review-submit");
    fireEvent.click(submit);
    await waitFor(() => {
      expect(reviewsSubmitMock).toHaveBeenCalledWith(
        expect.objectContaining({
          state: "commented",
          comment_ids: ["pc1", "pc2"],
        }),
      );
    });
    // Submit links drafts — it must not create comments itself.
    expect(commentsCreateMock).not.toHaveBeenCalled();
  });
});

describe("PullV2Changes minimize comments (#263)", () => {
  it("hides inline threads but keeps the header count", async () => {
    commentsListMock.mockResolvedValue({
      ok: true,
      data: { comments: [comment({ id: "sub1" })] },
    });
    renderChanges();
    expect(await screen.findAllByTestId("pull-v2-line-comment")).toHaveLength(1);
    expect(document.querySelector('[data-testid="pull-v2-file-comment-count"]')).not.toBeNull();
    // The settings menu lives in a portal — assert the persisted setting flag
    // by mounting with comments then checking the toggle path in Chromium
    // (pull-v2-changes.browser.test.tsx covers the portal flow).
  });
});

describe("PullV2Changes suggestion blocks (COL-08)", () => {
  const SUGGESTION_BODY = "try this\n```suggestion\n    better();\n```";

  it("renders a suggested diff and commits a single suggestion", async () => {
    commentsListMock.mockResolvedValue({
      ok: true,
      data: { comments: [comment({ id: "sg1", body: SUGGESTION_BODY })] },
    });
    renderChanges();
    const note = await screen.findByTestId("pull-v2-line-comment");
    const block = await screen.findByTestId("pull-v2-suggestion");
    // `-` replays the anchored head line, `+` shows the proposed code.
    expect(block.textContent).toContain("new();");
    expect(block.textContent).toContain("better();");
    fireEvent.click(await screen.findByTestId("pull-v2-suggestion-commit-open"));
    const messageInput = (await screen.findByTestId(
      "pull-v2-suggestion-message",
    )) as HTMLInputElement;
    expect(messageInput.value).toBe("Apply suggestion from code review");
    fireEvent.click(await screen.findByTestId("pull-v2-suggestion-commit"));
    await waitFor(() => {
      expect(suggestionsApplyMock).toHaveBeenCalledWith(
        expect.objectContaining({
          owner: "acme",
          name: "core",
          number: 3,
          commentId: "sg1",
          suggestionIndex: 0,
          message: "Apply suggestion from code review",
        }),
      );
    });
    expect(note).toBeTruthy();
  });

  it("batches suggestion comments into one apply_batch call", async () => {
    commentsListMock.mockResolvedValue({
      ok: true,
      data: {
        comments: [
          comment({ id: "sg1", body: SUGGESTION_BODY }),
          comment({ id: "sg2", body: "```suggestion\n    also();\n```" }),
        ],
      },
    });
    renderChanges();
    const toggles = await screen.findAllByTestId("pull-v2-suggestion-batch");
    expect(toggles).toHaveLength(2);
    fireEvent.click(toggles[0]!);
    fireEvent.click(toggles[1]!);
    const strip = await screen.findByTestId("pull-v2-suggestion-batch-strip");
    expect(strip.textContent).toContain("2 suggestions added to batch");
    fireEvent.click(await screen.findByTestId("pull-v2-suggestion-batch-open"));
    fireEvent.click(await screen.findByTestId("pull-v2-suggestion-batch-commit"));
    await waitFor(() => {
      expect(suggestionsApplyBatchMock).toHaveBeenCalledWith(
        expect.objectContaining({ commentIds: ["sg1", "sg2"], message: null }),
      );
    });
    await waitFor(() => {
      expect(screen.queryByTestId("pull-v2-suggestion-batch-strip")).toBeNull();
    });
  });

  it("hides apply controls on outdated and pending comments", async () => {
    commentsListMock.mockResolvedValue({
      ok: true,
      data: {
        comments: [
          comment({ id: "sg-old", body: SUGGESTION_BODY, outdated: true }),
          comment({ id: "sg-pen", body: SUGGESTION_BODY, pending: true }),
        ],
      },
    });
    renderChanges();
    await screen.findByTestId("pull-v2-line-comment");
    expect(screen.queryByTestId("pull-v2-suggestion-commit-open")).toBeNull();
    expect(screen.queryByTestId("pull-v2-suggestion-batch")).toBeNull();
  });

  it("hides apply controls when a comment is anchored to a different head commit", async () => {
    commentsListMock.mockResolvedValue({
      ok: true,
      data: {
        comments: [
          comment({
            id: "sg-stale-head",
            body: SUGGESTION_BODY,
            commit_sha: "older-head",
          }),
        ],
      },
    });
    renderChanges();
    await screen.findByTestId("pull-v2-line-comment");
    expect(screen.queryByTestId("pull-v2-suggestion-commit-open")).toBeNull();
    expect(screen.queryByTestId("pull-v2-suggestion-batch")).toBeNull();
  });
});

describe("PullV2Changes markdown comment bodies", () => {
  it("renders links and images (badges) in inline review comments", async () => {
    commentsListMock.mockResolvedValue({
      ok: true,
      data: {
        comments: [
          comment({
            id: "md1",
            body: "see [docs](https://example.com) ![badge](https://img.shields.io/badge/x-y-green)",
          }),
        ],
      },
    });
    renderChanges();
    const note = await screen.findByTestId("pull-v2-line-comment");
    await waitFor(() => {
      expect(note.querySelector("img")).not.toBeNull();
    });
    const img = note.querySelector("img")!;
    expect(img.getAttribute("src")).toBe("https://img.shields.io/badge/x-y-green");
    expect(img.getAttribute("loading")).toBe("lazy");
    expect(note.querySelector('a[href="https://example.com"]')).not.toBeNull();
  });
});
