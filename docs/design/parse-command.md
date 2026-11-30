---
type: design-doc
title: Add a parse command
status: converged
date: 2026-11-30
dimensions:
  - slug: crypto-boundary
    status: decided
    choice: decrypted-input
  - slug: attachments
    status: decided
    choice: write-to-dir
  - slug: output-shape
    status: decided
    choice: json-only
  - slug: schema-provenance
    status: decided
    choice: ship-schema
---

# Add a parse command

## Context

mdmc decomposes mail on the way out (`compile` turns markdown into a message)
and, for one special case, on the way in (`decompile` turns a forwarded original
into a snapshot note). opencode-pgp — a thin email client for opencode — needs
the general inbound case: given a decrypted message, hand back its parts (body,
attachments, threading headers) as structured data so the harness can build a
prompt and pass attachments to opencode.

The pieces already exist in `decompile.rs`: `resolve_input` (stdin / path /
Message-ID), `parse_message` (rejects non-message input), `split_attachments`,
`render_body` (text verbatim, else HTML → markdown via pandoc), `build_fields`
(subject, message-id, from, to, cc, date, in-reply-to, references), and
`sanitize_name`/`disk_name`. A `parse` command is a thin JSON sink over those
helpers, not a new parser. The one code gap is that `Attachment` lacks a
`content_type` field (its docstring claims one); `parse` adds it via
`part.content_type()`.

The command is named `parse` — the natural complement to `compile`
(`compile`: markdown → message; `parse`: message → parts). `decompose` is
rejected because it is a near-homonym of `decompile`, which means something
different.

## Goals

- Expose the existing decomposition as a machine-readable command, so a caller
  (opencode-pgp) that owns gpg itself can get a message's parts without
  reimplementing MIME parsing.
- Preserve `decompile` and `view` unchanged.

## Non-goals

- Any gpg/OpenPGP handling — crypto stays with the caller.
- Replacing `decompile` (note filing) or `view` (display); those keep their roles.

## Dimensions

## crypto-boundary

Where does the PGP/OpenPGP step live?

- `decrypted-input` — `parse` takes an already-decrypted RFC 5322 message, the
  same contract as `decompile`/`view`. gpg stays with the caller (opencode-pgp),
  which must do the signature check explicitly.
- `gpg-aware` — `parse` also decrypts and verifies. Convenient, but folds the
  security-critical `VALIDSIG` check into a mail compiler and blurs mdmc's
  "never touches crypto" boundary.

Rationale: `decrypted-input` — mdmc is a markdown mail compiler, not a crypto
tool; the signature check is exactly the gate the caller wants to control, and
`decompile`/`view` already establish the decrypted-input contract.

## attachments

How the attachment bytes are delivered to the caller.

- `write-to-dir` — write each attachment's bytes to `--attachments-dir`, and
  report the sanitized on-disk name in the JSON. Reuses the existing
  `split_attachments` write loop.
- `base64-inline` — embed bytes as base64 in the JSON. No file I/O, but doubles
  large binaries and re-serializes what `decompile` already writes to disk.
- `names-only` — report names and content types, no bytes. The caller re-reads
  from a maildir; but the caller only has the decrypted message, not a maildir
  path.

Rationale: `write-to-dir` — it reuses the existing write loop and matches the
caller's need (a scratch file to hand opencode via `--file`); inline base64 is a
needless round-trip for binaries.

## output-shape

Is the output always JSON, or does `parse` follow the `--json` flag convention?

- `json-only` — the command always emits JSON on stdout. There is no meaningful
  plain form: `view` already covers human-readable markdown.
- `json-flag` — plain default plus a `--json` opt-in, matching `search`/`address`.
  A plain form for "parts" does not exist, so the default would be a
  second-rate `view`.

Rationale: `json-only` — `parse` is machine-facing; the plain rendering already
lives in `view`, so a `--json` flag would invent a default that duplicates it.

## schema-provenance

Where the parse output contract lives.

- `ship-schema` — add `SchemaType::Parse` and ship `parse.schema.json` via
  `mdmc schema`, alongside `mail-draft`/`mail-snapshot`.
- `doc-only` — describe the shape in prose only. Fine for a stable contract, but
  mdmc already ships schemas, and a machine-readable contract is what a
  machine-facing command wants.

Rationale: `ship-schema` — it matches the existing shipped-schema pattern and
gives the caller a schema to validate against.

## Interdependencies

`crypto-boundary` is the load-bearing decision: with `decrypted-input`,
opencode-pgp still shells to gpg and pipes the result to `mdmc parse -`, so the
harness's Rust surface stays gpg-status parsing, not MIME parsing. `attachments`
and `output-shape` are independent of it.
