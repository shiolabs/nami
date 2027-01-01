//! A nami file without its secrets: what `nami report` sends, and what an agent is given to read.

/// A `!secret` value, or a password's (its hash too: `password:`), in a line or as a block
/// after it: `<secret>` instead.
pub fn without_secrets(text: &str) -> String {
    if crate::lang::is(text) {
        return without_secrets_in_language(text);
    }
    let mut out = Vec::new();
    let mut block: Option<usize> = None;
    for line in text.lines() {
        let indent = line.len() - line.trim_start().len();
        if let Some(i) = block {
            if line.trim().is_empty() || indent > i {
                continue;
            }
            block = None;
        }
        let at = line.find("!secret").or_else(|| password_value_at(line));
        match at {
            Some(at) => {
                let rest = line[at..].strip_prefix("!secret").unwrap_or(&line[at..]).trim();
                if rest.is_empty() || rest.starts_with('|') || rest.starts_with('>') {
                    block = Some(indent);
                }
                out.push(format!("{}<secret>", &line[..at]));
            }
            None => out.push(line.to_string()),
        }
    }
    out.join("\n")
}

/// The same in nami's language: `secret "..."` and any `password "..."`. By the line, not read
/// as the language: a file with a mistake in it is what reports are about, and hides its own too.
fn without_secrets_in_language(text: &str) -> String {
    let mut out = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        if inside {
            inside = !line.trim_start().starts_with('`');
            continue;
        }
        let Some(at) = secret_at(line) else {
            out.push(line.to_string());
            continue;
        };
        let rest = &line[at..];
        inside = rest.matches('`').count() == 1;
        out.push(format!("{}<secret>", &line[..at]));
    }
    out.join("\n")
}

/// Where a line's secret starts: at the word `secret`, or after a name ending in password, with
/// text (or the start of one) after it. In doubt it's a secret: a name `secret` too.
fn secret_at(line: &str) -> Option<usize> {
    let mut words = Vec::new();
    let mut start = None;
    for (i, c) in line.char_indices().chain([(line.len(), ' ')]) {
        match (c.is_whitespace() || c == '"' || c == '`', start) {
            (true, Some(s)) => {
                words.push((s, i));
                start = None;
            }
            (false, None) => start = Some(i),
            _ => {}
        }
    }
    words.into_iter().find_map(|(s, e)| {
        let after = &line[e..];
        let value = e + (after.len() - after.trim_start().len());
        match &line[s..e] {
            _ if after.trim().is_empty() || after.trim_start().starts_with('{') => None,
            "secret" if after.trim_start().starts_with(['"', '`']) => Some(s),
            w if w.to_ascii_lowercase().ends_with("password") => Some(value),
            _ => None,
        }
    })
}

/// Where the value starts in a line `password: ...` (any key ending in password, in a list
/// too); None for other lines.
fn password_value_at(line: &str) -> Option<usize> {
    let (key, _) = line.split_once(':')?;
    let key = key.trim().trim_start_matches("- ").trim().trim_matches(['"', '\'']);
    if !key.to_ascii_lowercase().ends_with("password") || key.contains(' ') {
        return None;
    }
    let colon = line.find(':')? + 1;
    Some(colon + (line.len() - colon - line[colon..].trim_start().len()).min(1))
}
