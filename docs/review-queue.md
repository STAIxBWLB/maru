# Review queue

The first tab in Today lists items waiting in the current workspace. Each section loads independently. Selecting a row opens the owning view with the item selected. Returning to the queue restores the last selected row when it is still waiting.

| Source | Waiting items | Owning view |
| --- | --- | --- |
| Inbox manifests | Pending items, including items with a route proposal | Inbox |
| Draft list | New and in-review drafts. Task-kind drafts appear under Task candidates | Drafts |
| Meeting source sessions | Sessions without a confirmed version | Meetings, External sources |
| Vault proposals | Pending screened summaries from the registered vmem vault | App Hub, vmem proposals |
| Job state | Jobs whose last exit was nonzero, with a tail from the job log | Settings, Jobs |
| `ajob jobs` | Jobs run by `ajob` whose latest finished run did not succeed, with the outcome and exit code | App Hub, ajob panel |
| Skill mission list | Uncleared failed runs scoped to the current workspace, with a tail from the run log | Skill Runs |

The queue reads existing lists and log tails. The Drafts list runs only for the active private workspace and in read-only mode, so it leaves unindexed files for Drafts to adopt. Route decisions and draft status changes happen in their owning views. A route proposal and its pending Inbox item share one row. Task candidates are represented by their persisted drafts after ingestion.

Inbox, draft and mission events refresh the list. Returning to the queue or refocusing the window also refreshes it. While the queue is visible, it periodically rechecks Inbox, Jobs, meeting sources, vault proposals and ajob jobs. The Inbox file watcher is active in Inbox mode.

Proposal rows show the target filename, full note path and proposal age. If vmem is unavailable, the queue shows the source status alongside any other results. Opening a proposal selects it in the vmem console, where decisions are handled.

The ajob source runs `ajob --workspace <active workspace> jobs` when the workspace has a `.ajob` directory, and never reads the files in it. When `ajob` has registered a job, the queue leaves out Maru's own entry with the same id, so old receipts of a moved job do not reappear. Until the first answer from `ajob`, Maru's entries wait, because `ajob` can own them. A missing, outdated or failing `ajob` gives one status line with the next step, and Maru's entries stay. A row opens the job in the console's ajob panel when that panel is registered and shows the active workspace. The link carries a digest of the workspace path, never the path, and a console that still runs with another workspace shows a hint to restart it instead of its own jobs. Otherwise the row has no link and says how to add the panel.
