use std::path::{Path, PathBuf};

use crate::config::{self, Config};
use crate::frontmatter;
use crate::mml;
use crate::quote;
use crate::util;

fn list_draft_stems(drafts_dir: &Path) -> Vec<String> {
    let mut stems = Vec::new();
    if let Ok(entries) = std::fs::read_dir(drafts_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("md") {
                stems.push(path.file_stem().unwrap().to_string_lossy().into_owned());
            }
        }
    }
    stems.sort();
    stems
}

/// Build the `In-Reply-To`/`References` header lines for a reply. The
/// `References` chain is taken verbatim from the draft's `references` field;
/// when absent, it falls back to the single `in-reply-to` id.
fn reply_headers(in_reply_to: &str, references: &[String]) -> [String; 2] {
    let refs: Vec<&str> = if references.is_empty() {
        vec![in_reply_to]
    } else {
        references.iter().map(String::as_str).collect()
    };
    let refs_hdr = refs
        .iter()
        .map(|r| format!("<{r}>"))
        .collect::<Vec<_>>()
        .join(" ");
    [
        format!("In-Reply-To: <{in_reply_to}>"),
        format!("References: {refs_hdr}"),
    ]
}

fn inject_headers(message: &str, headers: &[String]) -> String {
    let mut out_lines: Vec<&str> = Vec::new();
    for line in message.split('\n') {
        let name = line
            .split_once(':')
            .map(|(k, _)| k.trim().to_lowercase())
            .unwrap_or_default();
        if name == "in-reply-to" || name == "references" {
            continue;
        }
        out_lines.push(line);
    }
    let mut inject_at = out_lines.len();
    for (i, line) in out_lines.iter().enumerate() {
        if line.is_empty() {
            inject_at = i;
            break;
        }
    }
    for h in headers {
        out_lines.insert(inject_at, h.as_str());
        inject_at += 1;
    }
    out_lines.join("\n")
}

/// Write a message to a maildir's `tmp/` then atomically move it to `new/`,
/// replacing any existing message with the same Message-ID.
fn maildir_deliver(dst: &Path, message: &str, message_id: &str) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dst).map_err(|e| format!("cannot create {dst:?}: {e}"))?;
    let tmp = dst.join("tmp");
    let new = dst.join("new");
    std::fs::create_dir_all(&tmp).map_err(|e| format!("cannot create {tmp:?}: {e}"))?;
    std::fs::create_dir_all(&new).map_err(|e| format!("cannot create {new:?}: {e}"))?;

    // Locate any prior copy before writing, so a re-write replaces it.
    let existing = crate::maildir::find_message_in_maildir(dst, message_id);

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let uniq = format!(
        "{}.M{}P{}.{}",
        now,
        std::process::id(),
        &uuid::Uuid::new_v4().simple().to_string()[..8],
        util::hostname()
    );
    let tmpf = tmp.join(&uniq);
    std::fs::write(&tmpf, message).map_err(|e| format!("cannot write {tmpf:?}: {e}"))?;
    let final_path = new.join(&uniq);
    std::fs::rename(&tmpf, &final_path)
        .map_err(|e| format!("cannot move {tmpf:?} to {final_path:?}: {e}"))?;

    // Remove the superseded copy (best-effort: the new one is already in place).
    if let Some(existing) = existing {
        let _ = std::fs::remove_file(existing);
    }
    Ok(final_path)
}

/// Extract the bare email address from an address string (`Name <addr>` → `addr`).
fn extract_email(addr: &str) -> &str {
    let addr = addr.trim();
    if let Some(start) = addr.find('<') {
        if let Some(end) = addr.find('>') {
            if end > start {
                return addr[start + 1..end].trim();
            }
        }
    }
    addr
}

fn recipient_emails(to: &[String], cc: &[String], bcc: &[String]) -> Vec<String> {
    to.iter()
        .chain(cc)
        .chain(bcc)
        .map(|a| extract_email(a).to_string())
        .collect()
}

/// Resolve image normalisation settings: CLI `--no-scale`/`--image-max-width`,
/// then draft frontmatter, then `[defaults]`, then a built-in 1600 px default.
/// `None` disables normalisation (images are sent verbatim).
fn resolve_scale(
    cli_max: Option<u32>,
    no_scale: bool,
    fm: &frontmatter::Draft,
    cfg: &Config,
) -> Result<Option<mml::ScaleSpec>, String> {
    if no_scale {
        return Ok(None);
    }
    let quality = cfg.default_image_quality().unwrap_or(82);
    let max = if let Some(n) = cli_max {
        Some(n)
    } else if let Some(raw) = fm.image_max_width.as_deref() {
        parse_max(raw)?
    } else if let Some(raw) = cfg.default_image_max_width() {
        parse_max(raw)?
    } else {
        Some(1600)
    };
    Ok(max.map(|max_width| mml::ScaleSpec { max_width, quality }))
}

/// Parse an `image-max-width` value: `none`/`0` disables, otherwise a pixel cap.
fn parse_max(raw: &str) -> Result<Option<u32>, String> {
    let t = raw.trim();
    if t.is_empty() || t == "none" || t == "0" {
        return Ok(None);
    }
    t.parse::<u32>()
        .map(Some)
        .map_err(|_| format!("invalid image-max-width '{raw}'"))
}

#[allow(clippy::too_many_arguments)]
fn compile_message(
    cfg: &Config,
    fm: &frontmatter::Draft,
    body_text: &str,
    message_id: &str,
    source_assets: Option<&Path>,
    note_dir: &Path,
    acct: &config::Account,
    forward_attach: Option<(&str, &[u8])>,
    scale: Option<mml::ScaleSpec>,
) -> Result<String, String> {
    let to = &fm.to.0;
    let cc = &fm.cc.0;
    let bcc = &fm.bcc.0;
    let subject = fm.subject.as_deref().unwrap_or("").trim();
    let in_reply_to = fm
        .in_reply_to
        .as_deref()
        .unwrap_or("")
        .trim()
        .trim_start_matches('<')
        .trim_end_matches('>');
    let from_hdr = acct.sender();
    let signing_key = acct.signing_key.as_deref();

    let mut attachment_paths: Vec<PathBuf> = Vec::new();
    for raw in &fm.attachments {
        match mml::resolve_reference(raw, note_dir, source_assets) {
            Some(p) if p.exists() => attachment_paths.push(p),
            Some(p) => {
                return Err(format!(
                    "attachment '{raw}' resolves to {} which does not exist",
                    p.display()
                ));
            }
            None => {
                return Err(format!(
                    "attachment '{raw}' is a bare filename but [paths] source-assets is not set"
                ));
            }
        }
    }

    let mut headers = vec![
        format!("From: {from_hdr}"),
        format!("To: {}", to.join(", ")),
    ];
    if !cc.is_empty() {
        headers.push(format!("Cc: {}", cc.join(", ")));
    }
    if !bcc.is_empty() {
        headers.push(format!("Bcc: {}", bcc.join(", ")));
    }
    headers.push(format!("Subject: {subject}"));
    headers.push(format!("Message-ID: <{message_id}>"));

    let (mml_body, inline, embed_attach) =
        mml::build_mml_body(fm, body_text, cfg, source_assets, note_dir)?;
    attachment_paths.extend(embed_attach);
    let mml_source = format!("{}\n\n{mml_body}\n", headers.join("\n"));

    let sign_key = if fm.sign.unwrap_or(false) {
        Some(signing_key.ok_or("cannot sign: account has no signing_key configured.")?)
    } else {
        None
    };
    let encrypt_to = acct.encrypt_to.as_deref().or(signing_key);
    let recipients = recipient_emails(to, cc, bcc);
    let encrypt = if fm.encrypt.unwrap_or(false) {
        Some(mml::EncryptSpec {
            recipients: &recipients,
            encrypt_to,
        })
    } else {
        None
    };
    let compiled = mml::compile_mml(
        &mml_source,
        &inline,
        &attachment_paths,
        sign_key,
        encrypt,
        forward_attach,
        scale,
    )?;

    let mut message = String::from_utf8_lossy(&compiled).into_owned();
    message = message.replace("\r\n", "\n");

    if !in_reply_to.is_empty() {
        message = inject_headers(&message, &reply_headers(in_reply_to, &fm.references.0));
    }

    Ok(message.replace('\n', "\r\n"))
}

/// Compile a draft to a message. With `--stdout`, print the RFC 5322
/// message; with `--folder`, deliver to a `[folders]` target; otherwise
/// deliver to the account's `drafts` maildir. A draft already marked `sent`
/// is refused unless `again` is set.
pub fn compile(
    stdout: bool,
    folder: Option<String>,
    again: bool,
    draft_arg: &str,
    image_max_width: Option<u32>,
    no_scale: bool,
    cfg: &Config,
) -> Result<String, String> {
    if stdout && folder.is_some() {
        return Err("--stdout and --folder are mutually exclusive.".into());
    }

    let drafts_dir = cfg.paths_source()?;
    let source_assets = cfg.paths_source_assets();

    let mut arg = config::expand_home(draft_arg);
    if !arg.is_absolute() {
        arg = drafts_dir.join(arg);
    }
    if arg.extension().and_then(|e| e.to_str()) != Some("md") {
        arg.set_extension("md");
    }
    if !arg.exists() {
        let available = list_draft_stems(&drafts_dir).join(", ");
        return Err(format!(
            "no draft at {}. Available: {}",
            arg.display(),
            if available.is_empty() {
                "(none)"
            } else {
                &available
            }
        ));
    }

    let text = std::fs::read_to_string(&arg).map_err(|e| format!("cannot read draft: {e}"))?;
    let (Some(fm), fm_json, body) = frontmatter::load(&text) else {
        return Err(format!("{} has no valid frontmatter.", arg.display()));
    };
    if fm.status.as_deref() == Some("sent") && !again {
        return Err("draft is already sent; use --again to recompile".to_string());
    }
    if let Some(fm_json) = fm_json {
        if let Err(errors) = frontmatter::validate(&fm_json) {
            return Err(format!("invalid frontmatter:\n{}", errors.join("\n")));
        }
    }

    // Reuse the message-id assigned at `new` time; generate a fallback only
    // for drafts created without one (e.g. before message-id-at-new landed).
    let message_id = fm.message_id.clone().unwrap_or_else(util::gen_message_id);

    let account_name = fm.account.clone();
    let to = fm.to.0.clone();
    let cc = fm.cc.0.clone();
    let bcc = fm.bcc.0.clone();
    let subject = fm.subject.as_deref().unwrap_or("").trim().to_string();

    let mut missing = Vec::new();
    if account_name.is_none() {
        missing.push("account");
    }
    if to.is_empty() && cc.is_empty() && bcc.is_empty() {
        missing.push("recipient (to/cc/bcc)");
    }
    if subject.is_empty() {
        missing.push("subject");
    }
    if !missing.is_empty() {
        return Err(format!("missing required field(s): {}", missing.join(", ")));
    }

    let acct = cfg.resolve_account(account_name.as_deref().unwrap())?;

    let in_reply_to = fm
        .in_reply_to
        .as_deref()
        .unwrap_or("")
        .trim()
        .trim_start_matches('<')
        .trim_end_matches('>')
        .to_string();
    let quote = fm.quote.as_deref().unwrap_or("auto").trim();
    let mut body_text = body.trim_matches('\n').to_string();
    if !in_reply_to.is_empty() && quote == "auto" {
        let mail_root = cfg.paths_mail().ok();
        let q = quote::build_quote(&in_reply_to, mail_root.as_deref());
        if !q.is_empty() {
            body_text.push_str(&q);
        }
    }
    let forward = fm.forward.as_deref().unwrap_or("").trim().to_string();
    if !forward.is_empty() {
        let mail_root = cfg.paths_mail().ok();
        let f = quote::build_forward(&forward, mail_root.as_deref());
        if !f.is_empty() {
            body_text.push_str(&f);
        }
    }
    let forward_attach_id = fm
        .forward_attach
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let mail_root = cfg.paths_mail().ok();
    let forward_attach = match forward_attach_id {
        Some(id) => quote::resolve_raw(id, mail_root.as_deref()).map(|raw| (id, raw)),
        None => None,
    };

    let note_dir = arg.parent().unwrap_or_else(|| Path::new("."));
    let scale = resolve_scale(image_max_width, no_scale, &fm, cfg)?;
    let message = compile_message(
        cfg,
        &fm,
        &body_text,
        &message_id,
        source_assets.as_deref(),
        note_dir,
        acct,
        forward_attach
            .as_ref()
            .map(|(id, raw)| (*id, raw.as_slice())),
        scale,
    )?;

    if stdout {
        return Ok(message);
    }

    // Resolve delivery target: --folder, else the account's drafts maildir.
    let target = if let Some(ref name) = folder {
        let t = cfg.resolve_target_folder(name);
        if !t.is_dir() {
            return Err(format!("folder does not exist: {}", t.display()));
        }
        if !t.join("new").is_dir() || !t.join("tmp").is_dir() {
            return Err(format!(
                "{} is not a maildir (missing new/ or tmp/).",
                t.display()
            ));
        }
        t
    } else {
        let drafts = acct.drafts.as_deref().ok_or_else(|| {
            format!(
                "account '{}' has no drafts folder configured.",
                account_name.as_deref().unwrap()
            )
        })?;
        PathBuf::from(drafts)
    };

    let dest = maildir_deliver(&target, &message, &message_id)?;

    if folder.is_some() {
        return Ok(format!("Delivered to {}\n", dest.display()));
    }

    let updated = frontmatter::set_fields(
        &text,
        &[("message-id", message_id.as_str()), ("status", "pending")],
    );
    std::fs::write(&arg, updated).map_err(|e| format!("cannot update draft: {e}"))?;

    Ok(format!(
        "Draft compiled: {}\nMessage-ID: {}\nAccount: {}  To: {}  Subject: {}\nOpen neomutt Drafts to review and send (press S).\n",
        dest.display(),
        message_id,
        acct.from.as_deref().unwrap_or(""),
        to.join(", "),
        subject
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_email_handles_variants() {
        assert_eq!(
            extract_email("Abdul Azim <Abdul.Azim@x.com>"),
            "Abdul.Azim@x.com"
        );
        assert_eq!(extract_email("a@b.c"), "a@b.c");
        assert_eq!(extract_email("<a@b.c>"), "a@b.c");
    }

    #[test]
    fn recipient_emails_extracts_all_fields() {
        let to = vec!["a@b.c".to_string()];
        let cc = vec!["Name <c@d.e>".to_string()];
        let bcc = vec!["<f@g.h>".to_string()];
        assert_eq!(
            recipient_emails(&to, &cc, &bcc),
            vec!["a@b.c", "c@d.e", "f@g.h"]
        );
    }

    #[test]
    fn inject_headers_inserts_before_blank_line() {
        let msg = "From: a@b.c\nTo: c@d.e\nSubject: S\n\nBody\n";
        let out = inject_headers(msg, &["In-Reply-To: <x@y>".to_string()]);
        assert!(out.contains("Subject: S\nIn-Reply-To: <x@y>\n\nBody\n"));
    }

    #[test]
    fn inject_headers_replaces_existing() {
        let msg = "From: a@b.c\nIn-Reply-To: <old>\nSubject: S\n\nBody\n";
        let out = inject_headers(msg, &["In-Reply-To: <new>".to_string()]);
        assert!(!out.contains("old"));
        assert!(out.contains("In-Reply-To: <new>"));
    }

    #[test]
    fn reply_headers_falls_back_to_in_reply_to() {
        let h = reply_headers("x@y", &[]);
        assert_eq!(
            h,
            [
                "In-Reply-To: <x@y>".to_string(),
                "References: <x@y>".to_string()
            ]
        );
    }

    #[test]
    fn reply_headers_uses_full_references_chain() {
        let refs = vec!["a@x".to_string(), "b@x".to_string()];
        let h = reply_headers("c@x", &refs);
        assert_eq!(
            h,
            [
                "In-Reply-To: <c@x>".to_string(),
                "References: <a@x> <b@x>".to_string()
            ]
        );
    }

    #[test]
    fn maildir_deliver_overwrites_duplicate_message_id() {
        let dir = std::env::temp_dir().join(format!("mdmc-test-{}", uuid::Uuid::new_v4()));
        maildir_deliver(&dir, "Message-ID: <a@x>\n\nold body\n", "a@x").unwrap();
        maildir_deliver(&dir, "Message-ID: <a@x>\n\nnew body\n", "a@x").unwrap();

        let files: Vec<_> = std::fs::read_dir(dir.join("new"))
            .unwrap()
            .flatten()
            .collect();
        assert_eq!(files.len(), 1, "re-write should leave a single message");
        let content = std::fs::read_to_string(files[0].path()).unwrap();
        assert!(content.contains("new body"));
        assert!(!content.contains("old body"));

        // a distinct message-id is not overwritten
        maildir_deliver(&dir, "Message-ID: <b@x>\n\nother\n", "b@x").unwrap();
        assert_eq!(std::fs::read_dir(dir.join("new")).unwrap().count(), 2);

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn compile_refuses_sent_draft_without_again() {
        let dir = std::env::temp_dir().join(format!("mdmc-compile-{}", uuid::Uuid::new_v4()));
        let source = dir.join("drafts");
        let attachments = dir.join("attachments");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::create_dir_all(&attachments).unwrap();

        let cfg = Config {
            paths: config::Paths {
                source: Some(source.to_string_lossy().into_owned()),
                source_assets: Some(attachments.to_string_lossy().into_owned()),
                ..Default::default()
            },
            accounts: std::collections::BTreeMap::from([(
                "rmsams-gmail".to_string(),
                config::Account {
                    from: Some("a@b.c".to_string()),
                    ..Default::default()
                },
            )]),
            ..Default::default()
        };

        std::fs::write(
            source.join("foo.md"),
            "---\ntitle: foo\ntype: mail-draft\nstatus: sent\naccount: rmsams-gmail\nsubject: hi\nto:\n  - x@y.c\n---\n\nbody\n",
        )
        .unwrap();

        assert!(compile(true, None, false, "foo", None, false, &cfg).is_err());
        assert!(compile(true, None, true, "foo", None, false, &cfg).is_ok());

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn compile_reports_missing_required_fields() {
        let dir = std::env::temp_dir().join(format!("mdmc-compile-{}", uuid::Uuid::new_v4()));
        let source = dir.join("drafts");
        let attachments = dir.join("attachments");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::create_dir_all(&attachments).unwrap();

        let cfg = Config {
            paths: config::Paths {
                source: Some(source.to_string_lossy().into_owned()),
                source_assets: Some(attachments.to_string_lossy().into_owned()),
                ..Default::default()
            },
            accounts: std::collections::BTreeMap::from([(
                "rmsams-gmail".to_string(),
                config::Account {
                    from: Some("a@b.c".to_string()),
                    ..Default::default()
                },
            )]),
            ..Default::default()
        };

        std::fs::write(
            source.join("foo.md"),
            "---\ntitle: foo\ntype: mail-draft\nstatus: draft\naccount: rmsams-gmail\nto:\n  - x@y.c\n---\n\nbody\n",
        )
        .unwrap();

        let err = compile(true, None, false, "foo", None, false, &cfg).unwrap_err();
        assert!(err.contains("missing required field(s): subject"));
        assert!(!err.contains("account"));

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn compile_errors_on_bare_attachment_without_source_assets() {
        let dir = std::env::temp_dir().join(format!("mdmc-compile-{}", uuid::Uuid::new_v4()));
        let source = dir.join("drafts");
        std::fs::create_dir_all(&source).unwrap();

        let cfg = Config {
            paths: config::Paths {
                source: Some(source.to_string_lossy().into_owned()),
                ..Default::default()
            },
            accounts: std::collections::BTreeMap::from([(
                "rmsams-gmail".to_string(),
                config::Account {
                    from: Some("a@b.c".to_string()),
                    ..Default::default()
                },
            )]),
            ..Default::default()
        };

        std::fs::write(
            source.join("foo.md"),
            "---\ntitle: foo\ntype: mail-draft\nstatus: draft\naccount: rmsams-gmail\nsubject: hi\nto:\n  - x@y.c\nattachments:\n  - report.pdf\n---\n\nbody\n",
        )
        .unwrap();

        let err = compile(true, None, false, "foo", None, false, &cfg).unwrap_err();
        assert!(err.contains("bare filename"));

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn parse_max_handles_none_zero_and_number() {
        assert_eq!(parse_max("none").unwrap(), None);
        assert_eq!(parse_max("0").unwrap(), None);
        assert_eq!(parse_max("1600").unwrap(), Some(1600));
        assert!(parse_max("abc").is_err());
    }

    #[test]
    fn resolve_scale_precedence() {
        let cfg = Config::default();
        let fm = frontmatter::Draft::default();

        // --no-scale disables regardless of anything else.
        assert!(resolve_scale(None, true, &fm, &cfg).unwrap().is_none());

        // CLI override wins.
        let s = resolve_scale(Some(1200), false, &fm, &cfg)
            .unwrap()
            .unwrap();
        assert_eq!(s.max_width, 1200);

        // Built-in default when nothing is set.
        let s = resolve_scale(None, false, &fm, &cfg).unwrap().unwrap();
        assert_eq!(s.max_width, 1600);

        // Frontmatter override.
        let fm = frontmatter::Draft {
            image_max_width: Some("900".to_string()),
            ..Default::default()
        };
        let s = resolve_scale(None, false, &fm, &cfg).unwrap().unwrap();
        assert_eq!(s.max_width, 900);

        // Frontmatter "none" disables.
        let fm = frontmatter::Draft {
            image_max_width: Some("none".to_string()),
            ..Default::default()
        };
        assert!(resolve_scale(None, false, &fm, &cfg).unwrap().is_none());
    }
}
