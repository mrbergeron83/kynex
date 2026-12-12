//! Entry points for the fuzz targets in `crates/kynex-core/fuzz/`: one per
//! format Kynex reads from outside, each feeding arbitrary text through the
//! parsers for it. None may panic, whatever the input. Not part of the API.

use std::path::PathBuf;

use serde_json::Value;

use crate::claude::session::{Kind, Session};
use crate::{cli, git, hooks, sessions, update};

/// Grok's `summary.json`, as the sessions list reads it.
pub fn grok_history(text: &str) {
    if let Ok(v) = serde_json::from_str::<Value>(text) {
        let _ = crate::grok::log::info_from("x", &v, || std::time::SystemTime::UNIX_EPOCH);
    }
}

/// Native CLI hook JSON payloads fed to `knx hook <provider> [event]`.
pub fn hook_payload(text: &str) {
    for provider in ["claude", "claude-openrouter", "agy", "agy-openrouter", "codex", "other"] {
        let _ = hooks::parse_payload(provider, None, text);
        let _ = hooks::parse_payload(provider, Some("Stop"), text);
        let _ = hooks::parse_payload(provider, Some("agent-turn-complete"), text);
    }
}

/// Claude Code and Codex session log metadata lines (first message, timestamps, rollout meta/index).
pub fn session_summary(text: &str) {
    for line in text.lines() {
        let _ = sessions::first_user_message(line.as_bytes());
        let _ = sessions::parse_iso_time(line);
        let _ = crate::codex::log::parse_meta_line(line);
        let _ = crate::codex::log::parse_index_line(line);
    }
    let _ = crate::codex::has_top_level_notify(text);
    let _ = crate::codex::setup::version_in(text);
    let _ = crate::codex::setup::parse_latest_version(text.as_bytes());
}

/// `git status --porcelain=v2 -z`.
pub fn git_status(text: &str) {
    let _ = git::status::parse(text);
}

/// `git diff` hunks and `--numstat`.
pub fn git_diff(text: &str) {
    let _ = git::diff::parse(text);
    let _ = git::diff::parse_numstat(text);
}

/// `git log` / `git show` in Kynex's format, and ref decorations.
pub fn git_log(text: &str) {
    let _ = git::log::parse(text);
    let _ = git::log::parse_refs(text);
}

/// `git branch` in Kynex's format.
pub fn git_branch(text: &str) {
    let _ = git::branch::parse(text);
    let _ = git::branch::parse_cherry(text);
    let _ = git::branch::parse_overrides(text);
}

/// What `gh` says about pull requests, protected branches and rules.
pub fn github(text: &str) {
    git::github::fuzz_json(text);
}

/// `git worktree list --porcelain` and `rev-list --left-right --count`.
pub fn git_worktree(text: &str) {
    let _ = git::worktree::parse_worktrees(text);
    let _ = git::worktree::parse_left_right(text);
}

/// Files the Git pane's viewer previews: images, SVGs, PDF pages, and caret movement.
pub fn file_view(bytes: &[u8]) {
    use crate::file_view::{Kind, caret, media, pdf};
    let _ = Kind::of("x", bytes);
    let _ = media::decode_image(bytes);
    media::fuzz_svg(bytes);
    let _ = pdf::read_frames(&mut &bytes[..], |_| true);
    let text = String::from_utf8_lossy(bytes);
    let lines: Vec<Option<&str>> = text.split('\n').map(|l| (!l.starts_with('@')).then_some(l)).collect();
    let mut c = caret::Caret::start(lines.as_slice());
    for (i, b) in bytes.iter().take(64).enumerate() {
        use caret::Move::*;
        let m =
            [Left, Right, WordLeft, WordRight, Up, Down, PageUp(3), PageDown(3), LineStart, LineEnd, DocStart, DocEnd]
                [usize::from(*b) % 12];
        c.move_by(lines.as_slice(), m, i % 2 == 0);
        if b % 7 == 0 {
            c.drag_to(lines.as_slice(), caret::Pos::new(usize::from(*b), i));
        }
    }
    let _ = caret::selected_text(lines.as_slice(), &c);
}

/// OpenRouter's answers to a key check, catalogue search, and curl config quoting.
pub fn openrouter(text: &str) {
    if let Some((status, body)) = crate::openrouter::split_status(text) {
        let _ = crate::openrouter::answer(status, &body, "m").map_err(|p| p.message());
    }
    let _ = crate::openrouter::answer(200, text, "m");
    let _ = crate::openrouter::key_info(text).map(|k| k.credit());
    if let Ok(models) = crate::openrouter::catalogue::parse(text) {
        for m in crate::openrouter::search(&models, text.get(..8).unwrap_or("")) {
            let _ = (m.price(), m.context_label(), m.is_free());
        }
    }
    let _ = crate::openrouter::valid_model_id(text);
    let _ = crate::openrouter::import::find(|_| None, Some(text));
    let _ = crate::openrouter::import::reg_value(text, "OPENROUTER_API_KEY");
    if let Some(config) = crate::openrouter::curl_config(text, "https://openrouter.ai/api/v1/key", None) {
        assert_eq!(config.lines().count(), 2, "{config:?}");
    }
}

/// An agent rule file (`agent_panes`), its patterns, and terminal link scanners over screen text.
pub fn agent_rule(text: &str) {
    if let Ok(rule) = crate::agent_panes::parse(text) {
        let _ = crate::agent_panes::detect(&rule, text);
        let id = crate::agent_panes::resume_id(&rule, text);
        let _ = crate::agent_panes::resume_argv(&rule, id.as_deref());
        let _ = rule.submit_bytes();
    }
    for r in crate::terminal::find_urls(text) {
        assert!(text.is_char_boundary(r.start) && text.is_char_boundary(r.end));
    }
    for f in crate::links::find(text) {
        assert!(text.is_char_boundary(f.range.start) && text.is_char_boundary(f.range.end));
    }
    let _ = crate::links::file_url(text);
    let _ = crate::links::link_target(text, Some(std::path::Path::new("/work")));
}

/// Control protocol line parser (`control::protocol`).
pub fn control_request(text: &str) {
    for line in text.lines() {
        let _ = crate::control::protocol::parse_incoming(line);
    }
}

/// Kitty graphics protocol stream filter and command parser (`terminal::kitty`).
pub fn kitty_graphics(bytes: &[u8]) {
    crate::terminal::kitty::fuzz(bytes);
}

/// Syntax highlighting in every language: ranges must stay in bounds, on char boundaries,
/// sorted and non-overlapping.
pub fn highlight(text: &str) {
    for lang in crate::highlight::Lang::ALL {
        let mut h = crate::highlight::Highlighter::new(lang);
        for line in text.split('\n') {
            let line = line.strip_suffix('\r').unwrap_or(line);
            let mut end = 0;
            for (r, _) in h.line(line) {
                assert!(r.start >= end && r.start <= r.end && r.end <= line.len(), "{lang:?} {r:?} in {line:?}");
                assert!(line.is_char_boundary(r.start) && line.is_char_boundary(r.end));
                end = r.end;
            }
        }
    }
}

/// Named layouts, custom themes, custom commands, CLI version & update parsers.
pub fn config_files(text: &str) {
    let _ = crate::named_layouts::parse(text);
    let _ = crate::themes::parse("fuzz", text);
    let _ = crate::user_commands::parse(text);
    let _ = cli::is_newer(text, "1.0.0");
    let _ = update::expected_sum(text, "kynex-x86_64-pc-windows-msvc.zip");
    let _ = crate::migrate::migrate(text);
}

/// The CLI's stream-json output, one event per line, as a live session reads it.
pub fn stream_json(text: &str) {
    use crate::claude::usage;
    let mut s = Session::new(Kind::Chat, PathBuf::new());
    for line in text.lines() {
        if let Ok(v) = serde_json::from_str::<Value>(line) {
            s.handle(v);
        }
        let _ = s.pulse().map(|p| p.label("Claude"));
    }
    let _ = crate::claude::mcp::handoff(&s.items);
    let _ = crate::claude::mcp::health(&s.mcp);
    let _ = crate::claude::transcript::rows(&s.items);
    if let Some(limits) = s.take_limits() {
        let now = limits.at(usage::now());
        let _ = [now.five_hour, now.seven_day].map(|w| w.map(|w| (w.percent(), w.level())));
        let _ = limits.describe(0);
    }
}

/// Codex App-Server v2 JSON-RPC messages (notifications, responses, approvals,
/// `model/list`, `skills/list`, `mcpServerStatus/list`, `rateLimits`, `@image` linking).
pub fn codex_app_server(text: &str) {
    use std::sync::Arc;

    use crate::claude::{mcp, transcript};
    use crate::codex::app_server;
    use crate::codex::session::CodexSession;
    let mut s = CodexSession::new(PathBuf::new(), Arc::new(|| {}));
    for line in text.lines() {
        if let Ok(v) = serde_json::from_str::<Value>(line) {
            let _ = app_server::parse_models(&v);
            let _ = app_server::parse_skills(&v);
            let _ = app_server::parse_mcp_servers(&v);
            let _ = app_server::parse_rate_limits(&v);
            let _ = app_server::parse_plan(&v);
            let _ = app_server::format_guardian_action(&v);
            s.handle(v);
        }
        let _ = s.pulse().map(|p| p.label("Codex"));
    }
    let _ = app_server::linked_image_paths(&PathBuf::new(), text);
    let _ = app_server::mentioned_skill_names(text);
    let _ = app_server::parse_turn_diff(text);
    let _ = mcp::health(&s.mcp);
    let _ = transcript::rows(&s.items);
}

/// The chat transcript's Markdown parser (`markdown::parse`).
pub fn markdown(text: &str) {
    let _ = crate::markdown::parse(text);
}

/// A Claude Code transcript on disk: replayed into a session, listed, rewound.
pub fn transcript(text: &str) {
    use crate::claude::{rewind, tasks};
    let mut s = Session::new(Kind::Chat, PathBuf::new());
    for v in rewind::branch(text) {
        s.replay_entry(v);
    }
    let _ = rewind::points_in(text);
    for line in text.lines() {
        let _ = rewind::parse_time(line);
        let _ = tasks::parse_notification(line);
    }
}

/// A session log read back from its end: every line, at a chunk size the first
/// byte picks, must come out as reading forward finds it; then the branch is
/// walked and replayed as a session opens.
pub fn session_log(bytes: &[u8]) {
    use std::io::Cursor;

    use crate::claude::session_log::{Branch, lines_back, read_span};
    let chunk = u64::from(bytes.first().copied().unwrap_or(1) % 64) + 1;
    let mut back = Vec::new();
    lines_back(&mut Cursor::new(bytes), bytes.len() as u64, chunk, u64::MAX, |offset, line| {
        back.push((offset, line.to_vec()));
        true
    })
    .unwrap();
    let mut forward = Vec::new();
    let mut offset = 0;
    for line in bytes.split_inclusive(|b| *b == b'\n') {
        let l = line.strip_suffix(b"\n").unwrap_or(line);
        let l = l.strip_suffix(b"\r").unwrap_or(l);
        if !l.is_empty() {
            forward.push((offset, l.to_vec()));
        }
        offset += line.len() as u64;
    }
    forward.reverse();
    assert_eq!(back, forward);

    let mut r = Cursor::new(bytes);
    let mut recent = Vec::new();
    let walked = Branch { recent: chunk as usize }.walk(&mut r, None, |v| {
        recent = v;
        true
    });
    if let Ok(Some(w)) = walked {
        let mut buf = Vec::new();
        let older: Vec<Value> = w.older.iter().rev().filter_map(|s| read_span(&mut r, *s, &mut buf)).collect();
        let mut s = Session::new(Kind::Chat, PathBuf::new());
        for v in older.into_iter().chain(recent.into_iter().rev().map(|(_, v)| v)) {
            s.replay_entry(v);
        }
    }
}

/// `@file` mentions: the token at every cursor position, and a list of paths
/// (the lines after the first) matched against the first line. Matched
/// positions are in order, in bounds and on char boundaries.
pub fn mentions(text: &str) {
    use crate::claude::mentions::{Files, at_cursor, insert_text, replace_range};
    for (cursor, _) in text.char_indices() {
        if let Some((range, query)) = at_cursor(text, cursor) {
            assert!(range.end == cursor && text[range.clone()].ends_with(query), "{range:?}");
            let whole = replace_range(text, range);
            assert!(text.is_char_boundary(whole.end));
        }
    }
    // Find in the transcript: the first line looked for in the rest.
    let (query, paths) = text.split_once('\n').unwrap_or((text, ""));
    let mut last = 0;
    for r in crate::claude::find::occurrences(paths, query) {
        assert!(last <= r.start && r.start < r.end && r.end <= paths.len(), "{r:?}");
        assert!(paths.is_char_boundary(r.start) && paths.is_char_boundary(r.end), "{r:?}");
        last = r.end;
    }
    let files = Files::new(paths.lines().map(str::to_string).collect());
    for m in files.matching(query, 50) {
        let entry = &files.entries[m.index];
        let _ = insert_text(entry);
        let mut last = None;
        for &p in &m.positions {
            assert!(p < entry.len() && entry.is_char_boundary(p) && last.is_none_or(|l| l < p), "{m:?} in {entry:?}");
            last = Some(p);
        }
    }
}
