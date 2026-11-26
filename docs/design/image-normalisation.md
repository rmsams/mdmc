---
type: design-doc
title: Compile-time image normalisation
status: converged
date: 2026-11-26
dimensions:
  - slug: backend
    status: decided
    choice: magick-shell
  - slug: hook-point
    status: decided
    choice: mime-build
  - slug: scope
    status: decided
    choice: inline-and-attach
  - slug: formats
    status: decided
    choice: web-normalise
  - slug: persistence
    status: decided
    choice: transient
  - slug: failure-mode
    status: decided
    choice: hard-fail
  - slug: config
    status: decided
    choice: default-on
---

# Compile-time image normalisation

## Context

`compile` embeds image files byte-for-byte: `inline_part` and `attachment_part`
read the file with `std::fs::read` and hand the bytes straight to `mail-builder`.
The only image-aware logic today is `IMAGE_EXTS` (extension sniffing to classify
an embed as inline vs attachment) and the display-only `width="600"` /
`max-width` in the email CSS — neither changes the byte size. A draft that embeds
a handful of full-resolution phone photos therefore produces a message over
Gmail's ~35 MB APPEND limit (a real 15-photo draft compiled to 56 MB and was
silently rejected on sync), and the workaround is to process the files in
`source-assets` by hand before compiling.

This doc covers a compile-time step that normalises image embeds and attachments
— orient, resize, convert to a web format, and strip metadata — before they are
wrapped into the MIME body, so oversized or non-web images stop producing
oversized or unrenderable messages without a manual pre-pass.

## Goals

- Cap the byte size of image-bearing messages at compile time.
- Preserve the source files: normalisation must never write back to
  `source-assets` (the same files are referenced by Obsidian notes).
- Apply EXIF orientation before scaling, so images do not arrive rotated.
- Convert non-web rasters (HEIC) to a format email clients render.
- Keep non-image attachments (PDFs and so on) byte-identical.

## Non-goals

- Image processing on the decompile side (snapshots extract verbatim).
- A full image pipeline (watermarks, thumbnails, arbitrary format conversion);
  only the fixed normalisation chain: orient → resize → convert → strip.
- Solving the "what is the right max" policy beyond a sensible default.

## Dimensions

## backend

How the transform runs.

- `magick-shell` — shell out to ImageMagick (`magick <in> -auto-orient -resize
  '<max>x<max>>' -quality <q> -strip <out>`), consistent with the existing
  `pandoc` and `gpg` shell-outs. Handles EXIF orientation, format, and quality
  for free, and covers HEIC and other formats the Rust `image` crate lacks.
  External dependency (ImageMagick must be installed).
- `pure-rust` — pull in the `image` crate and decode/re-encode in-process. No
  external tool, but a large dependency, a narrower format set (no HEIC),
  manual EXIF-orientation handling, and a full decode-re-encode per image
  (slower than ImageMagick's optimized scaling).

Rationale: `magick-shell` — mdmc already shells out to `pandoc` and `gpg`, and
ImageMagick is the tool that was used manually to work around this exact
problem, so it is a known-good, already-installed dependency. The pure-Rust
path adds a large dependency and re-implements format/orientation handling for
little gain while HEIC stays unsupported.

## hook-point

Where in the pipeline the normalisation runs.

- `mime-build` — normalise at the byte-read point (`inline_part` and
  `attachment_part`), threading a scale option down from `compile` →
  `compile_mml`. Single read point; the `resolve_embeds` AST walk stays purely
  about path resolution; no temp-file lifecycle beyond the existing
  `write_temp` pattern.
- `resolve-embeds` — normalise when `classify_embed` classifies an image,
  returning a scaled temp-file path. Earlier, and `is_image` is already known
  there, but it makes the AST walk own temp-file cleanup and couples resolution
  to transformation.
- `pre-compile` — a separate step or command that processes files in
  `source-assets` on disk before compiling. Rejected: it mutates the same files
  Obsidian references.

Rationale: `mime-build` — the byte-read point is the natural seam, it keeps the
AST pass concerned only with resolution, and there is no extra temp-file
lifecycle to manage. `attachment_part` needs an `is_image` gate so non-image
attachments stay byte-identical.

## scope

Which images are normalised.

- `inline-and-attach` — inline `cid:` images and image attachments (gated on
  `is_image`). Both carry the same size risk.
- `inline-only` — only inline `cid:` images (the `format: html` path). Image
  attachments stay verbatim.

Rationale: `inline-and-attach` — a large photo attached via the `attachments:`
field has the same over-limit failure as an embedded one, and the `is_image`
gate already exists, so the incremental cost is a second call site.

## formats

Which formats the pipeline processes, and what it does to each.

- `web-normalise` — resize and re-encode raster web formats (JPEG, PNG, WebP,
  BMP, TIFF) in place; convert non-web rasters (HEIC/HEIF) to JPEG; skip vector
  (SVG) and animated GIF. Detection by extension adds `heic`/`heif` to
  `IMAGE_EXTS`.
- `preserve-format` — resize in place for every raster format, converting
  nothing; HEIC stays HEIC and so is unlikely to render inline in many clients.

Rationale: `web-normalise` — the point of the step is an email-safe image, and a
downscaled HEIC is still unrenderable, so converting it to JPEG is part of the
same normalisation. SVG is skipped because resizing rasterises it (turning a
small vector into a large raster), and animated GIF is skipped because resizing
can flatten or stall it.

## persistence

Whether the normalised bytes persist beyond the compile.

- `transient` — normalise to a byte stream (captured from the `magick`
  subprocess) and embed it directly into the MIME part; nothing is written to a
  persistent location and `source-assets` is never touched.
- `cache` — persist the normalised image (keyed by source path + mtime + scale
  parameters) to skip re-normalising on repeat compiles.

Rationale: `transient` — compiles are occasional, so a cache's re-normalise
savings do not justify its invalidation and keying complexity. The normalised
bytes live only as long as the compile; the encoded message is the only
persistent form and the source file stays the canonical original.

## failure-mode

What happens when normalisation fails (ImageMagick missing, or a corrupt
image).

- `hard-fail` — fail the compile with an error naming the image and telling the
  operator to recompile with `--no-scale` to skip normalisation. Skipping is
  always a deliberate opt-out, never a silent fallback.
- `fallback-verbatim` — embed the original bytes and warn; the message still
  compiles but may be oversized or unrenderable.
- `skip` — drop the image and warn; data loss.

Rationale: `hard-fail` — silently degrading to a verbatim (possibly oversized
or unrenderable) image hides the very problem this step exists to catch; a loud
failure with a clear `--no-scale` escape makes the tradeoff explicit and keeps
the default behaviour trustworthy.

## config

How the cap is controlled and whether it is on by default.

- `default-on` — the cap defaults to a config parameter
  (`[defaults] image-max-width`, plus `image-quality`), overridable per draft
  (frontmatter `image-max-width`) and per compile (`compile --image-max-width
  <n>`), with `--no-scale` (or `image-max-width: none`/`0`) to disable. On by
  default.
- `opt-in` — no normalisation unless the draft sets `image-max-width`;
  behaviour is byte-identical unless asked.
- `hardcoded` — always normalise to a fixed 1600 px, no config surface.

Rationale: `default-on` — the failure (Gmail silently rejecting the message) is
silent and costly, and a config default prevents it without per-draft ceremony.
The frontmatter and CLI overrides keep control for a draft that must send a
full-res image, resolving in the same CLI → frontmatter → config order as the
existing `link-format` setting. `opt-in` only helps users who already know
about the knob. The `default-on` choice is a surprising behaviour change for
existing image-bearing drafts and is a candidate for a separate ADR.

## Side effects

Normalisation is lossy by design; the operator should know what it does to the
bytes:

- `-strip` removes all metadata — EXIF (GPS location, camera settings), the ICC
  colour profile, and embedded thumbnails. Losing the ICC profile can shift
  colours slightly; losing GPS is usually desirable.
- Re-encoding JPEG/WebP at the configured quality is lossy (it discards detail).
- Converting HEIC → JPEG drops HEIC-only properties (HDR, wide colour, depth).
- Resizing lowers resolution — the intended cap, but irreversible.

## Interdependencies

`scope` and `hook-point` interact: `inline-and-attach` requires the `is_image`
gate at `attachment_part`, which exists under `mime-build` (under
`resolve-embeds` the gate is already in `classify_embed`). `formats` depends on
`scope` — its skip/convert rules apply only to the images `scope` selects, and
its `heic`/`heif` extension additions feed the same `is_image` gate.
`persistence` is independent of `backend` and `hook-point` — caching is an
orthogonal question about re-running the transform, not where it runs. `config`
is independent of the mechanism too: the max/quality values pass through as a
single scale option, and the CLI → frontmatter → config precedence is orthogonal
to which backend or hook-point applies them. `failure-mode` only decides what
happens when the chosen `backend` errors, and `--no-scale` ties it to `config`'s
disable sentinel.
