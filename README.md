# mdmc

mdmc compiles markdown drafts into RFC 5322 email. It never sends.

A draft is a markdown file with YAML frontmatter that holds the envelope
(account, subject, recipients) and the message body below it. `mdmc new`
creates the draft; `mdmc compile` compiles it to MIME and delivers it to stdout, a
named folder, or an account's drafts maildir.

## Features

- Markdown body converted with pandoc: to HTML (with a template, Lua filters,
  and a CSS theme) or to plain text.
- An embedded email template, filter, and theme are used by default, so HTML
  email works without extra setup. Override them per draft or per config, or
  disable them with `pandoc-raw`.
- OpenPGP signing and encryption (PGP/MIME, RFC 3156) via gpg.
- A message-id is assigned at `new` time and reused on every `compile`, so
  recompiling is idempotent.
- `decompile` turns a raw message back into a markdown snapshot note (the read
  side): text/plain verbatim, or text/html via pandoc, with attachments
  extracted.
- Frontmatter is validated against a JSON Schema shipped with the binary.
- Delivery is to stdout (`--stdout`), a `[folders]` entry (`--folder`), or the
  account's drafts maildir. Never to an SMTP server.

## Install

```sh
cargo install --path .
```

Or build the Nix package from the flake:

```sh
nix build
```

Man pages for every command and subcommand are installed to
`share/man/man1/` (`man mdmc`, `man mdmc-new`, `man mdmc-list-drafts`, …).

For development, use devenv. The shell is wired to a purely local environment —
it never touches `~/.config/mdmc` or `~/Mail`. `dev-setup` copies the committed
`dev/` fixtures (a fake maildir, a sample draft, and a config) into `.dev-state/`
(a git-ignored working copy) and indexes them with notmuch, so tests mutate the
copy, not the committed assets:

```sh
devenv shell
dev-setup      # populate .dev-state and index it with notmuch
dev-teardown   # wipe .dev-state to reset
```

## Usage

Create a draft:

```sh
mdmc new --account rmsams-gmail --to "a@example.com" --subject "Hello" --format html --body "Hi **there**."
```

Reply to a message by Message-ID — the original is resolved from the maildir
tree and the envelope is auto-filled (sender in `to`, `Re:`-prefixed subject):

```sh
mdmc new --account rmsams-gmail --reply 20260101.123456.abc@x1g11
mdmc new --account rmsams-gmail --reply-all 20260101.123456.abc@x1g11
```

`--reply` addresses the sender only (and refuses `--to`/`--cc`); `--reply-all`
also fills `cc` with the original recipients (minus the sender and your own
address). With `--reply-all`, an explicit `--to`/`--cc` overrides the
auto-filled value, and `--subject` overrides the auto-filled value in either
mode.

Forward a message by Message-ID — the recipient is explicit and the original
is embedded (headers + body, unquoted) at compile time, with a `Fwd:`-prefixed
subject:

```sh
mdmc new --account rmsams-gmail --forward 20260101.123456.abc@x1g11 --to "a@example.com"
```

Use `--forward-attach` instead to embed the full original message (headers,
attachments and all) as a `message/rfc822` attachment — proper MIME
forwarding.

Open a draft in `$EDITOR` — by slug, path, or Message-ID. When the Message-ID
has no markdown draft yet, it is imported from the account's drafts maildir.
With no argument, it opens an interactive picker. `--compile` compiles the
draft back to the drafts maildir after the editor closes (instead of printing
the path). `--editor <name>` selects a named editor from `[editors]`:

```sh
mdmc draft                       # pick a draft, then open it
mdmc draft hello
mdmc draft abc123@x              # import from the drafts maildir if absent
mdmc draft abc123@x --compile    # ...and compile back to the drafts maildir
mdmc draft hello --editor obsidian
```

Compile it and print to stdout:

```sh
mdmc compile hello --stdout
```

Compile it and deliver it to the account's drafts maildir:

```sh
mdmc compile hello
```

A draft already marked `sent` is refused unless you pass `--again` (recompile a
sent draft):

Sync draft status with the maildirs (forward-only): mark drafts `pending` when
their message-id is in the account's drafts maildir, and `sent` when it is in
the sent maildir:

```sh
mdmc reconcile
```

List drafts or snapshots to stdout:

```sh
mdmc list drafts               # draft file paths
mdmc list snapshots            # snapshot file paths
```

Or interactively pick one (or several with `--multi`), printing one path per
line:

```sh
mdmc pick drafts
mdmc pick snapshots
```

`list` supports `--json` for structured output.

Print the effective (merged, resolved) config as TOML:

```sh
mdmc config
```

Decompile a message to a markdown snapshot note — by Message-ID (scanned from
the maildir tree), by file, or from stdin:

```sh
mdmc decompile 20260101.123456.abc@x1g11
mdmc decompile ./raw.eml
notmuch show --format=raw id:20260101.123456.abc@x1g11 | mdmc decompile -
```

`--stdout` prints the note instead of writing it to `paths.snapshots`.
`--snapshots-dir <dir>` and `--snapshot-assets-dir <dir>` override the
configured `paths.snapshots` and `paths.snapshot-assets` locations.

View a message as markdown on stdout — for reading in a terminal markdown
renderer — with no attachment extraction and no `cid:` rewriting. By default it
prints a full snapshot note (frontmatter + body); `--body-only` prints just a
subject/meta header + body:

```sh
mdmc view 20260101.123456.abc@x1g11
mdmc view ./raw.eml
notmuch show --format=raw id:20260101.123456.abc@x1g11 | mdmc view -
mdmc view 20260101.123456.abc@x1g11 --body-only | glow
```

None of these commands send. Sending is left to the tool that owns the
delivery maildir, or to an SMTP client that reads RFC 5322 from standard input.
For example, pipe the compiled message straight into msmtp:

```sh
mdmc compile hello --stdout | msmtp --read-envelope-from --read-recipients
```

Run `mdmc new --help` or `mdmc compile --help` for the full option list.

## Configuration

mdmc reads its config from `--config PATH`, or a `.mdmc.toml` in the current
directory (or any parent), or `~/.config/mdmc/config.toml` as a fallback. A
local `.mdmc.toml` merges over the global one, and relative paths resolve
against the config file's directory.

```toml
[paths]
source = "~/mail/drafts"             # where markdown drafts live (required)
attachments = "~/mail/attachments"   # bare-filename base for embeds and attachments (required)
pandoc_data = "~/.local/share/pandoc"
mail = "~/Mail"                      # maildir root for decompile Message-ID lookup
snapshots = "~/mail/refs"            # where decompiled snapshot notes live

[accounts.rmsams-gmail]
from = "rmsams@gmail.com"
realname = "Robert Sams"
drafts = "~/Mail/example/Drafts"     # delivery maildir
sent = "~/Mail/example/Sent"         # sent maildir (for reconcile)
signing_key = "0x12A96FA9"           # gpg key for signing
encrypt_to = "0x12A96FA9"            # optional; defaults to signing_key

[folders]
refs = "~/Mail/example/Reference"

[lookup]
page_size = 7                        # picker rows (default 7)

[defaults]
account = "rmsams-gmail"
css = "email"                        # name or path; html only
template = "email.html"              # name or path
lua-filters = ["email"]              # names or paths

[[editors]]
name = "emacs"
command = "emacsclient -t \"$@\""

[[editors]]
name = "obsidian"
command = "obs open path=\"$1\""
```

An editor is a `sh -c` command string with the file path available as `$1`/`$@`.
`mdmc draft` uses `--editor <name>`, else the first `[[editors]]` entry, else
`$EDITOR`.

An asset name without a `/` resolves under `pandoc_data` (filters, templates,
and CSS themes). A value with a `/` is a path and is used directly.

Embed and attachment references resolve by shape: a bare filename (`foo.png`)
resolves under `paths.attachments`; a path with a `/` resolves relative to the
draft's directory; `~` resolves against home; an absolute path is used as-is.

## Draft format

The frontmatter fields:

```yaml
---
title: "Hello"
type: mail-draft
status: draft
account: rmsams-gmail
format: html            # text (default), html, or plain
subject: "Hello"
to:
  - a@example.com
sign: true              # optional: sign with the account's key
encrypt: true           # optional: encrypt to the recipients
template: email.html    # optional override
css: email              # optional override
lua-filter: email       # optional override
pandoc-raw: true        # optional: skip template, filter, and css
---

Body goes here, as markdown.
```

See `docs/spec.md` for the design, and `docs/rfcs.md` for how the tool handles
the relevant email RFCs.
