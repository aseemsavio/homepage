# linq for Safari

A minimal Safari Web Extension for [linq](../../README.md). It only saves the
active page: title, link, optional folder and tags. There is no search or
library browsing in the extension. Sign in uses your normal linq browser login.

## Behavior

- Toolbar click or `Option+Shift+L` (`Alt+Shift+L`) opens the save dialog with
  the active tab's title and URL prefilled.
- Folder and tag fields query `/api/autocomplete` and offer to create new
  values. Submitting calls `POST /api/items/quick`.
- The extension has no password form. Enter your linq server URL, then sign in
  through linq in a browser tab. The extension asks Safari for permission for
  that one server origin before opening the tab.
- Disconnecting clears the local token and drops the server host permission.
- No images or remote code are loaded by the UI. Icons are local PNGs.

## Source layout

- `extension/manifest.json`: Manifest V3 definition. Safari 16.4 or later.
- `extension/background.js`: service worker. Owns the optional host permission
  and API requests, runs the login handoff and stores the Bearer token.
- `extension/popup.html`, `popup.css`, `popup.js`: connect and save UI.
- `extension/connect.js`: injected into the linq `/extension/connect` page to
  read the minted extension token from the DOM and hand it back.
- `extension/icons/`: generated 16 to 512 px PNG icons.
- `scripts/validate.mjs`: dependency-free manifest, icon, CSP and JS syntax
  checks (Node 18+).
- `scripts/generate-xcode.sh`: wraps the source with Xcode's
  `safari-web-extension-converter`, optionally builds it with `xcodebuild`.

## Validate

```bash
node extensions/safari/scripts/validate.mjs
```

The GitHub Actions `extension` job runs this and the macOS wrapper build only
when `extensions/safari/**` changes.

## Build and install (macOS with Xcode)

```bash
extensions/safari/scripts/generate-xcode.sh --build
```

This runs `xcrun safari-web-extension-converter` into `extensions/safari/build/`
(ignored by git) and builds an unsigned debug app at:

```text
extensions/safari/build/DerivedData/Build/Products/Debug/linq.app
```

To install:

1. Open the generated app once (`open extensions/safari/build/DerivedData/Build/Products/Debug/linq.app`).
2. In Safari, enable unsigned extensions for local development if needed
   (Develop > Allow Unsigned Extensions; this resets when Safari quits), then
   enable `linq` in Safari Settings > Extensions.
3. Open the extension popup, enter your linq server URL, and choose **Sign in**.
   Complete the normal linq login in the opened tab. The popup then shows the
   save dialog for the active page.

For a distributable build, open
`extensions/safari/build/linq/linq.xcodeproj` in Xcode, set your team and
bundle identifier, and archive. `BUNDLE_ID` (default
`io.github.aseemsavio.linq`) must end in `.<APP_NAME>` so the app and extension
bundle identifiers share the parent prefix Xcode requires.

The script defaults to `APP_NAME=linq`, `BUNDLE_ID=io.github.aseemsavio.linq`,
`CONFIG=Debug`. Override them in the environment if you like.

## Server side

- `POST /api/extension/connect` (cookie session only) mints a stateless HS256
  Bearer token bound to `PUBLIC_ORIGIN` with the same lifetime as the browser
  session (`SESSION_TTL_HOURS`, default 30 days). No database row is stored.
- Disconnecting clears the extension's local token.
- Mutating `/api` requests from extension origins require a Bearer token.
  Extension CORS preflights are limited to extension schemes and the methods
  and headers this extension uses. Web origins are unchanged and still subject
  to the same-origin/Origin checks.
- Rotating `SESSION_SECRET` invalidates all tokens. See
  [docs/CONFIGURATION.md](../../docs/CONFIGURATION.md) and
  [docs/API.md](../../docs/API.md).
