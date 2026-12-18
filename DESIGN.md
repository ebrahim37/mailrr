# Mailrr · Phase 1

Keep the mailbox quiet and compact. The folded M, violet primary actions and lavender selection carry the identity. Reserve amber for stars. Use deterministic, locally generated initials for all senders. Match avatar dots to sidebar account letters and omit them in account-specific views. Center the leading unread dot vertically against the avatar and reinforce it with heavier text.

- Use the root tokens in `src/mail.module.css`. Pair light and dark values with `light-dark()` and inherit the system color scheme unless the user overrides it. Check both themes.
- Use locally served Inter, 12px metadata, 13–14px controls and 14.5px reading text (16px on phones). Keep subjects prominent and previews to one line. Let message content wrap.
- Work in 4px increments around an 8px gap. Use 1px separators between continuous panes, 7px control radii and 17px Lucide icons. Reserve floating shadows for overlays. Compose and Send use a subtle bevel and depress on activation.
- Keep the list and reading pane independently scrollable with overscroll disabled. Use 86px message rows and 18px reader gutters across screen sizes. Left-align the thread and cap only body text at 800px. Use 16px between thread sections. Below 1051px, move navigation into a drawer. At 760px and below, show one view at a time. Preserve direct message links and safe areas. Full-screen compose hides the mailbox and tracks visual viewport height and offset while typing.
- Give icon buttons accessible names, visible focus and touch alternatives. Keep transitions near 120ms and honor reduced motion. Use native controls and Base UI menus.
- Colocate CSS Modules with React components. Keep the editor lazy. Use stable hash links and shared message records across views. Mock received content is text. Future received HTML requires sanitization and sandbox isolation.
- Link the wordmark to the unified inbox. Keep pagination beside the filters and keep selections across pages. The checkbox selects the visible page. The explicit Select all action covers all results. Advanced search writes editable operators into the global search field.
- Use native dialogs for preferences, search and scheduling. Keep scheduled mail under Sent and show the chosen local date and time in the reader. Only simulate delivery during this phase.
- Persist only theme and messages per page in localStorage. Keep native keyboard navigation and Escape dismissal. Dismiss dialogs on backdrop taps and leave the compose draft intact.
- On mobile, use 40px form controls, consistent visual sizing for labels, editable text and placeholders. Keep mobile inputs at 16px with Inter x-height adjusted to match the labels. Search times use local time with an inclusive start and exclusive end.
- On mobile, keep the mail filter row at 40px and settings tabs at 30px. The editable surface fills the compose body. Update draft feedback on committed field changes so sender selection survives mobile picker interactions.
- Keep theme selection in the sidebar and page size in the message range menu, including single-page results. Label the editable sender field Address and keep the verified domain visible.
- Use the same checkbox offset on desktop and mobile. Match account letters and virtual folder colors across navigation and Settings. Keep search operators visible in the search field and expand Date range for active time filters.
- Align Compose and Advanced Search text fields on a shared baseline with 54px labels and an 8px gap.
- Center compose row contents vertically, including the To label alongside Cc / Bcc. Use the control radius and at least 8px inline padding on dropdowns and disclosure summaries so focus rings clear the text.
