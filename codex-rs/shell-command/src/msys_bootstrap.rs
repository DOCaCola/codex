//! Removes the MSYS2 bootstrap that Windows sessions put in front of Bash scripts.
//!
//! Models running under MSYS2 start scripts with an export of MSYSTEM and
//! CHERE_INVOKING, or launch Bash through a PowerShell call operator. Command
//! summaries describe the script behind that bootstrap so friendly names still
//! apply and the shell path stays out of the display.

use tree_sitter::Node;

use crate::bash::extract_bash_command;
use crate::bash::is_literal_word_or_number;
use crate::bash::try_parse_shell;
use crate::powershell::extract_powershell_command;
use crate::shell_detect::ShellType;
use crate::shell_detect::detect_shell_type;

const BOOTSTRAP_VARIABLES: &[&str] = &["MSYSTEM", "CHERE_INVOKING"];

/// Returns the Bash invocation behind the MSYS2 bootstrap in `command`, or
/// `None` when the command has no bootstrap.
pub(crate) fn unwrap_msys_invocation(command: &[String]) -> Option<Vec<String>> {
    if let Some((shell, script)) = extract_bash_command(command) {
        let inner = strip_msys_export(script);
        return (inner.len() != script.len())
            .then(|| vec![shell.to_owned(), command[1].clone(), inner.to_owned()]);
    }

    let (shell, arguments) = command.split_first()?;
    let mut normalized = Vec::with_capacity(command.len());
    normalized.push(executable_name(shell).to_owned());
    normalized.extend_from_slice(arguments);
    let (_, script) = extract_powershell_command(&normalized)?;
    let (bash, flag, inner) = powershell_bash_call(script)?;
    Some(vec![bash, flag, strip_msys_export(&inner).to_owned()])
}

/// Removes a leading literal `export` that sets MSYSTEM or CHERE_INVOKING.
pub(crate) fn strip_msys_export(script: &str) -> &str {
    msys_export_end(script).map_or(script, |end| &script[end..])
}

fn msys_export_end(script: &str) -> Option<usize> {
    let tree = try_parse_shell(script)?;
    let declaration = tree.root_node().named_child(0)?;
    if declaration.kind() != "declaration_command"
        || declaration.has_error()
        || declaration.child(0)?.kind() != "export"
    {
        return None;
    }

    let mut cursor = declaration.walk();
    let mut sets_bootstrap = false;
    for assignment in declaration.named_children(&mut cursor) {
        if assignment.kind() != "variable_assignment" {
            return None;
        }
        let name = assignment
            .child_by_field_name("name")?
            .utf8_text(script.as_bytes())
            .ok()?;
        if !is_literal_value(assignment.child_by_field_name("value")?, script) {
            return None;
        }
        sets_bootstrap |= BOOTSTRAP_VARIABLES.contains(&name);
    }
    if !sets_bootstrap {
        return None;
    }

    let after = script[declaration.end_byte()..].trim_start_matches([' ', '\t']);
    let rest = after
        .strip_prefix(';')
        .or_else(|| after.strip_prefix('\n'))
        .or_else(|| after.strip_prefix("\r\n"))?
        .trim_start();
    (!rest.is_empty()).then(|| script.len() - rest.len())
}

fn is_literal_value(value: Node<'_>, script: &str) -> bool {
    match value.kind() {
        "word" | "number" => is_literal_word_or_number(value, script),
        "raw_string" => true,
        "string" => {
            let mut cursor = value.walk();
            value
                .named_children(&mut cursor)
                .all(|part| part.kind() == "string_content")
        }
        _ => false,
    }
}

/// Parses `$env:NAME='value'` lines followed by a Bash call, either
/// `& 'bash.exe' -lc '<script>'` or `@'<script>'@ | & 'bash.exe' -s`.
fn powershell_bash_call(script: &str) -> Option<(String, String, String)> {
    let mut rest = script.trim_start();
    while let Some(after) = skip_env_assignment(rest) {
        rest = after;
    }

    if let Some(here_string) = rest.strip_prefix("@'") {
        let body_start = here_string
            .strip_prefix("\r\n")
            .or_else(|| here_string.strip_prefix('\n'))?;
        let body_end = body_start.find("\n'@")?;
        let body = body_start[..body_end].trim_end_matches('\r');
        let pipe = body_start[body_end + 3..].trim_start_matches([' ', '\t']);
        let words = powershell_words(pipe.strip_prefix('|')?)?;
        let [call, shell, flag] = words.as_slice() else {
            return None;
        };
        return (call == "&" && flag == "-s")
            .then(|| bash_name(shell))
            .flatten()
            .map(|bash| (bash, "-c".to_owned(), body.to_owned()));
    }

    let words = powershell_words(rest)?;
    let [call, shell, flag, inner] = words.as_slice() else {
        return None;
    };
    (call == "&" && matches!(flag.as_str(), "-lc" | "-c"))
        .then(|| bash_name(shell))
        .flatten()
        .map(|bash| (bash, flag.clone(), inner.clone()))
}

fn skip_env_assignment(statement: &str) -> Option<&str> {
    let assignment = statement.strip_prefix("$env:")?;
    let name_end = assignment
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|&end| end > 0)?;
    let value = assignment[name_end..]
        .trim_start_matches([' ', '\t'])
        .strip_prefix('=')?
        .trim_start_matches([' ', '\t']);
    let (_, after) = powershell_word(value)?;
    let after = after.trim_start_matches([' ', '\t']);
    let next = after
        .strip_prefix(';')
        .or_else(|| after.strip_prefix('\n'))
        .or_else(|| after.strip_prefix("\r\n"))?;
    Some(next.trim_start())
}

/// Splits a single PowerShell command line made only of literal words.
fn powershell_words(line: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut rest = line.trim();
    while !rest.is_empty() {
        let (word, after) = powershell_word(rest)?;
        if !(after.is_empty() || after.starts_with([' ', '\t'])) {
            return None;
        }
        words.push(word);
        rest = after.trim_start_matches([' ', '\t']);
    }
    Some(words)
}

fn powershell_word(source: &str) -> Option<(String, &str)> {
    if let Some(quoted) = source.strip_prefix('\'') {
        let mut word = String::new();
        let mut remaining = quoted;
        loop {
            let end = remaining.find('\'')?;
            word.push_str(&remaining[..end]);
            remaining = &remaining[end + 1..];
            match remaining.strip_prefix('\'') {
                Some(escaped) => {
                    word.push('\'');
                    remaining = escaped;
                }
                None => return Some((word, remaining)),
            }
        }
    }
    if let Some(quoted) = source.strip_prefix('"') {
        let end = quoted.find('"')?;
        let word = &quoted[..end];
        return (!word.contains(['$', '`'])).then(|| (word.to_owned(), &quoted[end + 1..]));
    }
    let end = source
        .find(|c: char| c.is_whitespace() || "'\";|$`(){}@,".contains(c))
        .unwrap_or(source.len());
    (end > 0).then(|| (source[..end].to_owned(), &source[end..]))
}

fn bash_name(shell: &str) -> Option<String> {
    let name = executable_name(shell);
    matches!(
        detect_shell_type(name),
        Some(ShellType::Bash | ShellType::Sh | ShellType::Zsh)
    )
    .then(|| name.to_owned())
}

fn executable_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

#[cfg(test)]
#[path = "msys_bootstrap_tests.rs"]
mod tests;
