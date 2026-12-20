# Sillok 2.0 product and engineering plan

Planning draft, 19 December 2026. Baseline [1.2.0 at 6c98c58](https://github.com/younghyun1/sillok/tree/6c98c58). This is a design for review. All budgets are targets, and all new interfaces and data formats are proposals.

## The product in one minute

At 09:00 a native notification offers **Done**, **Snooze** and **Skip** for Water. Done records just the 09:00 occurrence. The notification disappears locally and the change goes straight to the sync service. A second connected computer withdraws its reminder. At 10:00 Water is due again. At noon the user closes the window. The renderer exits, the next reminder stays armed, and the CLI keeps working. On a train without connectivity, the same actions work and show a pending sync count.

At the end of the day, click a square in the heatmap. It opens that day's timeline with the planned times, actual completions and related work. Correct a missed check-in without changing tomorrow's schedule. Turn reminders off without losing any history. A task recorded from the terminal appears in the appropriate list without refreshing the window.

| Delivery | Included | Evidence required |
| --- | --- | --- |
| Phase 1, desktop 2.0 | Linux, macOS and Windows together. Rust and `iced`, per-user reminder process, existing CLI, migration, tasks, categories, chores, charts, optional self-hosted PostgreSQL sync and Git fallback. | One shared set of correctness fixtures and passing native integration, accessibility and performance checks on all three systems. |
| Phase 2, mobile | Native iOS and Android clients with the same data, recurrence, history and offline behavior. | Two physical phones and a desktop converge after independent offline edits. Show system restrictions explicitly. |
| Phase 3, web | Installable WASM application, with a standalone build and a possible `cyhdev` host. | Prove offline editing, safe upgrades, keyboard access and recovery from storage loss across target browsers. |

The guiding constraint is that opening a view, changing a task and firing a reminder must require **zero remote reads**. Keep each enrolled archive on disk. Keep only the visible work, the next deadlines and a bounded amount of reusable data in RAM.

## Research and design rationale

This comparison uses product documentation, published interfaces and an illustrative user report. It does not measure competitors' performance or establish how common any complaint is. Validate the choices with timed tasks before polishing the design.

| Product and evidence | Useful behavior | Decision for Sillok |
| --- | --- | --- |
| [Things, Quick Find](https://culturedcode.com/things/support/articles/2803584/) | Starts with names and tags to return suggestions quickly. | Search local titles, categories and tags first. Let the user expand into notes and history. Retain the original view and scroll position on Escape. |
| [Linear, Search](https://linear.app/docs/search) | Separates searching the workspace from finding an item in the current view. | Keep a scoped filter in each list and a global command menu. Show scope in words and give each a distinct shortcut. |
| [Todoist, recurring dates](https://www.todoist.com/help/todoist/features/introduction-to-recurring-dates-YUYVJJAV) and [completion](https://www.todoist.com/help/todoist/features/complete-a-task-with-a-recurring-date-dmI6SVqdP) | Distinguishes calendar repetition from repetition after completion. A late completion advances a recurring task to a future date. | Label the anchor explicitly and preview five actual dates. For calendar rules a late entry for yesterday leaves today's occurrence available. |
| [TickTick, habit tracking](https://help.ticktick.com/articles/7055781805944733696) | Offers several recording methods, calendar reminders and monthly check-in history. | Start with a one-click check and an optional measured amount. Put time-specific chores on the same timeline as work. Keep units out of the simple flow. |
| [Loop, features](https://github.com/iSoron/uhabits) and [privacy](https://loophabits.org/privacy.html) | Supports flexible frequency, charts and local storage. | Deliver useful history with no account. Distinguish a target such as three times per week from three fixed appointments. |
| [Apple Reminders, tags](https://support.apple.com/guide/iphone/tag-items-iph474a6685c/ios) | Filters across lists using multiple tags. | Preserve existing tags. Combine named categories, tags, record kind, status and schedule in reusable views. A new combination creates no duplicate tasks. |
| [Streaks](https://streaksapp.com/) | Makes daily progress and quick actions prominent on small surfaces. | Give each chore a recognizable symbol and concise progress text. Make streaks optional. A skipped day and an unscheduled day must remain distinguishable. |

A [reported overdue-task problem](https://www.reddit.com/r/todoist/comments/1wh16hf/difficulty_with_recurring_tasks/) illustrates a useful test. Forget to check Monday, then log Monday on Tuesday morning. Can the user still complete Tuesday? Can they explain the next alarm before saving? Include this in the first prototype.

### Ideas worth testing

1. **Preview a week.** The cadence editor draws the coming seven days beside the rule, including quiet hours, clock changes and overlapping reminders. Click a dot to see why it exists. Ship the preview with the first scheduler. It doubles as a visual test of the actual recurrence engine.
2. **Explain this reminder.** A compact detail sheet answers which rule fired, which local time it used, what changed on another device and when it will fire next. It can reveal “This laptop last synced yesterday” without exposing personal text in logs. Ship with sync.
3. **Replay a day.** Select a day or drag across a week to put planned ticks above recorded actions on one time axis. Jump from a gap to “Log for this time” or “Skip this time”. Reuse the timeline and its accessible table. Test whether people can correct history in two actions after selecting the day.
4. **Quiet handoff.** Later, allow one preferred device per category. Offer “Remind me here for two hours” as an expiring override. Prototype only after the baseline works with disconnected peers. Show when two devices may still alert. Never silently suppress the only enabled device.
5. **Suggest a better time.** Later, compute the median delay locally for a selected routine over four weeks with at least ten completions. Offer a preview on request, with sample count and exclusions. Never reschedule automatically. Exclude sensitive reminders by default.

## Phase 1 experience

### Today

A single Today window combines authorized archives in the same local store. Work and Personal start separate. Shared lists have their own access boundary. Categories organize the contents of an archive. Renaming a category or filtering the window cannot change who has access.

```text
  Sillok              Wednesday 17 June                     Search   ⌘K     + Add
  ──────────────────────────────────────────────────────────────────────────────
  Today        3      Now                                  Timeline     17 Jun
  Inbox               ○ Water                 09:00  ↻      08:05  ✓ Stretch
  Upcoming            ○ Review proposal       Work          08:32  + Draft notes
  History                                                    09:00  ○ Water
  Insights            Later                                  ─────  09:04 now
                      ○ Put bins out          18:00  ↻      10:00  · Water
  Views                 Home · Shared                        18:00  · Bins
    Daily work
    Personal          Done today  2  ›                       View day  →
    Household
                      + Add a task…           Personal ▾     All devices current
```

The center answers “what can I do now?” The slim right column answers “what happened and what's next?” Show only the next occurrence of a frequent chore in the list. The timeline can show all slots with a collapsed band for dense intervals. Show filled marks for actual activity and hollow marks for plans. The count shows actionable rows, never every future repetition. Replace “All devices current” with a precise state such as “Server current · 1 device offline” whenever a peer has not acknowledged the latest change. If peer state is unknown, say “Synced to server”.

- **Navigation.** Start with Today. Inbox holds unplanned open tasks. Upcoming groups future slots and dates. History exposes activity, trash and restore. Insights opens charts. A pinned view can become the launch view. A visible archive filter applies to all three panes. Remember selection, width and scroll anchor per profile locally.
- **Composition.** At 1200 logical pixels and above allocate 192 to navigation, 264 to the day rail and the rest to content, with 24 outer margins and 16 gutters. Below 1080 collapse navigation to a drawer. Below 820 move the timeline behind a labeled toggle. Below 600 use one column with a back stack. A detail inspector replaces the rail or opens a sheet. Never cover the selected row with a permanent overlay. Test at 200% text scale and 125%, 150% and 200% display scaling.
- **Type and color.** Start with system sans, tabular numerals for times, 22/28 semibold day, 15/21 regular titles, 13/18 metadata. Light paper `#F8F8F5`, ink `#202625`, accent `#12665C`. Dark ground `#151918`, ink `#EDF2EF`, accent `#82DCC8`. Use one accent for focus and primary action. Reserve category color for a small icon or rule. No colored body text chosen by a user without a contrast check. Offer system, light, dark and high contrast. Use an 8-unit grid with 4-unit adjustments, 40-unit rows and a 32-unit compact option. Give focus a 2-unit outline and separate it from selection.
- **Density.** Single-line titles in the virtual list, wrapping in the inspector and at large accessibility sizes. Expose the full title on focus. Group repeated dates once. Show status, archive and next time before tags. Hide decorative charts while editing. No idle pulse, background particles or permanent loading animation.
- **Motion.** Press feedback in the next frame, checkbox fill in 90 ms, row collapse in 130 ms and inspector transition in 160 ms with ease-out. Keep the row in place until the write commits. Focus the next actionable sibling, offer Undo for 8 seconds and keep history available afterward. Reverse interrupted transitions from their current position. Reduced motion uses immediate state changes. Suspend all frame requests when hidden or settled. Follow [Apple's motion guidance](https://developer.apple.com/design/human-interface-guidelines/motion).
- **Access.** Use [WCAG 2.2](https://www.w3.org/TR/WCAG22/) AA criteria as a test basis. Target 4.5:1 for ordinary text and 3:1 for large text and essential control boundaries. Provide text with every icon in menus, persistent visible focus, keyboard equivalents for every drag or hover, logical focus after deletion and short screen reader announcements. Every chart has a navigable data table and summary. Support IMEs, right-to-left layout, localized week starts and 12/24-hour clocks. Verify contrast, text clipping and focus order with real themes.

### Common actions

| Intent | Interaction and result | Error or edge case |
| --- | --- | --- |
| Capture | Ctrl/Cmd+N opens one field with a visible destination and Task, Chore or Log selector. Enter saves. Task starts open, Log records completed work. Preserve the CLI's existing completed default for `note`. | Never infer a shared destination from typed text. Show who can read the item. Keep a failed draft local and encrypted. |
| Navigate | Ctrl/Cmd+K searches all unlocked archives and commands. Ctrl/Cmd+F narrows the current view. Arrows move, Enter opens, Space completes, Escape backs out. | Disable single-key shortcuts during composition and text entry. Cancel stale searches and reject old results by generation. |
| Edit | Open details to change title, purpose, note, tags, parent, status, date, category or schedule. Show history with actor and recorded time. Ctrl/Cmd+Enter commits. | If the base changed while editing, show the current and proposed values for overlapping fields. Keep unrelated edits. Never overwrite silently from a stale form. |
| Organize | Move via picker or drag with a visible drop target. Shift-select for bulk classify, reschedule, close or retract. Show a count and destination. | Enforce existing parent and cycle rules. Restrict atomic bulk edits to one archive. Cross-archive copy requires an explicit preview and a new ID, with history and context excluded by default. |
| Delete | Delete appends a retraction with an editable reason. Explain children, linked rules and visibility first. Trash restores prior status. | Children keep their own state. Hide the affected rule, cancel its alarms and surface surviving children as roots. Restoring a chore requires confirming the next alert. Explain that history and backups retain old bytes. |
| Finish a chore | Click the circle, use Space or act on the notification. Show the recorded time and next occurrence. Undo addresses precisely this action. | If a peer already finished it, show who and when. A stale button cannot complete the next slot. |
| Inspect | Select a date, task or heatmap cell. Keep filters while moving between timeline, objective tree and inspector. | Empty results show which filter excluded items. Distinguish locked, offline, unavailable, no history and no scheduled work. |

### Categories, lists and shared work

- **Archive** owns access, keys, event stream and sync settings. Offer Personal and Work as private defaults. A shared list is a separate archive under the same account and storage, with an explicit membership list. Do not share an arbitrary filtered slice of an existing archive. A newly invited member must never receive unrelated history.
- **Category** is a named, reorderable grouping with an icon, optional color and optional parent. Allow many memberships per task or chore. Prevent cycles and cap depth at eight. Deleting a category removes its links and promotes children after preview. Renames keep stable IDs. A task can remain uncategorized.
- **Tags** keep their current free-form meaning. An objective remains a record with children. A **chore** is a task with a recurrence rule. Daily, hourly and weekly come from the rule. A one-off task can have a due date or one reminder without acquiring a series.
- **Saved views** combine archive, category subtree, tag, status, parent, repository, kind, cadence and date predicates with All, Any and Exclude groups. Store stable references, order, grouping and density. Allow private views spanning archives in private settings. A missing reference shows a broken filter and never widens results. Share a view only inside a single archive. Avoid arbitrary expressions.
- **Examples.** Daily work selects Work plus a daily or weekday cadence. Personal chores selects Personal plus recurrence. Home maintenance combines Household and the Maintenance category. Work without chores excludes recurrence. An item matching two views contributes once to Today, keyed by archive and item.
- **Shared behavior.** Assign to a member or leave open to anyone. Start with one completion per slot across the household. “Each member does this” creates per-member slots from the membership snapshot at the scheduled time. Preserve historical attribution after a departure. Alert only opted-in eligible members. Reassignment changes future responsibility and withdraws stale reminders. Expose this choice in the preview.

### Insights

Show a compact 7-day strip in chore details, a 13-week heatmap in Insights, and an optional full-year view. Each cell distinguishes no plan, paused, upcoming, missed, partial, completed and skipped through shape, pattern and text. On focus, show local date, timezone, counts and amounts. Enter opens the underlying slots. Also offer a weekday-by-hour matrix, planned versus actual times, completion latency and a work timeline grouped by objective. Count completed work separately from scheduled adherence. Never treat activity events as hours worked.

Define adherence as completed eligible slots divided by elapsed eligible slots, excluding skipped, paused, canceled and future slots. Display skips, late completions and misses beside it. For six elapsed slots with three done, one skipped and two missed, show **3/5, 60%, 1 skipped**. No denominator displays “No opportunities”. Credit late actions to the planned day and show actual time in History. Aggregate counts before dividing. Keep amounts separated by unit and goals separated by period. Compute on local data with an explicit reporting zone, current membership visibility and a selected date range. Make CSV export explicit about plaintext, archive and date range.

## Scheduling and reminder delivery

### Recurrence contract

Use a pure Rust engine for preview, reconciliation, history and all clients. Pass in a rule revision, a timezone database version, a bounded date window and relevant actions. Return slots and a continuation. No network, device clock reads or random IDs inside expansion. Ask for the next slot directly when arming a timer. Never append one task per tick.

| Control | Example | Semantics |
| --- | --- | --- |
| Specific time | Friday 16:30 | One date, optional notification, no automatic successor. Date-only tasks stay in local calendar space. |
| Elapsed interval | Every 90 minutes from 08:00 | Anchor instant plus integral intervals. The elapsed period stays constant across clock changes. A permitted hours filter suppresses out-of-window slots. |
| Local hours | Hourly from 09:00 to 17:00 on weekdays | Restart at 09:00 each eligible day. Use a half-open window, so the last slot is 16:00. Show the count before save. |
| Calendar | Daily at 08:00 and 20:00, every other Monday, last weekday of each month, every year | Use civil dates, named zone, selected weekdays, explicit week start and local times. For day 31 and leap day offer Skip or Last valid day. Show the policy. |
| Since completion | Replace the filter 30 days after finishing | One outstanding slot. Anchor the next to the accepted actual completion time. Skip advances from the skipped due date. A correction previews changes to open slots and preserves closed history. |
| Flexible target | Walk three times per week, drink six glasses per day | A period goal with optional reminder times. Reminders cease at the goal. Count distinct check-ins with stable operation IDs. Editing an amount supersedes that check-in. |
| Exceptions | Skip Friday, move this Saturday, pause through vacation, end after 12 slots | Apply exceptions to the original scheduled key. A moved slot keeps its identity. Document that an end count counts scheduled slots before skips. |

Use a validated rule editor with presets and an Advanced disclosure. Require a positive step, a valid start, at least one reachable time and a visible timezone. Bound expansion to 512 slots per page, reject sub-minute rules initially, and paginate dense previews. Support multiple times, a start and optional end, an explicit overnight window and one-time overrides. Avoid unrestricted recurrence strings until round-trip tests exist. A measured chore uses a validated unit, scale, integer amount and target. Decorations are a vector icon or emoji, text label, accent and optional sound. Cache glyphs by theme and scale. Keep attachments outside the first release.

**Time policy.** Default to a named IANA zone captured on creation. A shared chore has one schedule zone even when displayed in different local zones. Offer “Follow me” on personal schedules through a designated device that publishes a prospective zone revision on travel after confirmation. An offline laptop must not silently move other devices' schedules. Distinguish a local day from 24 elapsed hours. For a missing 02:30 move to the first valid local instant, for a repeated 01:30 use the earlier offset once. Coalesce colliding alerts while preserving slot identities. Show adjusted slots in preview. Store the original wall time, zone, chosen offset and resolved instant for acted-on occurrences. Recalculate unacted future times on timezone data changes. Test Denver spring and fall, Lord Howe's half-hour transition, skipped dates, UTC and crossing midnight on a flight.

**Identity and replay.** Use a tuple of archive, series, immutable schedule revision, nominal slot and optional responsible member. Calendar slots use the scheduled date and time in the rule zone, interval slots an ordinal, and completion-relative slots the preceding accepted action or initial anchor. Use the same key for local delivery, remote actions and chart counts. A new schedule revision starts at a specified boundary. “This time” writes an exception. “This and future” splits the rule at that boundary. A rename, icon change or reminder toggle never changes the slot key. Preserve earlier history and keep superseded actions inspectable.

| Action | Local effect after commit | Remote effect |
| --- | --- | --- |
| Done | Record once, withdraw alert, update measures and compute next due time. | Immediately publish the action. All eligible devices close the same slot. |
| Snooze | Choose 5, 10, 30 minutes or a time. Show a warning before crossing the next slot. Default to 10 minutes bounded by the next slot. | Share the new deadline for that responsibility. In a shared “anyone” task snooze only that member's alerts. |
| Skip | Close one slot with an optional reason. Keep the cadence. | Suppress that slot for the same scope as Done. |
| Dismiss banner | Close presentation only. Keep it due in Today. | No change. |
| Mute here | Withdraw local requests for this series or device. | Device preference only. |
| Turn reminders off | Cancel pending and delivered requests. Keep the routine in Today and Insights. | Sync the setting immediately. Show “Off here, pending elsewhere” until confirmed. |
| Pause or archive | End scheduling for a range or indefinitely. No misses during a pause. Resume at the next valid slot. | Invalidate future requests and refresh derived counts. Require edit rights for changes affecting everyone. |

**Conflicts.** Extend the reducer with explicit supersession references for corrections and observed revisions for rule edits. For simultaneous terminal actions on a single slot, Done wins over Skip, both win over Snooze, and equal outcomes count once with deterministic event-ID tie-breaking. Keep both in history. Undo names the event it reverses, so undoing one Done cannot erase another member's Done. Concurrent disable beats enable until a new enable observes the disable. Concurrent rule edits from the same base choose a deterministic winner, flag the losing revision for review and never arm both branches. Reconcile dependent completion-relative slots after a merge, retaining unmatched historical actions for review. Validate causality, permissions at the applicable membership revision and bounded reference depth. Require identical results across permutations and full replay.

### Desktop helper

Run one per-user, non-elevated helper for enrolled profiles, independent of the renderer. Offer login startup when enabling the first reminder. Closing the window releases the GUI. The tray or menu exposes next due, sync status, mute, Lock Vault and Quit Helper. Warn which deliveries stop on quit. Keep CLI-only operation available with explicit unlock and no background registration.

1. At startup, unlock, resume, system time change, timezone change, permission change or local commit, reconcile the affected series against a persisted delivery ledger. Maintain only a bounded queue of the earliest deadlines. Use an indexed disk range for the rest. Arm one OS wait for the nearest deadline, snooze expiry, retry or renewal. Sleep indefinitely when idle without a deadline or connection.
2. Serialize ownership with a per-user instance lock. A short transaction claims a unique delivery key comprising device, slot and alert revision with a bounded lease. Recheck schedule, membership, quiet hours, current action and lock state before dispatch. Stable OS identifiers permit replacement and cancellation. Record the result outside the claim transaction. A crash across the OS call can cause a duplicate banner. Reconcile pending requests by ID where supported. Never claim exactly-once display.
3. Route notification actions through the same validated command path as the GUI. Pass an opaque expiring handle, never a title, key or arbitrary command. Check profile, device, slot, revision and authority again. Handle cold activation, repeated clicks and obsolete callbacks without opening the full window. Show an error and retain the due item on write failure.
4. On wake, offer at most the latest still-actionable slot per rule, group older gaps into a single review and retain missed slots for charts. Never send a burst after sleep. Quiet hours defer or drop the banner per rule while preserving the scheduled time. Strong alarms are explicit per rule, subject to platform capability and permission. Include a test alert, delivery diagnostics and a direct route to system settings. For sensitive reminders support neutral labels and never infer an action from dismissal. No guarantee of delivery while powered down or of bypassing Focus.
5. Make delivery observable. The detail view distinguishes planned, registered, submitted, acknowledged, suppressed, stale and failed. An OS accepting a request does not prove the user saw it. Maintain a small redacted diagnostic ring with a clear action.

| Platform | Native implementation to validate | Fallback and acceptance |
| --- | --- | --- |
| Linux | User systemd unit or XDG autostart, session D-Bus [desktop notifications](https://specifications.freedesktop.org/notification/latest-single/), [timerfd](https://www.man7.org/linux/man-pages/man2/timerfd_gettime.2.html) via a narrow `libc` adapter with absolute realtime deadlines and clock-set cancellation. Listen for sleep and resume. | Check action capability and notification service restarts. Provide an in-app action sheet or tray entry when buttons are missing. Test GNOME, KDE, a minimal compositor and X11. No privileged wake timer by default. |
| macOS | Signed bundle, [SMAppService](https://developer.apple.com/documentation/servicemanagement/smappservice) login helper, [UserNotifications](https://developer.apple.com/documentation/usernotifications/scheduling-a-notification-locally-from-your-app) and [action categories](https://developer.apple.com/documentation/usernotifications/declaring-your-actionable-notification-types). Validate helper versus app notification identity. | Register a bounded horizon of one-shot requests. Cancel both pending and delivered identifiers. Verify activation with the window closed, denied permissions, sleep and app updates. Use ordinary notifications when stronger delivery is unavailable. |
| Windows | Per-user packaged startup, Rust `windows` bindings for [waitable timers](https://learn.microsoft.com/en-us/windows/win32/api/synchapi/nf-synchapi-setwaitabletimerex), time/power messages and a [Windows App SDK notification](https://learn.microsoft.com/en-us/windows/apps/develop/notifications/app-notifications/app-notifications-content) adapter. Validate package identity, COM activation and alarm scenario separately. | Prove action handling after a cold launch and per-request removal. Test Focus, high DPI, sign out, startup disabled and upgrades. Use a small native bridge if SDK bindings require it. Avoid an interactive system service. |

Prove one notification owner per platform. Do not arm a duplicate timer to emit a second banner when the OS already has that request. Prefer native delivery. Where a stronger alarm is unavailable, offer an explicit local sound while the helper is running with a visible Stop action and timeout. Test permission denial before enabling it.
