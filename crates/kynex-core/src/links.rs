//! File paths in Claude's text (prose, inline code, tool row summaries), for
//! clickable links: `src/app/mod.rs:123`, `C:\x\y.rs:12:5`, `main.rs#L12`.
//! `find` only looks at the text; the app checks `exists` off the UI thread
//! before showing a link, so a false positive here just stays plain text.

use std::ops::Range;
use std::path::{Path, PathBuf};

/// A path found in some text, with the line (and column) it points at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileRef {
    /// Bytes of the path plus its `:line[:col]` / `#L12` suffix: what gets underlined.
    pub range: Range<usize>,
    pub path: String,
    pub line: Option<u32>,
    pub col: Option<u32>,
}

/// Extensions a bare file name (no separator) needs to count as a path, so
/// `example.com`, `e.g.` and `1.2.3` stay text.
const EXTENSIONS: &str = "rs toml lock md markdown txt json jsonc json5 yml yaml xml ini cfg conf env \
    ts tsx js jsx mjs cjs mts cts vue svelte css scss sass less html htm py pyi ipynb rb go mod sum \
    c h cc cpp cxx hpp hh cs csproj sln fs java kt kts gradle swift m mm scala clj ex exs erl hs ml \
    lua php pl r dart zig nim jl sql graphql proto sh bash zsh fish ps1 psm1 psd1 bat cmd nix tf hcl \
    dockerfile make mk cmake svg png jpg jpeg gif webp bmp ico pdf csv tsv log diff patch wgsl glsl hlsl \
    metal wasm rst tex adoc org plist props targets vcxproj editorconfig gitignore gitattributes";

/// Bare names without an extension that are still clearly files.
const NAMES: &[&str] = &["Makefile", "Dockerfile", "Justfile", "Rakefile", "Gemfile", "LICENSE", "CODEOWNERS"];

/// Candidate file paths in `text` (prose, an inline code span, a tool row
/// summary). Pure; doesn't touch the disk. Ranges are sorted, don't overlap
/// and sit on char boundaries. Quoted paths (`"..."`, `'...'`) may contain spaces.
pub fn find(text: &str) -> Vec<FileRef> {
    let mut out = Vec::new();
    let mut start = None;
    let mut iter = text.char_indices().peekable();
    while let Some((i, c)) = iter.next() {
        if start.is_none()
            && (c == '"' || c == '\'')
            && let Some((inner_end, r)) = quoted_path(text, i, c)
        {
            out.push(r);
            while iter.peek().is_some_and(|&(j, _)| j <= inner_end) {
                iter.next();
            }
            continue;
        }
        if is_delimiter(c) {
            if let Some(s) = start.take()
                && let Some(r) = token(text, s, i)
            {
                out.push(r);
            }
        } else if start.is_none() {
            start = Some(i);
        }
    }
    if let Some(s) = start
        && let Some(r) = token(text, s, text.len())
    {
        out.push(r);
    }
    out
}

/// Matches a quoted path with spaces (`"C:\My Files\a.png"`, `'/Users/me/Application Support/x.png'`).
/// Returns `(closing_quote_byte_index, FileRef)`.
fn quoted_path(text: &str, open_at: usize, quote: char) -> Option<(usize, FileRef)> {
    let inner_start = open_at + quote.len_utf8();
    let rest = &text[inner_start..];
    let rel_end = rest.find(quote)?;
    if rel_end == 0 || rel_end > 1024 {
        return None;
    }
    let inner = &rest[..rel_end];
    if !inner.chars().any(char::is_whitespace) || inner.chars().any(char::is_control) || inner.contains("://") {
        return None;
    }
    let (path, line, col, path_end) = split_suffix(inner);
    if !is_path(path) {
        return None;
    }
    let inner_end = inner_start + rel_end;
    let range_end = if line.is_some() || path_end == inner.len() { inner_end } else { inner_start + path_end };
    Some((inner_end, FileRef { range: inner_start..range_end, path: path.to_string(), line, col }))
}

/// `path` against `cwd`: absolute paths as they are, `~/` from the home folder.
/// Pure apart from looking up the home folder.
pub fn resolve(cwd: &Path, path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\"))
        && let Some(home) = dirs::home_dir()
    {
        return home.join(rest);
    }
    if is_drive(path) || Path::new(path).is_absolute() {
        return PathBuf::from(path);
    }
    let rel = path.strip_prefix("./").or_else(|| path.strip_prefix(".\\")).unwrap_or(path);
    cwd.join(rel)
}

/// Whether `path` (against `cwd`) is a file. Blocking: touches the disk.
pub fn exists(cwd: &Path, path: &str) -> bool {
    resolve(cwd, path).is_file()
}

fn is_delimiter(c: char) -> bool {
    c.is_whitespace()
        || matches!(c, '`' | '"' | '<' | '>' | '|' | '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';' | '=' | '*')
}

/// `C:\` or `C:/` at the start.
fn is_drive(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')
}

/// The path in `text[start..end]`, one whitespace/delimiter-separated token.
fn token(text: &str, mut start: usize, mut end: usize) -> Option<FileRef> {
    if end - start > 1024 {
        return None;
    }
    let mut t = &text[start..end];
    // Leading quotes and Claude Code's `@file` mentions; trailing sentence punctuation.
    while let Some(c) = t.chars().next().filter(|c| matches!(c, '\'' | '@' | '«' | '“' | '‘')) {
        start += c.len_utf8();
        t = &text[start..end];
    }
    while let Some(c) = t.chars().last().filter(|c| matches!(c, '.' | ':' | '\'' | '!' | '?' | '…' | '»' | '”' | '’'))
    {
        end -= c.len_utf8();
        t = &text[start..end];
    }
    if t.is_empty() || t.contains("://") || t.contains('@') || t.to_ascii_lowercase().starts_with("www.") {
        return None;
    }
    let (path, line, col, path_end) = split_suffix(t);
    // The range covers `#L12` but not other anchors (`README.md#install`).
    let range_end = if line.is_some() || path_end == t.len() { end } else { start + path_end };
    if !is_path(path) {
        return None;
    }
    Some(FileRef { range: start..range_end, path: path.to_string(), line, col })
}

/// Splits `t` into its path and its `:line[:col]` / `#L12[-L20]` suffix, with
/// where the path ends in `t`.
fn split_suffix(t: &str) -> (&str, Option<u32>, Option<u32>, usize) {
    if let Some(hash) = t.find('#') {
        let frag = &t[hash + 1..];
        let line = frag.strip_prefix('L').map(|f| f.split("-L").next().unwrap_or(f)).and_then(digits);
        let range_ok = frag.strip_prefix('L').is_some_and(|f| match f.split_once("-L") {
            Some((_, b)) => digits(b).is_some(),
            None => true,
        });
        return (&t[..hash], line.filter(|_| range_ok), None, hash);
    }
    let Some((head, last)) = t.rsplit_once(':') else { return (t, None, None, t.len()) };
    let Some(n) = digits(last) else { return (t, None, None, t.len()) };
    if let Some((path, line)) = head.rsplit_once(':')
        && let Some(l) = digits(line)
    {
        return (path, Some(l), Some(n), path.len());
    }
    (head, Some(n), None, head.len())
}

fn digits(s: &str) -> Option<u32> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// Whether `p` (suffix gone) looks like a file path rather than a word.
fn is_path(p: &str) -> bool {
    if p.is_empty() || p.contains(['?', '#', '\'', '$', '%', '!', '&', '+', '^']) {
        return false;
    }
    let drive = is_drive(p);
    // A colon only as a drive letter's: `localhost:8080`, `a:b` aren't paths.
    if p.char_indices().any(|(i, c)| c == ':' && !(drive && i == 1)) {
        return false;
    }
    if !p.chars().any(char::is_alphabetic) {
        return false;
    }
    let posix_abs = p.starts_with('/');
    if p.starts_with("//") || p.starts_with("\\\\") {
        return false; // URLs without a scheme, UNC paths
    }
    let has_sep = p.contains(['/', '\\']);
    let last = p.rsplit(['/', '\\']).next().unwrap_or(p);
    let explicit = ["./", "../", ".\\", "..\\", "~/", "~\\"].iter().any(|pre| p.starts_with(pre));
    if drive || explicit {
        return true;
    }
    if posix_abs {
        // `/clear`, `/model` are slash commands: an absolute path needs a folder or an extension.
        return p[1..].contains('/') || has_ext(last);
    }
    if has_sep {
        // `and/or`, `km/h`, `2024/01/02` have no extension.
        return has_ext(last);
    }
    NAMES.contains(&p) || known_ext(p)
}

/// `name.ext` where ext has a letter: `mod.rs`, not `1.5`.
fn has_ext(name: &str) -> bool {
    match name.rsplit_once('.') {
        Some((_, ext)) => {
            !ext.is_empty()
                && ext.len() <= 12
                && ext.bytes().all(|b| b.is_ascii_alphanumeric())
                && ext.bytes().any(|b| b.is_ascii_alphabetic())
        }
        None => false,
    }
}

/// A bare `name.ext` with an extension from `EXTENSIONS`.
fn known_ext(name: &str) -> bool {
    let Some((stem, ext)) = name.rsplit_once('.') else { return false };
    !stem.is_empty()
        && !stem.ends_with('.')
        && stem.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'))
        && EXTENSIONS.split_whitespace().any(|e| e.eq_ignore_ascii_case(ext))
}

/// The file a `file://` URL in a link points at, with the line (and column) in its
/// `#L12` / `#L12C5` fragment or a `:12[:5]` suffix: `file:///C:/x/a.rs#L3` is
/// `C:\x\a.rs` at line 3 on Windows. `None` for anything else, or a file on another host.
pub fn file_url(url: &str) -> Option<FileRef> {
    let rest = url.strip_prefix("file://").or_else(|| url.strip_prefix("FILE://"))?;
    // `file:///path`, `file://localhost/path`, or `file://C:/path`; another host isn't this machine's.
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    if !rest.starts_with('/') && !is_drive(rest) {
        return None;
    }
    let (path, fragment) = rest.split_once('#').unwrap_or((rest, ""));
    let path = path.split('?').next().unwrap_or(path);
    let mut path = percent_decode(path)?;
    // `/C:/x` is `C:/x`.
    if path.len() >= 3
        && path.starts_with('/')
        && path.as_bytes()[2] == b':'
        && path.as_bytes()[1].is_ascii_alphabetic()
    {
        path.remove(0);
    }
    let (mut line, mut col) = (None, None);
    if let Some(l) = fragment.strip_prefix('L').or_else(|| fragment.strip_prefix('l')) {
        let (l, c) = l.split_once(['C', 'c']).unwrap_or((l, ""));
        line = l.split('-').next().and_then(|n| n.parse().ok());
        col = c.parse().ok();
    } else if let Some((p, l, c)) = line_suffix(&path) {
        (line, col) = (Some(l), c);
        path = p;
    }
    if cfg!(windows) {
        path = path.replace('/', "\\");
    }
    Some(FileRef { range: 0..url.len(), path, line, col })
}

/// Resolves a Markdown link destination (`[label](dest)`) to a local file path and optional
/// 1-based line number, or `None` when it is an external URL (`https://`, `mailto:`, etc.)
/// or an in-page `#anchor`. Handles `file://` URLs, relative paths (`docs/checklist.md`,
/// `./a.rs#L12`, `README.md:10`), Windows paths (`C:/...`, `/C:/...`, `C:\...`), POSIX absolute
/// paths, `~/...`, and percent-encoded spaces (`%20`).
pub fn link_target(url: &str, cwd: Option<&Path>) -> Option<(PathBuf, Option<u32>)> {
    let url = url.trim();
    if url.is_empty() {
        return None;
    }
    if let Some(f) = file_url(url) {
        return Some((PathBuf::from(f.path), f.line));
    }
    if url.starts_with('#') || url.starts_with("//") || url.to_ascii_lowercase().starts_with("www.") {
        return None;
    }
    if is_external_scheme(url) {
        return None;
    }
    let (raw_path, fragment) = url.split_once('#').unwrap_or((url, ""));
    let raw_path = raw_path.split('?').next().unwrap_or(raw_path);
    if raw_path.is_empty() {
        return None;
    }
    let mut path = percent_decode(raw_path).unwrap_or_else(|| raw_path.to_string());
    if path.len() >= 3
        && path.starts_with('/')
        && path.as_bytes()[2] == b':'
        && path.as_bytes()[1].is_ascii_alphabetic()
    {
        path.remove(0);
    }
    let mut line = None;
    if let Some(l) = fragment.strip_prefix('L').or_else(|| fragment.strip_prefix('l')) {
        let (l, _) = l.split_once(['C', 'c']).unwrap_or((l, ""));
        line = l.split('-').next().and_then(|n| n.parse().ok());
    } else if let Some((p, l, _)) = line_suffix(&path) {
        line = Some(l);
        path = p;
    }
    if path.is_empty() {
        return None;
    }
    let resolved = if path.starts_with("~/") || path.starts_with("~\\") {
        resolve(cwd.unwrap_or_else(|| Path::new("")), &path)
    } else if is_drive(&path) || Path::new(&path).is_absolute() {
        if cfg!(windows) { PathBuf::from(path.replace('/', "\\")) } else { PathBuf::from(path) }
    } else {
        let cwd = cwd?;
        let norm = if cfg!(windows) { path.replace('/', "\\") } else { path };
        resolve(cwd, &norm)
    };
    Some((resolved, line))
}

/// Whether `url` starts with an external URI scheme (`https://`, `vscode://`, `mailto:`, etc.)
/// rather than a Windows drive (`C:\...`) or a filename with `:line` (`README.md:12`).
fn is_external_scheme(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once(':') else { return false };
    if scheme.len() < 2
        || !scheme.as_bytes()[0].is_ascii_alphabetic()
        || !scheme.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
    {
        return false;
    }
    if rest.starts_with("//") {
        return true;
    }
    matches!(scheme.to_ascii_lowercase().as_str(), "mailto" | "tel" | "sms" | "data" | "javascript" | "about" | "blob")
}

/// `path:12` or `path:12:5`, split; `None` when there's no line number on the end.
fn line_suffix(path: &str) -> Option<(String, u32, Option<u32>)> {
    let (head, last) = path.rsplit_once(':')?;
    let last: u32 = last.parse().ok()?;
    match head.rsplit_once(':') {
        Some((p, l)) if l.parse::<u32>().is_ok() => Some((p.to_string(), l.parse().ok()?, Some(last))),
        _ => Some((head.to_string(), last, None)),
    }
}

/// `%20` and the like decoded, as UTF-8; `None` when they don't make text.
fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = bytes.get(i + 1..i + 3).filter(|h| h.iter().all(u8::is_ascii_hexdigit))?;
            out.push(u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_urls_become_paths_with_lines() {
        let sep = |p: &str| if cfg!(windows) { p.replace('/', "\\") } else { p.to_string() };
        let r = file_url("file:///C:/Users/me/repo/hello.txt").unwrap();
        assert_eq!((r.path, r.line), (sep("C:/Users/me/repo/hello.txt"), None));
        let r = file_url("file:///C:/work/src/main.rs#L12").unwrap();
        assert_eq!((r.path, r.line, r.col), (sep("C:/work/src/main.rs"), Some(12), None));
        let r = file_url("file:///home/me/a%20b.rs#L3C7").unwrap();
        assert_eq!((r.path, r.line, r.col), (sep("/home/me/a b.rs"), Some(3), Some(7)));
        let r = file_url("file:///c%3A/Users/me/x.rs:40:2").unwrap();
        assert_eq!((r.path, r.line, r.col), (sep("c:/Users/me/x.rs"), Some(40), Some(2)));
        let r = file_url("file://localhost/etc/hosts").unwrap();
        assert_eq!(r.path, sep("/etc/hosts"));
        let r = file_url("file://C:/Users/me/checklist.md#L5").unwrap();
        assert_eq!((r.path, r.line), (sep("C:/Users/me/checklist.md"), Some(5)));
        assert!(file_url("file://server/share/x").is_none());
        assert!(file_url("https://example.com/a.rs").is_none());
        assert!(file_url("file:///bad%ZZ").is_none());
        assert!(file_url("file:///trail%2").is_none());
    }

    #[test]
    fn markdown_link_targets_resolve_local_files_and_keep_urls() {
        let sep = |p: &str| if cfg!(windows) { p.replace('/', "\\") } else { p.to_string() };
        let cwd = Path::new("/work/app");
        assert_eq!(link_target("docs/checklist.md", Some(cwd)), Some((cwd.join(sep("docs/checklist.md")), None)));
        assert_eq!(
            link_target("./docs/roadmap.md#L12-L20", Some(cwd)),
            Some((cwd.join(sep("docs/roadmap.md")), Some(12)))
        );
        assert_eq!(
            link_target("docs/my%20notes.md#step-6", Some(cwd)),
            Some((cwd.join(sep("docs/my notes.md")), None))
        );
        assert_eq!(link_target("README.md:42", Some(cwd)), Some((cwd.join("README.md"), Some(42))));
        assert_eq!(
            link_target("/C:/Users/me/docs/checklist.md#L7", Some(cwd)),
            Some((PathBuf::from(sep("C:/Users/me/docs/checklist.md")), Some(7)))
        );
        assert_eq!(
            link_target("C:/Users/me/docs/roadmap.md", None),
            Some((PathBuf::from(sep("C:/Users/me/docs/roadmap.md")), None))
        );
        assert_eq!(
            link_target("file:///C:/Users/me/docs/roadmap.md#L3", None),
            Some((PathBuf::from(sep("C:/Users/me/docs/roadmap.md")), Some(3)))
        );
        assert_eq!(link_target("docs/checklist.md", None), None);
        assert_eq!(link_target("https://example.com/docs/a.md", Some(cwd)), None);
        assert_eq!(link_target("http://localhost:3000", Some(cwd)), None);
        assert_eq!(link_target("mailto:dev@example.com", Some(cwd)), None);
        assert_eq!(link_target("vscode://file/C:/x.rs", Some(cwd)), None);
        assert_eq!(link_target("#section-1", Some(cwd)), None);
        assert_eq!(link_target("//cdn.example.com/a.js", Some(cwd)), None);
        assert_eq!(link_target("www.example.com", Some(cwd)), None);
    }

    fn paths(text: &str) -> Vec<(String, Option<u32>, Option<u32>)> {
        find(text).into_iter().map(|r| (r.path, r.line, r.col)).collect()
    }

    fn one(text: &str) -> FileRef {
        let found = find(text);
        assert_eq!(found.len(), 1, "{text:?}: {found:?}");
        found.into_iter().next().unwrap()
    }

    #[test]
    fn relative_paths_and_suffixes() {
        let r = one("see src/app/mod.rs:123 for that");
        assert_eq!((r.path.as_str(), r.line, r.col), ("src/app/mod.rs", Some(123), None));
        assert_eq!(&"see src/app/mod.rs:123 for that"[r.range], "src/app/mod.rs:123");
        assert_eq!(paths("src/main.rs:12:5"), [("src/main.rs".into(), Some(12), Some(5))]);
        assert_eq!(paths("./build"), [("./build".into(), None, None)]);
        assert_eq!(paths("..\\x"), [("..\\x".into(), None, None)]);
        assert_eq!(paths("~/notes.md"), [("~/notes.md".into(), None, None)]);
        assert_eq!(paths(".github/workflows/ci.yml"), [(".github/workflows/ci.yml".into(), None, None)]);
    }

    #[test]
    fn github_line_anchors() {
        let t = "at crates/x/lib.rs#L12.";
        let r = one(t);
        assert_eq!((r.path.as_str(), r.line), ("crates/x/lib.rs", Some(12)));
        assert_eq!(&t[r.range], "crates/x/lib.rs#L12");
        assert_eq!(paths("lib.rs#L12-L20"), [("lib.rs".into(), Some(12), None)]);
        let t = "README.md#install";
        let r = one(t);
        assert_eq!((r.path.as_str(), r.line, &t[r.range]), ("README.md", None, "README.md"));
    }

    #[test]
    fn windows_paths() {
        assert_eq!(paths(r"open C:\x\y.rs:4"), [(r"C:\x\y.rs".into(), Some(4), None)]);
        assert_eq!(paths("C:/Users/me/repo"), [("C:/Users/me/repo".into(), None, None)]);
        assert_eq!(paths(r"src\app\mod.rs:3:9"), [(r"src\app\mod.rs".into(), Some(3), Some(9))]);
        assert!(paths(r"\\server\share\x.rs").is_empty());
    }

    #[test]
    fn posix_paths() {
        assert_eq!(paths("/usr/lib/x.rs:7"), [("/usr/lib/x.rs".into(), Some(7), None)]);
        assert_eq!(paths("/etc/hosts"), [("/etc/hosts".into(), None, None)]);
        assert!(paths("run /clear or /model").is_empty());
    }

    #[test]
    fn bare_names() {
        assert_eq!(
            paths("Edit Cargo.toml and main.rs."),
            [("Cargo.toml".into(), None, None), ("main.rs".into(), None, None)]
        );
        assert_eq!(paths("the Makefile"), [("Makefile".into(), None, None)]);
        assert_eq!(paths("check.ps1:3"), [("check.ps1".into(), Some(3), None)]);
    }

    #[test]
    fn strips_punctuation() {
        for t in [
            "(src/a.rs)",
            "[src/a.rs]",
            "'src/a.rs'",
            "\"src/a.rs\",",
            "`src/a.rs`:",
            "src/a.rs;",
            "**src/a.rs**",
            "@src/a.rs",
        ] {
            let r = one(t);
            assert_eq!(r.path, "src/a.rs", "{t}");
            assert_eq!(&t[r.range], "src/a.rs", "{t}");
        }
        assert_eq!(paths("(src/a.rs:4)."), [("src/a.rs".into(), Some(4), None)]);
    }

    #[test]
    fn finds_quoted_paths_with_spaces() {
        let win = r#"see "C:\Users\Jane Doe\AppData\Roaming\kynex\pasted\paste-1.png" ok"#;
        let r = one(win);
        assert_eq!(r.path, r"C:\Users\Jane Doe\AppData\Roaming\kynex\pasted\paste-1.png");
        assert_eq!(&win[r.range], r"C:\Users\Jane Doe\AppData\Roaming\kynex\pasted\paste-1.png");

        let mac = "open '/Users/me/Library/Application Support/kynex/pasted/paste-2.png'";
        let r = one(mac);
        assert_eq!(r.path, "/Users/me/Library/Application Support/kynex/pasted/paste-2.png");
        assert_eq!(&mac[r.range], "/Users/me/Library/Application Support/kynex/pasted/paste-2.png");

        // Regular quoted prose isn't treated as a path.
        assert!(paths(r#"she said "hello world" today"#).is_empty());
    }

    #[test]
    fn leaves_non_paths_alone() {
        for t in [
            "https://example.com/a/b.rs",
            "see www.example.com",
            "example.com",
            "version 1.2.3",
            "mail me@example.com",
            "git@github.com:x/y.git",
            "e.g. this, i.e. that.",
            "It works. Done.",
            "and/or km/h 2024/01/02 1/2.5",
            "localhost:8080 12:30",
            "src/*.rs",
            "//cdn.example.com/x.js",
            "a:b.rs",
            "",
        ] {
            assert!(paths(t).is_empty(), "{t:?}: {:?}", find(t));
        }
    }

    #[test]
    fn non_ascii_is_safe() {
        let t = "é src/日本.rs:3 ünï/ç.md… «main.rs» 😀/x.rs";
        let found = find(t);
        for r in &found {
            assert!(t.is_char_boundary(r.range.start) && t.is_char_boundary(r.range.end));
        }
        assert_eq!(found[0].path, "src/日本.rs");
        assert!(found.iter().any(|r| r.path == "ünï/ç.md"));
        assert!(found.iter().any(|r| r.path == "main.rs"));
        for t in ["é:", "日本.rs:", ":é", "#é", "é#L", "\u{0}", "C:é"] {
            let _ = find(t);
        }
    }

    #[test]
    fn resolves_against_cwd() {
        let cwd = Path::new("/work/app");
        assert_eq!(resolve(cwd, "src/x.rs"), cwd.join("src/x.rs"));
        assert_eq!(resolve(cwd, "./x.rs"), cwd.join("x.rs"));
        assert_eq!(resolve(cwd, r"C:\x\y.rs"), PathBuf::from(r"C:\x\y.rs"));
        if let Some(home) = dirs::home_dir() {
            assert_eq!(resolve(cwd, "~/a.md"), home.join("a.md"));
        }
        #[cfg(unix)]
        assert_eq!(resolve(cwd, "/usr/x.rs"), PathBuf::from("/usr/x.rs"));
    }

    #[test]
    fn exists_checks_files() {
        let dir = std::env::temp_dir().join(format!("kynex-links-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/a.rs"), "").unwrap();
        assert!(exists(&dir, "src/a.rs"));
        assert!(!exists(&dir, "src"));
        assert!(!exists(&dir, "src/b.rs"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
