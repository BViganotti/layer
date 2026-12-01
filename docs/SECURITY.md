# Security model

Layer is a local tool that executes complex parsers on untrusted files and
serves a browser UI. This document states the threat model and the controls that
are actually implemented.

## Trust boundaries

- The mesh/G-code operator is the local user.
- Uploaded files are untrusted input.
- The browser is the user's own browser on the same machine.
- The loopback network is not trusted to be private: other local processes can
  connect to `127.0.0.1`, so authentication matters.
- There is no cloud, remote API, telemetry, or printer connection.

## What Layer protects against

### Other local clients

The server binds only to `127.0.0.1` (not `0.0.0.0` or `::`) and requires a
128-bit token generated from `/dev/urandom` with a time/pid/RNG fallback. The
token can be supplied:

- once in the launcher URL, which sets an `HttpOnly; SameSite=Strict` cookie;
- as `X-Layer-Token` for non-browser clients;
- as `?token=` on any request.

All assets and APIs require it. The token is never logged, stored in a file, or
sent anywhere.

### DNS rebinding and hostile Host headers

Every request must carry a `Host` whose host part is `127.0.0.1`, `localhost`,
or `[::1]`. Requests with another Host get `400`. This blocks a malicious page
that rebinds its own DNS name to loopback from using the Ambient authority of a
local server.

### Cross-site scripting

The UI is static, original HTML/CSS/JS with:

- no inline script or event-handler attributes;
- no `eval`/`new Function`;
- text inserted through `textContent`, not `innerHTML` with user data;
- a strict CSP: `default-src 'self'; img-src 'self' data:; style-src 'self';
  script-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none';
  frame-ancestors 'none'`;
- `nosniff`, `no-referrer`, `X-Frame-Options: DENY`.

The CSP deliberately forbids `unsafe-eval`; the Playwright test accommodates
this by polling locators from Python instead of using injected JavaScript.

### Resource exhaustion

Hard bounds:

- HTTP request line 4 KiB, 80 headers × 8 KiB, query 2 KiB / 32 params;
- request body 64 MiB, 32 concurrent connections, 16 SSE clients;
- JSON depth 32, nodes 200,000, string 1 MiB, input 8 MiB (settings body 512 KiB);
- STL/OBJ 1.5M triangles, 4.5M vertices, 128 MiB
  (`load_mesh_named` limits; the HTTP upload is capped separately);
- G-code 64 MiB, 4M lines, 4 KiB/line, 4M moves;
- slice layers 20,000; infill paths 100k/layer; support paths 20k/layer;
- offset edges 20,000 and events 200,000.

The queue is one job at a time; uploads and slice requests return `409` while a
job runs. SSE clients are bounded; sending to a closed client removes it.

### Network framing bugs

Responses use `Content-Length` and `Connection: close`, except SSE, which uses
chunked framing with a heartbeat. Accepted sockets are forced to blocking mode
because macOS/BSD can inherit non-blocking mode from the listener; before this
fix, G-code responses larger than the send buffer were truncated at ~327 KB.
A regression test requires the full body and exact `Content-Length`.

### Parser memory safety and panics

Every parser is Rust safe code with no `unsafe`. Malformed input returns an
error or a bounded warning. A deterministic corpus runs >2,000 malformed
mesh/G-code cases and >1,000 malformed JSON cases, with zero panics. No
allocation is made from an attacker-declared count without a limit.

## What Layer does not protect against

- **Same-user local processes.** Any process running as the same user can read
  the launcher's terminal output, inspect browser state, or scan loopback. The
  token stops accidental/other-origin access, not a malicious local user.
- **Browser extensions or malware.** They have the user's authority.
- **TLS.** The server is HTTP on loopback; there is no certificate or HTTPS. The
  token is visible in the initial URL and can appear in local browser history.
- **Filesystem privacy.** Uploaded files are held in memory only; Layer never
  writes them to a project directory unless the user downloads an export.
- **Printer safety.** Generated G-code is not certified for any machine. The
  simulator is a model; all physical limits and heating must be verified by the
  operator. Layer does not control a printer.
- **Supply chain.** There are no external crates, but the Rust toolchain and the
  optional Playwright test environment are outside the repository's control.

## Reporting

This is a local hobby/engineering project without a security response team. If
you find a flaw, open a GitHub issue with a minimal reproduction and avoid
including personal paths or tokens. There is no bug bounty and no CI pipeline.
