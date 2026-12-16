# Test failures

Every test failure that someone fixes gets a row here, from 2026-12-15 to 2026-12-29. On 2026-12-29
we delete the test files whose rows are all change detectors and ban their patterns in AGENTS.md.
Tests for authorization, privacy, migrations and concurrency stay whatever their rows say.

- Caught regression: the test failed because the app was wrong.
- Change detector: the app was right. The test failed because it checks how the code works,
  such as a call count or an engine's timing, rather than what a user sees.
- Test bug: the test was wrong in a way that hides real results, such as state that leaks from
  one test into the next. The fix is in the test, and the pattern stays allowed.

| Date       | Test                                                                                                                                                                | Kind     | Cause                                                                                                                                                                                                                                               | Fix                                                     |
| ---------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------- |
| 2026-12-15 | `tests/sync-queue.test.ts` › does not start a second sync while a waiting one is about to start                                                                     | Test bug | It made 5 requests, one per microtask, assuming the queued sync starts after the 5th. That holds on V8, but on JavaScriptCore, which the unit tests briefly ran on under Bun, the sync starts sooner and later requests rightly queue a third sync. | Request on each microtask until the queued sync starts. |
| 2026-12-15 | `tests/fluxmail-runtime.test.ts` › discards a prefetch that a mailbox refresh outdated, and › does not open a thread from a prefetch that started before a mutation | Test bug | "clamps long reconciliation timers" spies on the fake `setTimeout`. `restoreMocks` restores that spy after `useRealTimers()`, which puts the fake clock back for every later test in the file.                                                      | Restore spies before the real timers return.            |
