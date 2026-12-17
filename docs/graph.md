# Graph mode

Open Graph from Knowledge, in a right split, or in the panel shared with Terminal.
The panel can dock at the bottom or right. Selecting a note shows its inspector.
Use **Open note** or press Enter on the canvas to open the document in the left
editor. The split and panel stay open. Neighborhood's **View in graph** action
targets the owning workspace and exact relative path so duplicate names work.

## Sources

`GraphModeAdapter` resolves the data root, scans it and subscribes to watcher
updates. A root or source change starts a separate `createMaruGraphHost` session.
The graph client never chooses a filesystem root.

- **Vault** uses the nested vault, configured public workspace or active folder.
  The desktop `vmem_graph_snapshot` worker resolves a trusted vmem installation
  and a registered vault at that root, then runs `vmem graph snapshot` with
  fixed arguments. The shared client assembles revision-bound node and edge
  pages. When available, semantic layout requests eight neighbors and a minimum
  score of 0.75. Semantic springs affect the layout only.
- **Workspace** includes the scanned Markdown documents in the private workspace,
  including its office documents and notes. The host projects body and
  frontmatter links, unresolved targets and optional community data from
  `reports/workspace-graph.json` into columnar pages of up to 512 rows.
  Edges index the complete node list. This source is always read-only.
- If the first vault request fails, Graph uses the scanner and optional
  `reports/vault-graph.json` overlay and displays a read-only notice.
  Check the installation and vault registration, then refresh Graph. A
  failed continuation cannot introduce local rows into a provider snapshot.

The shared client supports 10,000 nodes and 100,000 edges per graph. The
scanner also supports the New Document suggestions and draft relations.
A missing community report does not prevent local navigation.

## Linking notes

In a registered vault, select the source, choose a target, relation and
direction in the inspector, then select **Propose link**. Available relations
are `supports`, `contradicts`, `extends`, `applies-to` and `context-for`.
Existing `related`, `supersedes` and `superseded_by` links remain visible.
Use `vmem supersede` for a new supersession.

The client shows the planned changes before confirmation. The
`vmem_graph_link` worker runs a dry run, hashes its output and the resolved
root with SHA-256, and re-runs the dry run on confirmation. A changed
fingerprint returns a new preview for review without writing. A matching
preview authorizes one invocation with `--expected-root`. vmem owns validation
and the vault log. Maru rescans and refreshes clean open tabs after a write.
Pending local edits keep their original revision. The host rejects actions
other than linking two notes from the current live vault.

Other managed editor writes still use the workspace write policy, schema
validation and snapshots. Vault note deletion stays MCP-only.

## Navigation and layout

- Entering Graph focuses its root unless you are typing in another pane.
  Use Cmd+F, Ctrl+F or / to search by name or path while Graph has focus.
  On the canvas, arrow keys traverse notes, L opens a local view, P chooses
  path endpoints and Escape clears focus. Press Enter or choose **Open note**
  in the inspector to open the selected note in the editor.
  Use the inspector to toggle a favorite or create a missing note. Stars
  and reference marks appear on labels and in the selection announcement.
- Double-click zooms the canvas. The 0.5.1 client reports selection changes
  without identifying the node under a double-click. Double-click opening
  and the `+`, `-` and `0` shortcuts await `onNodeActivate` and camera commands
  in [vault-mem-ui #73](https://github.com/STAIxBWLB/vault-mem-ui/issues/73).
- Search and filters in the details column narrow the graph. Decision chains,
  insights and filtered HTML export come from the shared graph client.
  The export contains metadata and positions and omits document bodies.
- The panel theme follows the app or the explicit Graph theme. Maru retains
  the existing GraphSettings V3 migration, including saved profiles.
  The shared client manages its own session filters. Group motion for
  references and replay of stored filters await the public hooks tracked in
  [vault-mem-ui #73](https://github.com/STAIxBWLB/vault-mem-ui/issues/73).
  The reference walk still follows each citing paragraph and focuses a
  marked note in that paragraph. A search selection lasts until the next
  manual or automatic step. When a refresh rebuilds the graph, Maru restores
  the active note after the client clears its old selection. A paused walk
  stays on its paragraph. Escape on the canvas exits the walk or the
  Neighborhood focus opened from the document.
- Maru waits for a nonzero container before mounting the client. Hiding the
  graph pauses layout immediately and releases the client and its worker
  after 30 seconds. An earlier return resumes only a layout Maru paused.
  Closing the panel releases the client immediately.
- Version 0.5.1 exposes pause and resume through its toolbar. On upgrades,
  check the button labels and selector in
  `src/components/graph/useGraphLayoutVisibility.ts` against the client.
  The shell test checks worker messages and canvas identity across tab changes.
- The dev server serves the package's prebuilt `dist/panel.js` entry.
  Production bundles the layout worker separately and binds the worker
  constructor to that same-origin file. Recheck `vite.config.ts` and
  `src/lib/graph/layout.worker.ts` on package upgrades.
- Positions and pins warm-start from
  `.maru/cache/graph-layout.json`. Maru debounces saves for 1.5 seconds and
  flushes on teardown. This cache is disposable.

## Integration and checks

Vite consumes the published TypeScript entry `@staix/vault-mem-ui/graph-client`
and its panel stylesheet within the lazy Graph adapter. The provider's
`ui-plugin` type barrel includes Bun server imports. The app TypeScript
configuration resolves that type-only import to the graph page declarations
in `src/lib/graph/vmem-pages.d.ts`. A unit test compares those declarations
with the provider installed alongside the client.

Run `make verify` for unit tests, command isolation and bundle limits, then
`pnpm test:e2e:graph` for Chromium interaction and shell geometry. The browser
uses synthetic entries and an IPC fixture for link confirmation. For the
macOS real-app check, use a disposable registered vault, inspect a preview,
change the proposed link's input on disk, confirm the fresh preview, and
verify the log and open tabs. Exercise both sources, all placements, a
theme switch, pin restoration and the missing-vmem notice.
