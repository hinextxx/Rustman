# Rustman UI Guidelines

## Direction

Visual thesis: a calm, precise native workspace with dense readable controls,
quiet surfaces, and a single accent for the next meaningful action.

Content plan: navigation identifies the protocol; connection controls establish
the target; the primary workspace edits operations; the result and log explain
what happened. Inspectors provide optional context, not competing primary actions.

Interaction thesis: retain native control feedback, native scrolling and popover
transitions. Preserve scroll positions across updates and return focus after menu
dismissal. Do not introduce decorative animation into editing or monitoring.

## Component Roles

Use GPUI Kit controls and theme tokens first. Shared Rustman helpers compose
these controls; they must not duplicate their interaction or rendering engines.

| Role | Baseline |
| --- | --- |
| Connection/form Input, Select, Button | Medium, 32 px |
| Main action | At least 88 px wide; primary while idle, appropriate stop/cancel variant while active |
| Workspace TabBar | Native Segmented, Medium, 32 px; horizontal scrolling; persistent per-strip handle |
| Inline editor toolbar action | Small or XSmall; do not enlarge table cell controls to form size |
| Icon navigation | 38 px rail, 32 x 40 px button, 24 px icon |
| Section icon | 32 px tile with centered 24 px icon |
| Workspace / working-panel padding | 8 px, owned by one layer; no nested padding stacks |
| Working-panel / control gaps | 8 px; label-to-control gap 4 px |
| Result / connection status strip | At least 32 px, 8 px horizontal inset/gap, 4 px vertical inset; wrap instead of clipping long outcomes |
| Explanatory sections | 12-16 px when needed; keep controls readable |
| Empty state | 32 px icon, small heading, extra-small wrapping explanation; centered when space permits, scrollable when it does not |
| Notification | Whole-window horizontal center; bounded to window width |

Do not display static Pure Rust / Rustman core branding in connection toolbars.
Keep meaningful capability, readiness, connection and error state visible.
Use native flex wrapping against the actual pane width; do not inflate minimum
window dimensions or shrink typography to fit connection controls.

Connection fields use a usable-minimum flex basis, not their comfortable width:
native flex decides wrapping before shrinking. Measure the label and a stable
representative value in the theme font, reserve native padding/accessory space,
then grow to a bounded comfortable width. Do not derive geometry from a live
password, address or serial path. Long values remain editable with native input
scrolling; complete select options remain available in the native popup. Keep
Connect/Working/Disconnect widths stable. Place related endpoint and framing
controls in one flow instead of hard-coded primary/secondary rows. Keep serial
safety notices visible outside that flow. The narrower Local Services inspector
may wrap these same fields without changing their state or semantics.
GPUI Kit 0.7 aligns Medium button text with Medium inputs/selects (`text_sm`).
Connection actions retain their conservative `text_base` width budget to keep
Connect/Working/Disconnect geometry stable through the dependency upgrade.
Do not shrink an action below its actual label, padding and accessory budget.
For compact selects with long options, use the native `Select::menu_width` to
keep the popup readable independently of the trigger width. Do not enlarge the
toolbar's minimum field budget just to fit every option label.

Keep existing theme typography: normal control text, small section headings,
extra-small hints, and monospace only for code/data. Use foreground for necessary
labels and muted foreground for supporting information. Use native theme borders,
secondary surfaces and radii; do not hard-code light/dark colors.

## Shape Tokens

- `Theme.radius`: 8 px for native buttons, inputs, selects, navigation rows,
  inner surfaces, and segmented tab selection backgrounds.
- `Theme.radius_lg`: 12 px for workspace cards, dialogs, and notifications.
- Small tags use half the control radius; native checkbox and menu radius limits
  remain under gpui-component's control. Switches retain their native pill shape.
- Reapply shape tokens after loading any color preset so light/dark changes do
  not reset geometry. Theme colors and typography remain independent.
- Use `navigation_list_item` for collection, request, environment, history,
  schema, and subscription items. Its native selected border inherits the radius.
- Do not round table cells, grid selection backgrounds, or inner seams of native
  ButtonGroup/DropdownButton controls. Round the group's outside corners only.
- Method/URL and other independent connection inputs use `connection_fields`:
  centered controls with an 8 px gap and no additional field-level border or
  background. Do not wrap already-bordered Input/Select controls in a touching
  second outline or add a separator through their rounded corners.
- Custom surface rounding reads the same theme tokens. Bounded workspace cards
  clip their child backgrounds so headers cannot cover the outside corners.

## Layout Contracts

- Fill containers propagate `flex_1`, `min_h_0`, and `min_w_0` through the layout.
- Fixed headers and toolbars do not shrink. Editors fill their bounded viewport.
- Forms align controls, not the top of a label plus control group.
- Empty states must not paint over headers or adjacent panes. Center their full
  content including actions; overflowing content starts at the top and scrolls.
- Logs, tables, editors and long forms own separate bounded scroll viewports.
- Menus use native `PopupMenu::action_context` to restore workspace focus.
- Keep narrow windows useful with scrolling, not clipped controls or inflated
  minimum window sizes. Do not shrink text to disguise overflow.

## Deferred Dialogs and Retention Feedback

- A callback that already receives `&mut Window` may open a native dialog directly.
  A context-only callback must use `open_deferred_dialog`; never synchronously
  reacquire the same window with `cx.update_window` to open a dialog.
- Fixed-width report/code dialogs clamp their width to the current viewport.
- Short connection forms use protocol-sized, bounded native scroll bodies;
  reserve a long body only for fields that need it. Generated-code panes grow
  within a bounded line budget instead of reserving a tall pane for a short cURL.
- Name icon-only actions by their owner and purpose, including collection,
  request, environment and variable menus. A tooltip does not replace an
  accessibility label. Menu dismissal must preserve workspace focus.
- Recovery offers Stop active work as well as Retry/Discard. Stop must never
  connect an idle session or start a new execution, including after repeated clicks.
- Evicted response payloads show a typed retention notice, not placeholder bytes
  masquerading as a server body. Hide payload actions and reject file export until
  another response is received. Logs disclose recent-only storage and labeled previews.
