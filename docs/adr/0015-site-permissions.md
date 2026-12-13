# ADR 0015 — Site permissions

- Status: Accepted
- Date: 2026-12-13
- Builds on: ADR 0003 (threading), ADR 0008 (service worker), ADR 0013 (settings page), ADR 0014 (downloads)

## Context

Pages ask for the camera, microphone, location, notifications, the clipboard and more. Without a handler
WebView2 shows its own prompt, an HTML popup that doesn't match Drift's chrome, and Drift can't list or
change the answers. Chromium also blocks a page's second download without a click until the user allows
"multiple automatic downloads"; Drift had no way to ask, so those downloads were blocked (ADR 0014).

## Decision

- **The engine handles `PermissionRequested`** and holds each request with a deferral until the app answers
  (`Engine::answer_permission`). Requests from frames arrive here too; the origin is the requesting frame's.
  Kinds Drift doesn't know, and addresses without an origin, are denied at once and not saved.
- **Answers belong to an origin** (`https://host`, plus the port if it isn't the default). Allow and Block
  are saved; closing the prompt or leaving the page denies this time only.
- **Stored twice.** `drift.db` (`site_permissions`, migration 0006) is the list Drift shows and the source of
  truth. The engine's profile gets the same answer (`SavesInProfile`, `SetPermissionState`), so
  `navigator.permissions.query` reports it and the engine doesn't ask again. At startup the stored answers
  are given to the profile again, in case it lost them. Requests the profile doesn't answer itself are
  answered from the stored list without a prompt.
- **The prompt** is a native popup under the site chip (Direct2D, no activation, like the downloads flyout):
  "site wants to … Block / Allow", with × to close it. A site's requests made together (camera and
  microphone) share one prompt. Each tab keeps its own prompts; only the active tab's is shown, and none
  while Drift is in the background or in full screen. A navigation in the tab dismisses its prompts; so do
  closing, discarding and an engine restart. Answering a site in one tab also answers the same requests
  waiting in other tabs.
- **Managing answers.** The lock (or warning) at the start of the site chip opens the site's info in the
  same popup: whether the connection is secure, and each stored permission with Allow / Block and × (ask
  again), "Reset permissions" and "Site settings". `drift://settings` has a "Site permissions" section with
  every site (Allow / Block / Ask per permission, Reset per site). Page messages are checked as in ADR 0009;
  an origin must be written exactly as Drift stores it.

## Consequences

- Answers are per origin, as in Chrome: `http` and `https` of a site, and different ports, are separate.
- There is no "allow this time" choice and no quiet prompt for notifications without a click.
- Notifications use the engine's default display (Windows notifications).
- Checked in the real app: notifications, location, multiple downloads, answers kept across a restart,
  the site info, and changes and reset from the settings page. Not checked: camera and microphone sharing
  one prompt (the test machine has no camera); it is covered by unit tests.
