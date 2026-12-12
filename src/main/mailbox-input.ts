import type { ThreadListInput } from "../shared/contracts";

/** The mailbox that background syncs refresh: the open view without its paging state. */
export function mailboxRefreshInput(input: ThreadListInput): ThreadListInput {
  return {
    view: input.view,
    ...(input.accountIds?.length ? { accountIds: input.accountIds } : {}),
    ...(input.label ? { label: input.label } : {}),
    ...(input.query?.trim() ? { query: input.query.trim() } : {}),
    pageSize: input.pageSize ?? 100,
  };
}
