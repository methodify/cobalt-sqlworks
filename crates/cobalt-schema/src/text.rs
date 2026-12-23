//! Names and expressions, in the one form the model holds.

/// The parts of `[a].[b]]c].[d]`, without brackets.
pub fn name_parts(name: &str) -> Vec<String> {
    let (mut out, mut part, mut inside) = (Vec::new(), String::new(), false);
    let mut chars = name.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '[' if !inside => inside = true,
            ']' if inside && chars.peek() == Some(&']') => {
                chars.next();
                part.push(']');
            }
            ']' if inside => inside = false,
            '.' if !inside => out.push(std::mem::take(&mut part)),
            c => part.push(c),
        }
    }
    out.push(part);
    out
}

/// Line ends as `\n`: XML turns every `\r\n` into that, so a dacpac cannot say which it was.
pub(crate) fn lines(s: &str) -> String {
    s.replace("\r\n", "\n")
}

/// A module's text, without the blank space around it.
pub(crate) fn script(s: &str) -> String {
    lines(s).trim().to_string()
}

/// An expression without the parentheses around the whole of it. The server adds them when it
/// stores a check, a default, or a filter, and DacFx takes some of them off again.
pub fn expression(s: &str) -> String {
    let s = lines(s);
    let mut s = s.trim();
    while let Some(inner) = unwrapped(s) {
        s = inner.trim();
    }
    s.to_string()
}

/// `inner` of `(inner)`, when the first parenthesis closes at the very end.
fn unwrapped(s: &str) -> Option<&str> {
    let inner = s.strip_prefix('(')?.strip_suffix(')')?;
    let (mut depth, mut chars) = (0i32, inner.chars().peekable());
    while let Some(c) = chars.next() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth < 0 {
                    return None;
                }
            }
            // a doubled closing quote reads as an empty literal after the first, which is as good
            '\'' | '"' => while chars.next().is_some_and(|x| x != c) {},
            '[' => while chars.next().is_some_and(|x| x != ']') {},
            '-' if chars.peek() == Some(&'-') => while chars.next().is_some_and(|x| x != '\n') {},
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut before = ' ';
                for x in chars.by_ref() {
                    if before == '*' && x == '/' {
                        break;
                    }
                    before = x;
                }
            }
            _ => {}
        }
    }
    (depth == 0).then_some(inner)
}

/// The text of `'it''s'` or `N'it''s'`; anything else as it is.
pub(crate) fn literal(s: &str) -> String {
    let t = s.trim();
    match t.strip_prefix('N').unwrap_or(t).strip_prefix('\'').and_then(|t| t.strip_suffix('\'')) {
        Some(inner) => lines(&inner.replace("''", "'")),
        None => lines(t),
    }
}

/// `ViewAnyDefinition` as `VIEW ANY DEFINITION`.
pub(crate) fn spaced(s: &str) -> String {
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && c.is_uppercase() {
            out.push(' ');
        }
        out.extend(c.to_uppercase());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(name_parts("[dbo].[a.b]].c].[x]"), ["dbo", "a.b].c", "x"]);
        assert_eq!(name_parts("[Grant.Connect.Database].[u]"), ["Grant.Connect.Database", "u"]);
        assert_eq!(name_parts("plain"), ["plain"]);
    }

    #[test]
    fn expressions() {
        assert_eq!(expression("((0))"), "0");
        assert_eq!(expression("([a]>(0) AND [b]<(5))"), "[a]>(0) AND [b]<(5)");
        assert_eq!(expression("([a]) OR ([b])"), "([a]) OR ([b])");
        assert_eq!(expression("(')(')"), "')('");
        assert_eq!(expression("([a)b])"), "[a)b]");
        assert_eq!(expression("(1 /* ) */)"), "1 /* ) */");
        assert_eq!(expression("()"), "");
    }

    #[test]
    fn literals_and_permissions() {
        assert_eq!(literal("N'it''s'"), "it's");
        assert_eq!(literal("'a\r\nb'"), "a\nb");
        assert_eq!(literal("42"), "42");
        assert_eq!(spaced("ViewAnyDefinition"), "VIEW ANY DEFINITION");
    }
}
