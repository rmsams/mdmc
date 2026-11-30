use std::path::PathBuf;

use clap::{Parser, Subcommand, ValueEnum};

#[derive(Parser)]
#[command(
    name = "mdmc",
    version,
    about = "Markdown mail compiler — compile markdown drafts to RFC 5322 email"
)]
pub struct Cli {
    /// Path to config.toml (default ~/.config/mdmc/config.toml)
    #[arg(long, global = true)]
    pub config: Option<PathBuf>,

    #[command(subcommand)]
    pub command: Command,
}

/// Embed link format: Obsidian `![[…]]` wikilinks or standard `![]()` markdown.
#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum LinkFormat {
    Wikilink,
    Markdown,
}

impl LinkFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            LinkFormat::Wikilink => "wikilink",
            LinkFormat::Markdown => "markdown",
        }
    }
}

#[derive(Subcommand)]
#[allow(clippy::large_enum_variant)]
pub enum Command {
    /// Create a new email draft
    New {
        /// Account name (default: [defaults].account in config)
        #[arg(long)]
        account: Option<String>,
        /// Recipient(s), comma-separated
        #[arg(long)]
        to: Option<String>,
        /// CC recipient(s), comma-separated
        #[arg(long)]
        cc: Option<String>,
        /// BCC recipient(s), comma-separated
        #[arg(long)]
        bcc: Option<String>,
        /// Email subject line
        #[arg(long)]
        subject: Option<String>,
        /// Message-ID to reply to (sender only); not with --to/--cc
        #[arg(long, conflicts_with_all = ["reply_all", "forward", "forward_attach"])]
        reply: Option<String>,
        /// Message-ID to reply to all recipients; --to/--cc override the defaults
        #[arg(long, conflicts_with_all = ["reply", "forward", "forward_attach"])]
        reply_all: Option<String>,
        /// Message-ID of the message to forward (embedded as text at compile time)
        #[arg(long, conflicts_with_all = ["reply", "reply_all", "forward_attach"])]
        forward: Option<String>,
        /// Message-ID of the message to forward as a message/rfc822 attachment
        #[arg(long, conflicts_with_all = ["reply", "reply_all", "forward"])]
        forward_attach: Option<String>,
        /// Attachment file path(s)
        #[arg(long)]
        attachments: Vec<String>,
        /// Message body (markdown)
        #[arg(long)]
        body: Option<String>,
        /// Body format: text (default), html, or plain
        #[arg(long)]
        format: Option<String>,
        /// CSS theme name/path/URL (html only)
        #[arg(long)]
        css: Option<String>,
        /// Pandoc template name or path
        #[arg(long)]
        template: Option<String>,
        /// Pandoc lua-filter name or path. Runs after inline-image resolution:
        /// image src is a cid: reference, not a filename.
        #[arg(long = "lua-filter")]
        lua_filter: Option<String>,
        /// Use vanilla pandoc (no template/filter/css)
        #[arg(long = "pandoc-raw")]
        pandoc_raw: bool,
        /// Sign the message with the account's signing key
        #[arg(long)]
        sign: bool,
        /// Encrypt the message to the recipients
        #[arg(long)]
        encrypt: bool,
        /// Open $EDITOR on the draft after writing
        #[arg(long)]
        editor: bool,
        /// Embed link format: wikilink (![[...]]) or markdown (![](...))
        #[arg(long = "link-format")]
        link_format: Option<LinkFormat>,
    },
    /// Open a draft in $EDITOR, importing it from a drafts maildir when its markdown doesn't exist yet
    Draft {
        /// Draft slug, path, or Message-ID; omit to pick a draft interactively
        input: Option<String>,
        /// Editor name from [editors] (default: first configured, else $EDITOR)
        #[arg(long)]
        editor: Option<String>,
        /// Compile the draft back to the drafts maildir after the editor closes
        #[arg(long)]
        compile: bool,
    },
    /// Compile a draft to a message (RFC 5322)
    Compile {
        /// Draft filename (slug) or path to compile
        draft: String,
        /// Print the compiled message to stdout instead of a maildir
        #[arg(long)]
        stdout: bool,
        /// Write to this maildir: a [folders] config name or a literal path
        #[arg(long)]
        folder: Option<String>,
        /// Allow compiling a draft already marked sent
        #[arg(long)]
        again: bool,
        /// Override the longest-edge pixel cap for image normalisation
        #[arg(long = "image-max-width")]
        image_max_width: Option<u32>,
        /// Skip image normalisation (send images verbatim)
        #[arg(long = "no-scale")]
        no_scale: bool,
    },
    /// Sync draft status with the maildirs (forward-only)
    ///
    /// Marks a draft `pending` when its message-id is in the account's drafts
    /// maildir, and `sent` when it is in the sent maildir. Never downgrades:
    /// `pending` is not regressed to `draft`, and `sent` is terminal. A message
    /// found in both drafts and sent is marked `sent` with a warning about the
    /// stale drafts copy.
    Reconcile,
    /// Decompile a message to a markdown snapshot note
    Decompile {
        /// Message-ID, a raw message file path, or `-` for stdin
        input: String,
        /// Print the note to stdout instead of writing to [paths] snapshots
        #[arg(long)]
        stdout: bool,
        /// Override [paths] snapshots (where the note is written)
        #[arg(long = "snapshots-dir")]
        snapshots_dir: Option<PathBuf>,
        /// Override [paths] snapshot-assets (where attachments are extracted)
        #[arg(long = "snapshot-assets-dir")]
        snapshot_assets_dir: Option<PathBuf>,
        /// Emit inline images as wikilinks (![[...]]) or markdown (![](...))
        #[arg(long = "link-format")]
        link_format: Option<LinkFormat>,
    },
    /// Parse a decrypted message into its parts as JSON.
    Parse {
        /// Message-ID, a raw message file path, or `-` for stdin
        input: String,
        /// Directory to write attachment bytes into; names are reported in the JSON
        #[arg(long = "attachments-dir")]
        attachments_dir: Option<PathBuf>,
    },
    /// Print a message as markdown to stdout (no attachment extraction).
    View {
        /// Message-ID, a raw message file path, or `-` for stdin
        input: String,
        /// Print only a header + body, omitting the frontmatter
        #[arg(long)]
        body_only: bool,
    },
    /// List drafts or snapshots to stdout.
    List {
        #[command(subcommand)]
        domain: ListDomain,
    },
    /// Pick a draft or snapshot (interactive).
    Pick {
        #[command(subcommand)]
        domain: PickDomain,
    },
    /// Search the maildir for messages (notmuch search).
    Search {
        /// notmuch search query
        query: String,
        /// Maximum number of results
        #[arg(long)]
        limit: Option<usize>,
        /// Print a JSON array of { id, date, subject, from } instead of plain ids
        #[arg(long)]
        json: bool,
    },
    /// Look up addresses from the configured scope (notmuch address).
    Address {
        /// Name or partial address to look up; omit to list all in scope
        query: Option<String>,
        /// Print a JSON array of { name, address } instead of plain addresses
        #[arg(long)]
        json: bool,
    },
    /// Print the effective (merged, resolved) config as TOML.
    Config,
    /// Print a shipped JSON Schema to stdout.
    Schema {
        #[arg(value_enum)]
        schema: SchemaType,
    },
    /// Print the snapshot-naming digest of a Message-ID.
    Hash {
        /// Message-ID (surrounding angle brackets optional)
        id: String,
    },
    /// Serve the MCP stdio protocol (JSON-RPC over stdin/stdout).
    Mcp,
}

/// A shipped JSON Schema.
#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum SchemaType {
    /// mail-draft (the draft frontmatter contract)
    MailDraft,
    /// mail-snapshot (the decompiled snapshot contract)
    MailSnapshot,
    /// parse (the parts JSON contract)
    Parse,
}

#[derive(Subcommand)]
pub enum ListDomain {
    /// List draft file paths
    Drafts {
        /// Print a JSON array instead of plain paths
        #[arg(long)]
        json: bool,
    },
    /// List snapshot file paths
    Snapshots {
        /// Print a JSON array instead of plain paths
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
pub enum PickDomain {
    /// Pick a draft and print its path
    Drafts {
        /// Allow selecting multiple drafts
        #[arg(long)]
        multi: bool,
        /// Number of picker rows to show (default: [lookup] page_size)
        #[arg(long = "page-size")]
        page_size: Option<usize>,
        /// Print this frontmatter field instead of the file path
        #[arg(long)]
        field: Option<String>,
    },
    /// Pick a snapshot and print its path
    Snapshots {
        /// Allow selecting multiple snapshots
        #[arg(long)]
        multi: bool,
        /// Number of picker rows to show (default: [lookup] page_size)
        #[arg(long = "page-size")]
        page_size: Option<usize>,
        /// Print this frontmatter field instead of the file path
        #[arg(long)]
        field: Option<String>,
    },
}

#[cfg(test)]
mod tests {
    use super::Cli;
    use clap::CommandFactory;

    /// Generate roff man pages under `man/man1/` (run explicitly:
    /// `cargo test --bin mdmc generate_man_pages -- --ignored`).
    #[test]
    #[ignore]
    fn generate_man_pages() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("man")
            .join("man1");
        std::fs::create_dir_all(&dir).unwrap();
        clap_mangen::generate_to(Cli::command(), &dir).unwrap();
    }
}
