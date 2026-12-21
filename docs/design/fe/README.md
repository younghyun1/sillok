# Sillok interface guide

Open Today with the current date, an actionable list and a slim timeline. A person checking off a routine should be able to leave without seeing an editor, a chart or a sync dialog. Put the archive on the row and the destination beside quick capture. Keep the [glossy book mark](../../../assets/brand/README.md) in the application identity and use quiet flat surfaces for the working area.

![Linux Today with a focused overdue task, nine open items across two archives and the adjacent timeline](today-linux.png)

The examples on this page use disposable data. The desktop uses [iced](../../../crates/desktop/src/view/shell.rs), the browser uses [Solid and a WASM worker](../../../platform/web/src/frame.tsx), and [SwiftUI](../../../platform/ios/Sillok/Root.swift) and [Compose](../../../platform/android/app/src/main/kotlin/dev/cyh/sillok/Root.kt) provide the mobile interfaces. Keep dates, permissions and action semantics in the shared Rust model.

## Try the calendar with example data

The [sample profile](../../../crates/lab/src/local.rs) includes six weeks of check-ins, skips and gaps. It uses a public test password. Leave your personal data and accounts out of the sample. These Bash commands use a new private directory for each run and keep the store selection inside a subshell. Run them at the repository root on Linux or macOS with the [desktop prerequisites](../../../README.md#try-the-desktop).

```bash
(
  set -eu
  umask 077
  cargo build --locked -p sillok -p sillok-desktop -p sillok-helper -p sillok-lab
  sample=$(target/debug/sillok-lab demo "${TMPDIR:-/tmp}")
  test -n "$sample" && test -f "$sample/tasks.db" || exit 1
  printf 'Sample directory %s\n' "$sample"
  export SILLOK_STORE="$sample/tasks.db" SILLOK_AUTOSYNC=0 SILLOK_SKILL_AUTOUPDATE=0
  printf '%s\n' 'Only synthetic test rows in this local cluster' | target/debug/sillok --password-stdin vault unlock
  target/debug/sillok-desktop
)
```

For a long history, add `--archive-rows 14729` to the `sillok-lab demo` command. In **History → All items**, jump to the last page, change the page size and try an interior number. Check that the arrows stay in place as the number of rows changes.

Open **Insights**, choose **Take a walk outside**, then try **Last gap**. Inspect the timeline, go back and choose **Open today**. Finish one scheduled time and try Undo. Choose **Lock vault** before closing the sample. The temporary directory printed by the command contains the sample and can then be discarded.

## Information and actions

| Surface | Primary action | What must stay visible |
| --- | --- | --- |
| Today | Complete a task or check off one routine slot | Selected date, current archive scope, urgency and the next time. Completion leaves future slots intact. |
| Timeline | Act on a specific occurrence | Planned time, actual activity, available actions and any truncation. Undo addresses the original slot. |
| Add and edit | Capture a title, then choose details as needed | Destination, unsaved changes and validation. Preview the next occurrences when changing a schedule. |
| Lists and search | Find an item and open its current version | Archive, active filters, result bounds and a way to clear the query. A category is a filter across assignments. |
| History | Review a date or find an item | By day shows every visible transition with its author. All items opens the full task browser. The inspector shows the selected item's changes. |
| Insights | Understand a pattern, then open the relevant day | Date range, time zone, counts and labels. Distinguish no data, pause, upcoming, missed, partial, complete and skipped. |
| Trash | Review and restore a record | Item, scope and reason when available. A missing or revoked item must not remain editable. |

Use [day and history semantics](../../architecture/be/day-views.md) when a chart and a task appear to disagree. A backfill belongs to the day of the action. The title comes from the current record. A late check-in and an on-time one can close the same planned opportunity.

## Choosing a view and changing settings

Use **Tree** or **List** in the main list header. The choice for Today is independent of the shared choice for All tasks and History. Settings keeps a section rail beside one active panel on wide windows. On smaller screens the section selector sits above the panel. Desktop has Appearance, Reminders, Account & sync, Privacy & keys, Diagnostics and Keyboard. In the browser, Account opens first. After sign-in use This device, Invitations and Archives to manage access. Appearance, Reminders, Security and Offline storage have their own panels.

On a trusted browser, the local unlock screen offers 24 hours, 8 hours or 1 hour. The deadline starts when the password unlock succeeds. Closing and reopening the browser, using it offline and changing tasks all leave the deadline unchanged. **Settings → Security** shows the expiry and **Lock now**. **Lock Vault** cancels trust in all tabs. Anyone with access to this browser profile can reopen Sillok during the window. On a shared device choose **This tab only**. Creating a vault, recovery and reading or restoring exports never grant trust. Account approval for sharing still expires independently.

## Opening an existing archive in a browser

Unlock the browser vault and choose **Settings → Account → Sign in to sync**. Account sign-in identifies the browser. The sending device still needs to grant access to each encrypted archive. Under **This device**, copy the browser code. On desktop, open **Accounts and archives → Archives**, select the source and choose **Add my other device**. Verify the fingerprint and confirm the invitation. For sensitive actions, choose **Account → Verify again** on the acting device if more than five minutes have passed.

If you already signed in and the sender already invited this browser, keep that browser profile. Close all open Sillok tabs after an update, reopen the app and unlock the same vault. In desktop **Settings → Account & sync → Archives**, choose the source archive and **Copy verification code**. That button reappears on the device that issued a pending invitation once its local membership is current. Use the code for the matching archive on the receiving device.

In browser Settings, choose **Account → Sync now** and paste the verification code under **Invitations**. The matching invitation shows the permitted history. The sender identifies the archive by name over the trusted channel. Choose the matching empty destination. Work history needs the Work slot. Use a separate list for other archives when the default already holds data. Confirm and keep the tab open for the initial download. Use **History → All items** to include completed work. **Publish encrypted archive** uploads a local archive.

If the browser shows **Sync paused**, open **Settings → Account**. Check the named archive, the number of saved changes and the reason. **Sync now** retries from the last saved position. Old verification codes did not identify the destination. If an unused pair of private defaults was linked in reverse, the browser can recognize authenticated Work history and correct the slots during download. Leave the vault and device approvals in place. Existing drafts or edits block automatic reassignment.

## Lists and editors

**Today**, **All tasks** and **History → All items** open in **Tree**. Today expands up to three branches when entering a page. Collapse all hides the children until the next page or filter change. A due or overdue child brings the parent into its section. Scheduled chores stay visible independently of their parent so folding a branch cannot hide a check-in. Lines join siblings and continue through nested branches and page controls. Select the arrow and count beside a task to reveal its direct subtasks. The number counts children visible in this view. All tasks keeps completed parents visible while they have unfinished descendants. Finishing the last descendant hides that completed path. Reopening an item brings it back. **List** shows every matching item in its usual order with the parent name underneath. Search results and saved groups retain their own order.

Numbered pages in Tree count top-level tasks. Expanding a branch keeps that page in place. Each branch shows eight children at a time with its own page controls. Up to 16 branches can be open on the current page. **Collapse all** closes them together. Changing the main page or filter clears the open branches. Searches, saved groups and calendar lists keep matching children visible independently of their parents.

Desktop and browser lists show numbered pages. Choose a number, use the first, previous, next or last controls, or enter a page and press Enter. The active number stays visible. Changing the filter or page size starts at page one. Search remembers the original position. The page size options are 16, 32, 48, 64 and 128. Chores and parent pickers show up to six choices. Activity on a single item pages independently.

Keep rows mounted during each read. Hold navigation in place on short pages, including during background refresh. Reserve space for edge controls while disabled. Page numbers and buttons should use consistent widths. Preserve the first visible item during a refresh when possible. An explicit jump starts at the top of the new page.

**Body** is the multiline text under a title. It uses the original Notes value, including line breaks. A title is enough to save. A new body can contain up to 2,048 Unicode code points. Search can include bodies explicitly. The parent control shows the current choice on one line. Expand to search the archive by objective title or ID. Results come six at a time. Completed objectives require an explicit choice. The current item and its descendants stay out of the results.

## Chore check-ins

Start with a small action tied to an existing cue. The new chore editor puts the schedule near the title, suggests “Stretch after breakfast” and shows the next week before saving. A reminder can reinforce a routine, but delivery depends on the operating system. Review [Todoist’s Today workflow](https://www.todoist.com/help/todoist/get-started/plan-your-day-with-the-today-view-UVUXaiSs) and [quick capture](https://www.todoist.com/help/todoist/features/use-task-quick-add-in-todoist-va4Lhpzz) when changing the distance from finding an item to recording it.

The desktop editor offers individual fields for up to eight times. Pasting comma-separated times also works. Make a quick change to one time without retyping the others. On mobile use [the platform time picker](mobile.md). Check the weekday labels when switching cadence so a change of layout never moves a selected day.

The [Loop calendar](https://loophabits.org/) and [Streaks](https://streaks.app/) show the value of making a routine visible over time. Sillok counts returns after a gap. A single missed opportunity need not erase earlier progress, and repeating an action in the same context can help it become habitual. See [UCL’s summary of the habit formation research](https://blogs.ucl.ac.uk/bsh/2012/06/29/busting-the-21-days-habit-formation-myth/). Avoid countdowns to a promised result, guilt prompts or automatic changes to a schedule.

![Two weeks of dated chore check-ins and totals for the selected range on Linux](check-ins-linux.png)

The overview places up to 14 recent days beside each title and names the period used for totals. On a narrow desktop the strip shrinks to seven days. Pick a row to open the full calendar, the schedule itself, today or the latest gap. Opening a day must never record a completion. The return control preserves the range. [Day semantics](../../architecture/be/day-views.md#chore-check-ins) define closed days, skips and quota deadlines.

| Mark | Meaning |
| --- | --- |
| Check | All of the day's required check-ins are recorded. |
| Half circle | Some were recorded and at least one is still outstanding. |
| Cross | A closed day had an opportunity and no check-in. |
| Hollow circle | An occurrence is due and today is still open. |
| Dot | An occurrence is ahead. |
| Slash or two bars | Skipped or paused. |
| Blank | No scheduled opportunity. |

![One chore over 13 weeks with a link to its last gap, the number of returns and the current day outlined](chore-linux.png)

Read the [desktop calendar](../../../crates/desktop/src/view/calendar.rs) and [browser calendar](../../../platform/web/src/heatmap.tsx) from Monday through Sunday across the page. Each week starts a new row. Numbered dates and marks share a cell. The desktop Sunday-first preference also applies to date entry. For long ranges, switch to **Heatmap** for a compact week-by-week comparison. Keep **Open today** and **Last gap** available for acting on a gap.

A hover outline follows the exact cell under the pointer. Clear it over the heading, blank alignment cells and outside the grid. Keep today's outline and keyboard focus distinct. The [desktop canvas](../../../crates/desktop/src/view/heatmap.rs) requests a redraw only as the hovered date changes. Adjacent dates all use the same pointer icon.

The strip is one large control. Provide exact dates and text in the full calendar or daily list. Follow [WCAG on use of color](https://www.w3.org/WAI/WCAG22/Understanding/use-of-color.html), [target size](https://www.w3.org/WAI/WCAG22/Understanding/target-size-minimum.html) and [unobscured keyboard focus](https://www.w3.org/WAI/WCAG22/Understanding/focus-not-obscured-minimum.html). Keep these details usable in high contrast, with motion disabled and at 200% text size.

## Responsive layout

[Desktop](../../../crates/desktop/src/view/shell.rs) dimensions are logical units after zoom. At 1080 and wider, keep 192 for navigation. Below that, navigation moves into a menu. The timeline takes 24% of the window clamped to 264–360, with an explicit timeline control below 820. Insights and the day journal use the full content area. An editor replaces the rail at 378 wide and takes over the content below 900. Reduce list padding from 24 to 12 below 600. The supported zoom levels are 100%, 125%, 150% and 200%.

[Web](../../../platform/web/src/styles/compact.css) uses a drawer through 67.5 rem and a timeline switch through 51.25 rem. Respect browser zoom and scale type in rem. Preserve document order when stacking controls. Keep horizontal scrolling inside the chart or table and leave the weekday labels readable. The phone clients expose Today, Lists, History and Insights as native tabs. A timeline, editor or history sheet can open from that context.

| Desktop History at 420 × 740 | Browser Today at 390 × 844 |
| --- | --- |
| ![Narrow History view with date controls and author and archive on the second line](history-linux.png) | ![Mobile browser with Today, timeline switch, week strip and grouped tasks](today-web.png) |

## Color and type

The table follows the [desktop palette](../../../crates/desktop/src/controls/palette.rs). [Web styles](../../../platform/web/src/styles/base.css) share the roles and have their own dark surface colors. Choosing a category color changes its marker. Body text, focus, warnings and destructive actions retain their semantic colors.

| Role | Light | Dark | Desktop high contrast |
| --- | --- | --- | --- |
| Canvas | `#F8F8F5` | `#151918` | `#000000` |
| Paper | `#FFFFFF` | `#202624` | `#000000` |
| Navigation | `#EFF2EE` | `#1A201E` | `#000000` |
| Divider | `#D7DFD9` | `#39433F` | `#FFFFFF` |
| Text | `#202625` | `#EDF2EF` | `#FFFFFF` |
| Supporting text | `#56635F` | `#B1BFBA` | `#F4F7F7` |
| Accent | `#12665C` | `#82DCC8` | `#6FFFE6` |
| Text on accent | `#FFFFFF` | `#0B2822` | `#000000` |
| Selection | `#DCEEE7` | `#1F3F37` | `#124A45` |
| Danger | `#A73234` | `#FFA19E` | `#FFB6B5` |
| Warning | `#91521A` | `#FFD190` | `#FFF486` |

Use tabular digits for times and counts. Keep the primary title darker than secondary metadata in light mode. The browser uses a system sans stack with Inter when present, 0.9375 rem body, 0.8125 rem secondary text and a 1.375–1.75 rem page heading. Its light warning color is `#87501B`. Pair status colors with text or shape. Distinguish selected, focused and completed rows. Preserve each action's accessible name when its text becomes an icon.

## Keyboard and assistive access

Use Ctrl on Linux and Windows and Cmd on macOS. Browser and OS shortcuts can take precedence, so every action needs a visible control. The [desktop handler](../../../crates/desktop/src/app/hotkeys.rs), [browser workspace](../../../platform/web/src/frame.tsx) and [row handler](../../../platform/web/src/agenda.tsx) separate text entry from list commands.

| Key | Effect |
| --- | --- |
| Ctrl+N | New task |
| Ctrl+Shift+N | New chore. Enter from its desktop title moves to the time field. |
| Ctrl+K, Ctrl+F | Search everywhere or filter the current scope. On desktop use `>` to find commands. |
| Tab, Shift+Tab | Traverse controls in either direction |
| ↑, ↓ on a task | Move between rows |
| Enter, Space on a task | Open the row or complete it. Held keys cannot complete successive tasks. |
| Shift+Space in the browser | Select rows. In selection mode Space toggles selection. |
| Ctrl+Z | Undo the eligible action shown in the confirmation. Keep text editing undo local to the field. |
| Escape | Dismiss the active layer, search or selection |
| Right, Left in Tree | Expand or enter the first child, collapse or return to the parent |
| Page Up, Page Down | Previous or next list page, or change month inside the date picker |
| Arrow keys in a date picker | Left and right move one day. Up and down move one week. Enter selects and Escape cancels. |
| Ctrl+Enter | Save an edit. Plain Enter in Body starts a new line. |
| Ctrl+L, Ctrl+, on desktop | Confirm Lock vault or open Settings |
| Ctrl++, Ctrl+−, Ctrl+0 on desktop | Increase, decrease or reset zoom |

In the [web chart](../../../platform/web/src/heatmap.tsx), Tab enters a grid once. In the calendar, left and right move a day and up and down move a week. The optional heatmap uses week columns, so up and down move a day and left and right move a week. In the hour table up and down change weekday and left and right change hour. Home and End select the extremes. State the chosen date and counts in text, then provide **Open day**.

![Browser Insights with dated chore rows, an archive filter, range controls and a legend](insights-web.png)

## State and feedback

- **First launch and unlock.** Explain the selected path, whether a vault already exists and how to store the recovery key. Keep local unlock separate from relay sign-in. A locked screen must remove task labels from the accessible tree as well as the visible window.
- **Saving.** Preserve the row and its version until durable commit. Surface an error or conflict in place if the change fails. On success, move focus to an available sibling and expose Undo when there is an inverse. Desktop and browser confirmations last eight seconds. See [native feedback and device checks](mobile.md) for the mobile behavior. Keep history reachable after dismissal.
- **Delivery.** Done closes the selected slot. Snooze moves the alert. Skip records a deliberate omission. Device mute and disabling a rule have different scopes. Preserve private notification text, indicate unavailable actions and direct the user to the app when the OS cannot offer buttons.
- **Offline.** Keep local capture and history usable. Distinguish local-only, queued, sent and acknowledged changes. A peer may still ring while disconnected. Surface access loss and retained unsent content separately from a temporary network error.
- **Privacy.** Closing the desktop window can leave the trusted helper active. **Lock vault** requests an explicit stop. Requiring a password again and continuing in the background are distinct choices. See the [trust boundaries](../../architecture/be/security.md).
- **Motion.** [Desktop completion](../../../crates/desktop/src/app/motion.rs) fills for 90 ms, then collapses over 130 ms with a quadratic curve. Opening the inspector takes 160 ms. Use elapsed time and unsubscribe from animation frames at rest. Reduced motion skips the transition and preserves the final focus and confirmation. The browser honors the OS and app preferences. Native mobile sheets and lists follow platform conventions.

## Review procedure

1. With a disposable profile, capture a personal item from the combined view. Complete it by keyboard, undo, find both changes in History, move it to Trash and restore it. Repeat at 200% zoom and with reduced motion.
2. Use a narrow window, long Unicode titles, two identically named categories in different archives and more events than a page holds. Check reachability of menu, dates, task details and the return path. Open yesterday and a day with a repeated hour.
3. Test a recurrence crossing midnight, permission denial, a second offline device and explicit lock. Check the notification body, accessible labels and keyboard focus after each change. Reconnect and inspect the current occurrence and next deadline.
4. Use the [Linux AT-SPI exercise](../../../crates/lab/src/access.rs) and [browser scenarios](../../../platform/web/tests) for regression coverage. Record physical screen-reader, high-contrast, large-type and touch results separately. Scripted checks cannot establish that someone understands the history grant or reminder scope.
