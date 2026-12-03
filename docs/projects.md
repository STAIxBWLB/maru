# Projects

The Work workspace's Projects tab keeps the existing Catalog mode ID. Its list reads the workspace project registry, with nested projects displayed under their closest registered parent. Search and status filters change which projects are shown.

Open tasks use the same project aliases and active statuses as Tasks. The parent count excludes child-only tasks. A task explicitly linked to both projects appears in both.

Upcoming deadlines combine dated open tasks with catalog document deadlines. Local approvals in flight and missing evidence links come from the catalog scanner. Projects uses an in-memory snapshot, leaving the persisted catalog index untouched. Project activity supplies both the recent meeting list and latest meeting date from the same project references, along with the latest file activity date, and recent documents use the workspace's existing document index. Selecting a row opens the matching task, meeting, document or file in its owning view.
