# Priorities

Ranked tiers for ongoing web-platform work. Open gaps and feature work live in [GitHub issues](https://github.com/tinybrowser-dev/tinybrowser/issues).

## Target

Aim for end-to-end testing usability covering what developers actually use in modern web apps. For WPT conformance, the target per area is **Firefox or Chromium parity, whichever is lowest** (`min(Firefox, Chromium)`), not 100%.

Summary failure counts only include subtests from files that register tests. Areas where files abort early with `ERROR` (for example `css/css-typed-om` and `trusted-types`) hide their real gap, so check the corpus count before ranking work.

## P0

Ordered by current priority:

1. **MV3 extensions** - Browser MCP and uBlock Origin Lite end to end, with their prerequisites: service workers and page-facing WebSockets
2. **WebCrypto** - replace P-256/SHA-256-only gates in `crypto.js` with an algorithm registry covering AES-GCM/CBC/CTR/KW, HKDF, and HMAC/PBKDF2 with SHA-1/384/512 ([#700](https://github.com/tinybrowser-dev/tinybrowser/issues/700))
3. **CSS layout and CSSOM** - `css/cssom`, `css/cssom-view`, grid, flexbox, tables, display, overflow, and `css/css-typed-om` (`CSSStyleValue` subclasses, `CSS.*` factories, `attributeStyleMap`) ([#748](https://github.com/tinybrowser-dev/tinybrowser/issues/748))
4. **HTML forms, tables, and semantics** - controls, validation, submission, table DOM methods (`insertRow`, `insertCell`, `createTBody` in [#684](https://github.com/tinybrowser-dev/tinybrowser/issues/684)), script and timer plumbing
5. **Selectors** - `:has()`, `:is()`, `:not()`, `:where()`, pseudo-classes and invalidation
6. **DOM events, parsing, and cross-tab messaging** - `dom/events`, `domparsing`, `dom/ranges`, `Element.getHTML`/`ShadowRoot.getHTML` + `serializable` ([#553](https://github.com/tinybrowser-dev/tinybrowser/issues/553)), cross-tab `MessageEvent.source` and Web IDL receiver checks on `Window` operations (`stop`, `focus`, `blur`) ([#732](https://github.com/tinybrowser-dev/tinybrowser/issues/732))
7. **Fetch, XHR, and CSP tail** - `fetch/metadata`, XHR CORS/`withCredentials`/opaque origins ([#493](https://github.com/tinybrowser-dev/tinybrowser/issues/493)), worker module/import loads ([#492](https://github.com/tinybrowser-dev/tinybrowser/issues/492)), remaining CSP directives and `frame-ancestors`/`X-Frame-Options` ([#494](https://github.com/tinybrowser-dev/tinybrowser/issues/494), [#441](https://github.com/tinybrowser-dev/tinybrowser/issues/441))
8. **Cross-cutting** - `webidl`, `infrastructure`, `mimesniff` (including `Blob.type` normalization in [#553](https://github.com/tinybrowser-dev/tinybrowser/issues/553)), `encoding` tab crashes and detection ([#700](https://github.com/tinybrowser-dev/tinybrowser/issues/700)) (fix through the feature that exposes the bug)

## P1

`urlpattern`, `compression` (`CompressionStream`/`DecompressionStream`), `navigation-api`, `custom-elements`, `shadow-dom`, `selection`, `clipboard`, `uievents`, `focus`, remaining `IndexedDB` (indexes, cursors, upgrade blocking), `streams`, `FileAPI`, `trusted-types`, `locks`, `import-maps`.

## P2

`editing/run` (`execCommand`), tentative specs (`fetch/h1-parsing`, `domparsing/tentative`), `css/css-anchor-position` (check Firefox parity and Stylo flags first), post-quantum WebCrypto (`encap_decap`, ML-*), page-facing WebAssembly, WebMCP, AI APIs.

## Skip

Hardware APIs, human window/modal chrome, realtime media/GPU, OS/browser UI.
