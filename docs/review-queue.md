# Review queue

The first tab in Today lists items waiting in the current workspace. Each section loads independently. Selecting a row opens the owning view with the item selected. Returning to the queue restores the last selected row when it is still waiting.

| Source | Waiting items | Owning view |
| --- | --- | --- |
| Inbox manifests | Pending items, including items with a route proposal | Inbox |
| Draft list | New and in-review drafts. Task-kind drafts appear under Task candidates | Drafts |
| Meeting source sessions | Sessions without a confirmed version | Meetings, External sources |
| Job state | Jobs whose last exit was nonzero, with a tail from the job log | Settings, Jobs |
| Skill mission list | Uncleared failed runs scoped to the current workspace, with a tail from the run log | Skill Runs |

The queue reads existing lists and log tails. The Drafts list runs only for the active private workspace and in read-only mode, so it leaves unindexed files for Drafts to adopt. Route decisions and draft status changes happen in their owning views. A route proposal and its pending Inbox item share one row. Task candidates are represented by their persisted drafts after ingestion.

Inbox, draft and mission events refresh the list. Returning to the queue or refocusing the window also refreshes it. While the queue is visible, it periodically rechecks Inbox, Jobs and meeting sources. The Inbox file watcher is active in Inbox mode.
