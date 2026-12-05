//! Bulk-clone flow: list repos via the forge API, confirm with the
//! user, then run sequential `clone_repo` calls.
//!
//! Behavior is entirely interactive — there are no flags to override
//! prompts. If any destination already exists the user is asked once
//! up-front whether to overwrite all conflicts. Archived repos and forks
//! are skipped.
//!
//! ## Concurrency
//!
//! v1 clones sequentially. Parallelism is a planned follow-up — it
//! requires decoupling the existing single-clone TUI renderer from
//! worker threads so concurrent `terminal.draw()` calls do not
//! corrupt the screen.

use anyhow::{Result, anyhow, bail};
use camino::Utf8PathBuf;
use nanite_core::{Registry, SourceKind};
use nanite_git::{Forge, RepoEntry, clone_repo, destination_for, list_repos, parse_remote};
use std::io::{self, IsTerminal};

use crate::context::ContextState;
use crate::repo::clone_progress_display;
use crate::ui::{confirm, confirm_with_listing};

#[derive(Debug, Default)]
pub struct BulkSummary {
    pub cloned: usize,
    pub skipped: Vec<(String, String)>,
    pub failed: Vec<(String, String)>,
}

/// Resolves a `BulkProbe` by listing the namespace. `Some` (non-empty)
/// means it is a group/user to bulk-clone; `None` means clone as a
/// single repo.
pub fn resolve_probe(forge: Forge, target: &str) -> Result<Option<Vec<RepoEntry>>> {
    Ok(list_repos(forge, target)?.filter(|entries| !entries.is_empty()))
}

/// Runs a full bulk-clone flow end-to-end: enumerate via the forge API,
/// confirm, prompt for overrides if any destinations exist, clone,
/// register, summarize.
///
/// If `prefetched` is `Some`, it is used as the listing instead of
/// calling the API again (used after a probe resolution).
pub fn run_bulk_clone(
    context: &ContextState,
    registry: &mut Registry,
    forge: Forge,
    target: &str,
    prefetched: Option<Vec<RepoEntry>>,
) -> Result<BulkSummary> {
    require_tty("bulk clone")?;

    let entries = match prefetched {
        Some(entries) => entries,
        None => list_repos(forge, target)?
            .ok_or_else(|| anyhow!("{}: {target} not found", forge.as_str()))?,
    };

    print_plan(context, forge, target, entries.len());

    if entries.is_empty() {
        println!("nothing to clone");
        return Ok(BulkSummary::default());
    }

    let names: Vec<String> = entries.iter().map(|e| e.name.clone()).collect();
    if !confirm_with_listing(
        &format!("Clone all {} repos?", entries.len()),
        &names,
        false,
    )? {
        println!("aborted; nothing cloned");
        return Ok(BulkSummary::default());
    }

    let repos_root = context.workspace_paths.repos_root();
    let existing = scan_existing(repos_root, &entries);
    let force_existing = if existing.is_empty() {
        false
    } else {
        let prompt = if existing.len() == 1 {
            "1 destination already exists. Overwrite it?".to_owned()
        } else {
            format!(
                "{} destinations already exist. Overwrite them?",
                existing.len()
            )
        };
        confirm(&prompt, false)?
    };

    let mut summary = BulkSummary::default();
    let total = entries.len();
    for (idx, entry) in entries.iter().enumerate() {
        let dest_exists = existing
            .iter()
            .any(|p| p == &destination_of(repos_root, &entry.clone_url));
        if dest_exists && !force_existing {
            summary
                .skipped
                .push((entry.clone_url.clone(), "already exists".to_owned()));
            eprintln!(
                "[{}/{total}] skip {} (already exists)",
                idx + 1,
                entry.clone_url
            );
            continue;
        }
        eprintln!("[{}/{total}] cloning {}", idx + 1, entry.clone_url);
        clone_one(
            repos_root,
            registry,
            &entry.clone_url,
            forge,
            target,
            dest_exists,
            &mut summary,
        );
    }

    print_summary(&summary);
    Ok(summary)
}

fn clone_one(
    repos_root: &camino::Utf8Path,
    registry: &mut Registry,
    clone_url: &str,
    forge: Forge,
    target: &str,
    overwrite: bool,
    summary: &mut BulkSummary,
) {
    let progress = match clone_progress_display(clone_url) {
        Ok(p) => p,
        Err(err) => {
            summary
                .failed
                .push((clone_url.to_owned(), format!("progress setup: {err}")));
            return;
        }
    };

    let result = clone_repo(repos_root, clone_url, overwrite, progress.clone());
    drop(progress);

    match result {
        Ok(mut record) => {
            record.source_kind = SourceKind::BulkClone {
                plugin: forge.as_str().to_owned(),
                target: target.to_owned(),
            };
            registry.upsert(record);
            summary.cloned += 1;
        }
        Err(err) => {
            summary
                .failed
                .push((clone_url.to_owned(), format!("{err:#}")));
        }
    }
}

fn destination_of(repos_root: &camino::Utf8Path, clone_url: &str) -> Utf8PathBuf {
    parse_remote(clone_url).map_or_else(
        |_| repos_root.join("__unparseable__"),
        |spec| destination_for(repos_root, &spec),
    )
}

fn scan_existing(repos_root: &camino::Utf8Path, entries: &[RepoEntry]) -> Vec<Utf8PathBuf> {
    entries
        .iter()
        .map(|e| destination_of(repos_root, &e.clone_url))
        .filter(|path| path.exists())
        .collect()
}

fn print_plan(context: &ContextState, forge: Forge, target: &str, kept: usize) {
    eprintln!(
        "{} matched {target} — {kept} repo{} to clone",
        forge.as_str(),
        if kept == 1 { "" } else { "s" },
    );
    eprintln!("  destination: {}/", context.workspace_paths.repos_root());
}

fn print_summary(summary: &BulkSummary) {
    println!(
        "cloned {}, skipped {}, failed {}",
        summary.cloned,
        summary.skipped.len(),
        summary.failed.len(),
    );
    for (url, reason) in &summary.skipped {
        println!("  ~ {url} ({reason})");
    }
    for (url, reason) in &summary.failed {
        println!("  x {url} — {reason}");
    }
}

fn require_tty(action: &str) -> Result<()> {
    if io::stdin().is_terminal() && io::stdout().is_terminal() {
        Ok(())
    } else {
        bail!("{action} needs an interactive TTY")
    }
}
