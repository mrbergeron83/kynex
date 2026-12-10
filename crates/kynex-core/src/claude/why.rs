//! Why Claude Code is asking: the reason a `can_use_tool` request carries
//! (`decision_reason_type`, and for a rule `decision_reason_rule_source`), in
//! words, so a prompt in Auto mode isn't a mystery. And when it didn't ask at
//! all: a call auto mode's safety check refused outright, and the allow rules
//! that would let it through next time.

use serde_json::Value;

/// What the CLI says when auto mode's safety check refuses a call without
/// asking. No prompt comes; it's the call's error result.
const AUTO_DENIED: &str = "denied by the Claude Code auto mode classifier";

/// Why auto mode refused a call without asking ("Modify Shared Resources"),
/// read from its error result; empty if it gave no reason. `None` for any
/// other result.
pub fn auto_denied(content: &str) -> Option<String> {
    let rest = &content[content.find(AUTO_DENIED)? + AUTO_DENIED.len()..];
    let Some(reason) = rest.find("Reason:").map(|i| rest[i + "Reason:".len()..].trim_start()) else {
        return Some(String::new());
    };
    let reason = match reason.strip_prefix('[') {
        Some(r) => r.split(']').next().unwrap_or(""),
        None => reason.split(['\n', '.']).next().unwrap_or(""),
    };
    Some(reason.trim().to_string())
}

/// Allow rules that would let a refused call through next time:
/// - MCP tools: the tool itself, then its whole server.
/// - `Bash` / `PowerShell`: prefix wildcard rules (e.g. `PowerShell(az containerapp update *)`)
///   extracted from the command(s), even for long, piped, or multi-line commands.
/// - `WebFetch`: the host's domain rule (`WebFetch(domain:...)`).
///
/// Empty for anything else, which is better set in the rules editor than guessed at.
pub fn allow_rules(tool: &str, input: &Value) -> Vec<String> {
    if crate::claude::mcp::split(tool).is_some() {
        return std::iter::once(tool.to_string()).chain(crate::claude::mcp::server_rule(tool)).collect();
    }
    match tool {
        "Bash" | "PowerShell" => {
            let Some(cmd) = input["command"].as_str().map(str::trim).filter(|c| !c.is_empty()) else {
                return Vec::new();
            };
            shell_allow_rules(tool, cmd)
        }
        "WebFetch" => {
            input["url"].as_str().and_then(url_host).map(|h| vec![format!("WebFetch(domain:{h})")]).unwrap_or_default()
        }
        _ => Vec::new(),
    }
}

/// Prefix allow rules for the commands invoked inside a `Bash` or `PowerShell`
/// script, e.g. `PowerShell(az containerapp update *)`. Caps at 3 distinct rules.
fn shell_allow_rules(tool: &str, cmd: &str) -> Vec<String> {
    let mut primary = Vec::new();
    let mut fallback = Vec::new();
    for seg in split_shell_segments(cmd) {
        let Some((prog, prefix)) = extract_command_prefix(seg) else { continue };
        let rule = format!("{tool}({prefix} *)");
        if is_pipeline_noise(&prog, &prefix) {
            push_unique(&mut fallback, rule);
        } else {
            push_unique(&mut primary, rule);
        }
    }
    let mut rules = if !primary.is_empty() { primary } else { fallback };
    rules.truncate(3);
    rules
}

fn push_unique(list: &mut Vec<String>, item: String) {
    if !list.contains(&item) {
        list.push(item);
    }
}

/// Splits a shell command or script into segments on `;`, newlines, `&&`, `||`,
/// `|`, `{`, and `}`, ignoring separators inside single or double quotes.
fn split_shell_segments(cmd: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = cmd.as_bytes();
    let mut start = 0usize;
    let mut i = 0usize;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            } else if q == b'"' && (b == b'\\' || b == b'`') && i + 1 < bytes.len() {
                i += 1;
            }
            i += 1;
            continue;
        }
        match b {
            b'\'' | b'"' => {
                quote = Some(b);
                i += 1;
            }
            b'\\' | b'`' if i + 1 < bytes.len() => {
                i += 2;
            }
            b';' | b'\n' | b'\r' | b'|' | b'{' | b'}' => {
                out.push(&cmd[start..i]);
                // Skip `||`.
                if b == b'|' && bytes.get(i + 1) == Some(&b'|') {
                    i += 2;
                } else {
                    i += 1;
                }
                start = i;
            }
            b'&' if bytes.get(i + 1) == Some(&b'&') => {
                out.push(&cmd[start..i]);
                i += 2;
                start = i;
            }
            _ => i += 1,
        }
    }
    if start < cmd.len() {
        out.push(&cmd[start..]);
    }
    out
}

/// Extracts `(program_lowercase, prefix)` from one shell segment, e.g.
/// `("az", "az containerapp update")` or `("git", "git push")`.
fn extract_command_prefix(segment: &str) -> Option<(String, String)> {
    let mut s = segment.trim();
    if s.is_empty() || s.starts_with('#') {
        return None;
    }
    // Strip PowerShell `$var = <cmd>` assignment prefix when the RHS is a command
    // (unwrapping one leading `$(` or `(` subexpression if present).
    if let Some(rhs) = strip_ps_assignment(s) {
        s = unwrap_subexpr(rhs.trim_start());
    }
    // Strip leading wrapper keywords (`then`, `do`, `else`, `env`) and Bash
    // `NAME=value` assignments (unwrapping `NAME=$(<cmd>` command substitutions
    // and skipping quoted values intact so words inside quotes are never read
    // as commands).
    loop {
        s = s.trim_start();
        if s.is_empty() {
            return None;
        }
        if let Some(rest) = strip_leading_wrapper(s) {
            s = rest;
            continue;
        }
        match strip_bash_assignment(s) {
            BashAssign::CommandSub(inner) => {
                s = inner;
                continue;
            }
            BashAssign::EnvPrefix(rest) => {
                s = rest;
                continue;
            }
            BashAssign::None => break,
        }
    }
    let mut words = s.split_whitespace();
    let raw_prog = words.next()?.trim_end_matches([')', '`']);
    if !is_program_token(raw_prog) {
        return None;
    }
    let prog = strip_exe_suffix(raw_prog).to_ascii_lowercase();
    if is_control_keyword(&prog) {
        return None;
    }
    let mut prefix = vec![raw_prog.to_string()];
    let max_sub = max_subcommands(&prog);
    if max_sub > 0 {
        for tok in words {
            let tok = tok.trim_end_matches([')', '`']);
            if !is_subcommand_token(tok) {
                break;
            }
            let sub_count = prefix.len() - 1;
            if sub_count >= max_sub {
                break;
            }
            if sub_count == 1 && !takes_second_subcommand(&prog, &prefix[1]) {
                break;
            }
            prefix.push(tok.to_string());
        }
    }
    Some((prog, prefix.join(" ")))
}

/// Unwraps a single leading `$(` or `(` (e.g. PowerShell `$r = (az ...)`).
fn unwrap_subexpr(s: &str) -> &str {
    s.strip_prefix("$(").or_else(|| s.strip_prefix('(')).map_or(s, str::trim_start)
}

/// Strips one leading shell wrapper word (`then`, `do`, `else`, `env`) when
/// followed by whitespace.
fn strip_leading_wrapper(s: &str) -> Option<&str> {
    let end = s.find(char::is_whitespace)?;
    let word = &s[..end];
    matches!(word.to_ascii_lowercase().as_str(), "then" | "do" | "else" | "env").then_some(&s[end..])
}

enum BashAssign<'a> {
    None,
    /// `NAME=$(<cmd>...)` or `NAME="$(<cmd>...)` — analyze the inner command.
    CommandSub(&'a str),
    /// `NAME=val <rest>` — skip the entire assignment value (respecting quotes) and continue on `<rest>`.
    EnvPrefix(&'a str),
}

/// Inspects a leading Bash `NAME=value` assignment without splitting inside quotes.
fn strip_bash_assignment(s: &str) -> BashAssign<'_> {
    let bytes = s.as_bytes();
    let name_len = bytes.iter().take_while(|b| b.is_ascii_alphanumeric() || **b == b'_').count();
    if name_len == 0 || !bytes[0].is_ascii_alphabetic() || bytes.get(name_len) != Some(&b'=') {
        return BashAssign::None;
    }
    if bytes.get(name_len + 1) == Some(&b'=') {
        return BashAssign::None;
    }
    let rhs = &s[name_len + 1..];
    if let Some(inner) = rhs
        .strip_prefix("$(")
        .or_else(|| rhs.strip_prefix("\"$("))
        .or_else(|| rhs.strip_prefix('`'))
        .or_else(|| rhs.strip_prefix("\"`"))
    {
        return BashAssign::CommandSub(inner.trim_start());
    }
    // Advance past the entire assigned value, respecting quotes and escapes.
    let rb = rhs.as_bytes();
    let mut i = 0usize;
    let mut quote: Option<u8> = None;
    while i < rb.len() {
        let b = rb[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            } else if q == b'"' && b == b'\\' && i + 1 < rb.len() {
                i += 1;
            }
            i += 1;
            continue;
        }
        match b {
            b'\'' | b'"' => {
                quote = Some(b);
                i += 1;
            }
            b'\\' if i + 1 < rb.len() => i += 2,
            b' ' | b'\t' | b'\n' | b'\r' => break,
            _ => i += 1,
        }
    }
    BashAssign::EnvPrefix(&rhs[i..])
}

/// If `s` starts with `$ident = <rhs>` (not `==`), returns `<rhs>`.
fn strip_ps_assignment(s: &str) -> Option<&str> {
    let rest = s.strip_prefix('$')?;
    let name_len = rest.bytes().take_while(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b':').count();
    if name_len == 0 {
        return None;
    }
    let after_name = rest[name_len..].trim_start();
    let after_eq = after_name.strip_prefix('=')?;
    if after_eq.starts_with('=') {
        return None;
    }
    Some(after_eq)
}

/// Valid bare program name (no quotes, variables, paths, flags, or operators).
fn is_program_token(tok: &str) -> bool {
    let bytes = tok.as_bytes();
    !bytes.is_empty()
        && bytes[0].is_ascii_alphabetic()
        && bytes.iter().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// Pure subcommand word (lowercase identifier/hyphen, not a flag, path, number, or URL).
fn is_subcommand_token(tok: &str) -> bool {
    let bytes = tok.as_bytes();
    !bytes.is_empty()
        && bytes[0].is_ascii_lowercase()
        && bytes.iter().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

fn strip_exe_suffix(prog: &str) -> &str {
    for suffix in [".exe", ".cmd", ".bat", ".ps1"] {
        if prog.len() > suffix.len() && prog[prog.len() - suffix.len()..].eq_ignore_ascii_case(suffix) {
            return &prog[..prog.len() - suffix.len()];
        }
    }
    prog
}

fn is_control_keyword(prog: &str) -> bool {
    matches!(
        prog,
        "if" | "elif"
            | "fi"
            | "for"
            | "foreach"
            | "in"
            | "done"
            | "while"
            | "until"
            | "case"
            | "esac"
            | "try"
            | "catch"
            | "finally"
            | "function"
            | "return"
            | "break"
            | "continue"
            | "exit"
            | "param"
            | "begin"
            | "process"
            | "end"
            | "switch"
    )
}

/// How many subcommand tokens `prog` may take in a permission rule prefix.
fn max_subcommands(prog: &str) -> usize {
    match prog {
        "az" | "gcloud" | "aws" => 3,
        "gh" | "git" | "docker" | "kubectl" | "helm" | "dotnet" | "npm" | "pnpm" | "yarn" | "bun" | "terraform"
        | "tofu" | "pulumi" | "winget" | "choco" | "scoop" | "brew" | "fly" | "flyctl" | "wrangler" | "supabase"
        | "vercel" | "heroku" | "railway" => 2,
        "cargo" | "rustup" | "uv" | "pip" | "pip3" | "poetry" | "conda" | "systemctl" | "service" | "apt"
        | "apt-get" | "dnf" | "pacman" | "go" | "mix" | "bundle" | "composer" | "gradle" | "mvn" | "knx" => 1,
        _ => 0,
    }
}

/// Whether `prog <first>` takes a second subcommand (rather than a positional arg
/// like `git push origin` or `docker run ubuntu`).
fn takes_second_subcommand(prog: &str, first: &str) -> bool {
    match prog {
        "az" | "gcloud" | "aws" | "gh" => true,
        "git" => matches!(first, "worktree" | "stash" | "remote" | "submodule" | "notes" | "reflog" | "bisect" | "lfs"),
        "docker" => matches!(
            first,
            "compose"
                | "buildx"
                | "container"
                | "image"
                | "volume"
                | "network"
                | "swarm"
                | "stack"
                | "service"
                | "secret"
                | "config"
                | "system"
                | "context"
        ),
        "kubectl" => matches!(first, "rollout" | "config" | "auth" | "cluster-info" | "certificate" | "plugin"),
        "helm" => matches!(first, "repo" | "plugin" | "registry" | "dependency"),
        "npm" | "pnpm" | "yarn" | "bun" => {
            matches!(first, "run" | "config" | "cache" | "dist-tag" | "access" | "owner")
        }
        "dotnet" => matches!(first, "nuget" | "ef" | "tool" | "workload" | "user-secrets" | "sln" | "package"),
        "terraform" | "tofu" => matches!(first, "state" | "workspace" | "providers" | "force-unlock"),
        _ => false,
    }
}

/// Commands that are usually pipeline formatting/glue around a real action;
/// skipped when a script also runs a substantive command.
fn is_pipeline_noise(prog: &str, prefix: &str) -> bool {
    if matches!(prefix.to_ascii_lowercase().as_str(), "git status" | "git diff" | "git log") {
        return true;
    }
    matches!(
        prog,
        "select-object"
            | "where-object"
            | "foreach-object"
            | "format-table"
            | "format-list"
            | "out-string"
            | "out-null"
            | "convertto-json"
            | "convertfrom-json"
            | "join-path"
            | "split-path"
            | "test-path"
            | "get-date"
            | "write-host"
            | "write-output"
            | "measure-object"
            | "sort-object"
            | "group-object"
            | "tee-object"
            | "set-content"
            | "add-content"
            | "get-content"
            | "remove-item"
            | "new-item"
            | "echo"
            | "printf"
            | "head"
            | "tail"
            | "grep"
            | "rg"
            | "sed"
            | "awk"
            | "cut"
            | "tr"
            | "tee"
            | "sort"
            | "uniq"
            | "wc"
            | "cat"
            | "xargs"
            | "base64"
            | "sleep"
            | "cd"
            | "pwd"
            | "true"
            | "false"
            | "test"
            | "export"
            | "local"
            | "set"
            | "unset"
    )
}

/// Hostname from an `http(s)://...` URL, for `WebFetch(domain:...)`.
fn url_host(url: &str) -> Option<&str> {
    let rest = url.trim().strip_prefix("https://").or_else(|| url.trim().strip_prefix("http://"))?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.rsplit('@').next()?.split(':').next()?;
    (!host.is_empty() && host.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))).then_some(host)
}

/// A sentence for why the CLI asked about this request, or empty if it
/// didn't say. `request` is the control request's `request` object.
pub fn explain(request: &Value) -> String {
    let kind = request["decision_reason_type"].as_str().unwrap_or("");
    let source = request["decision_reason_rule_source"].as_str().unwrap_or("");
    match kind {
        "" => String::new(),
        "rule" if source.is_empty() => "An ask rule matches this.".into(),
        "rule" => format!("An ask rule in {} matches this.", place(source)),
        "mode" => "The permission mode asks for this.".into(),
        "classifier" => "Auto mode's safety check flagged this.".into(),
        "hook" => "A hook asked.".into(),
        "workingDir" => "It reaches outside the project's folders.".into(),
        "safetyCheck" => "Claude Code's built-in safety check asks for this (a protected path or command).".into(),
        "subcommandResults" => "One part of this command needs approval.".into(),
        "sandboxOverride" => "It needs to leave the sandbox.".into(),
        other => format!("Claude Code asked ({other})."),
    }
}

/// Where a rule lives, as the CLI names its settings sources.
fn place(source: &str) -> String {
    match source {
        "userSettings" => "your user settings (~/.claude/settings.json)".into(),
        "projectSettings" => "this project's .claude/settings.json".into(),
        "localSettings" => "this project's .claude/settings.local.json".into(),
        // Kynex passes the project's rules and the provider's variables with `--settings`.
        "flagSettings" => "Kynex's rules for this project (Claude settings)".into(),
        "policySettings" => "your organisation's managed settings".into(),
        "cliArg" => "a command-line rule".into(),
        "command" => "a slash command".into(),
        "session" => "this session".into(),
        other => other.into(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn says_which_file_an_ask_rule_is_in() {
        let r = json!({ "decision_reason_type": "rule", "decision_reason_rule_source": "projectSettings" });
        assert_eq!(explain(&r), "An ask rule in this project's .claude/settings.json matches this.");
        let r = json!({ "decision_reason_type": "rule", "decision_reason_rule_source": "flagSettings" });
        assert!(explain(&r).contains("Kynex's rules"));
        let r = json!({ "decision_reason_type": "rule" });
        assert_eq!(explain(&r), "An ask rule matches this.");
    }

    #[test]
    fn explains_the_other_reasons_and_survives_unknown_ones() {
        assert!(explain(&json!({ "decision_reason_type": "classifier" })).contains("Auto mode"));
        assert!(explain(&json!({ "decision_reason_type": "workingDir" })).contains("outside"));
        assert_eq!(explain(&json!({ "decision_reason_type": "somethingNew" })), "Claude Code asked (somethingNew).");
        // An older CLI says nothing; so does the prompt.
        assert_eq!(explain(&json!({ "tool_name": "Bash" })), "");
        assert_eq!(explain(&Value::Null), "");
    }

    #[test]
    fn reads_an_auto_mode_refusal() {
        let denied = "Permission for this action was denied by the Claude Code auto mode classifier. Reason: \
            [Modify Shared Resources]. If you have other tasks that don't depend on this action, continue.";
        assert_eq!(auto_denied(denied).as_deref(), Some("Modify Shared Resources"));
        let plain = "Permission for this action was denied by the Claude Code auto mode classifier. Reason: \
            Runs code in the page. Try something else.";
        assert_eq!(auto_denied(plain).as_deref(), Some("Runs code in the page"));
        let bare = "Permission for this action was denied by the Claude Code auto mode classifier.";
        assert_eq!(auto_denied(bare).as_deref(), Some(""));
        assert_eq!(auto_denied("Permission to use Bash has been denied."), None);
        assert_eq!(auto_denied("Error: element not found"), None);
    }

    #[test]
    fn offers_rules_that_fit_the_call() {
        let click = "mcp__playwright-edge__browser_click";
        assert_eq!(allow_rules(click, &json!({})), [click, "mcp__playwright-edge"]);
        assert_eq!(allow_rules("PowerShell", &json!({ "command": " git push " })), ["PowerShell(git push *)"]);
        assert_eq!(
            allow_rules(
                "PowerShell",
                &json!({ "command": "git push --force-with-lease origin feat/174 2>&1 | Select-Object -Last 2; git status -sb | Select-Object -First 1" })
            ),
            ["PowerShell(git push *)"]
        );
        assert_eq!(
            allow_rules("PowerShell", &json!({ "command": "git worktree remove ../old" })),
            ["PowerShell(git worktree remove *)"]
        );
        assert_eq!(
            allow_rules("WebFetch", &json!({ "url": "https://docs.rs/gpui/latest" })),
            ["WebFetch(domain:docs.rs)"]
        );
        assert!(allow_rules("Bash", &json!({})).is_empty());
        assert!(allow_rules("Write", &json!({ "file_path": "x" })).is_empty());
    }

    #[test]
    fn extracts_prefix_rules_from_long_and_compound_shell_commands() {
        let az_update = r#"az containerapp update -n ca-trsb-omtqe-dev-cac-01 -g rg-trsb-ottov2-dev-cac-01 --subscription fd362dd8-ca96-4d7f-abdb-65e0f5ecb2f1 --min-replicas 1 --revision-suffix b6896m1 --query "{latest:properties.latestRevisionName,profile:properties.workloadProfileName,min:properties.template.scale.minReplicas,image:properties.template.containers[0].image}" -o json 2>&1 | Select-Object -Last 8; "requested at $(Get-Date -Format T) (local)""#;
        assert_eq!(
            allow_rules("PowerShell", &json!({ "command": az_update })),
            ["PowerShell(az containerapp update *)"]
        );

        let ps_script = r#"$base = "https://dev.azure.com/org/proj/_apis/git/repositories/repo/pullRequests/570/threads"; $map = @{9094='fixed'}; $tmp = Join-Path $env:TEMP "pr570"; foreach ($id in ($map.Keys | Sort-Object)) { $f = Join-Path $tmp "status_$id.json"; @{status=$map[$id]} | ConvertTo-Json | Set-Content -Encoding utf8 $f; $r = az rest --method patch --uri "$base/$($id)?api-version=7.1" --body "@$f"; "$id -> $r"; Remove-Item $f }; az repos pr set-vote --id 570 --vote approve --org https://dev.azure.com/org"#;
        assert_eq!(
            allow_rules("PowerShell", &json!({ "command": ps_script })),
            ["PowerShell(az rest *)", "PowerShell(az repos pr set-vote *)"]
        );

        let bash_multiline = "KC=http://localhost:7291; R=$KC/admin\ncurl -s -X POST $R/clients\necho done";
        assert_eq!(allow_rules("Bash", &json!({ "command": bash_multiline })), ["Bash(curl *)"]);

        // Standalone utility falls back when nothing else ran.
        assert_eq!(
            allow_rules("PowerShell", &json!({ "command": "Remove-Item -Recurse C:\\temp\\out" })),
            ["PowerShell(Remove-Item *)"]
        );

        // Assignment-only / comments produce no rule, even with spaces inside quotes.
        assert!(allow_rules("PowerShell", &json!({ "command": "# comment\n$x = \"hello; world\"" })).is_empty());
        assert!(allow_rules("Bash", &json!({ "command": "MSG=\"hello foo bar\"" })).is_empty());

        // Bash command substitution on an assignment RHS unwraps to the real command (not its 2nd word).
        let bash_sub = r#"for pair in "stg 111" "prd 222"; do set -- $pair; app=ca-$1; id=$(az resource list --subscription $2 --name "$app" --query "[0].id" -o tsv); echo "== $app"; az rest --method get --url "https://management.azure.com${id}" -o json; done"#;
        assert_eq!(
            allow_rules("Bash", &json!({ "command": bash_sub })),
            ["Bash(az resource list *)", "Bash(az rest *)"]
        );

        // Quoted env prefix before a command still extracts the command.
        assert_eq!(
            allow_rules("Bash", &json!({ "command": "HEADER=\"X-Test: one two\" curl -s https://example.com" })),
            ["Bash(curl *)"]
        );

        // PowerShell subexpression on an assignment RHS unwraps to the real command.
        assert_eq!(
            allow_rules("PowerShell", &json!({ "command": "$r = (az containerapp show -n app -g rg)" })),
            ["PowerShell(az containerapp show *)"]
        );
    }
}
