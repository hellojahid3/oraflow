const HIDDEN: &str = "[hidden]";

/**
 * Clean known secrets, CONNECT statements, `IDENTIFIED BY` values
 * and `user/password@database` tokens are replaced.
 * Longer secrets go first, so a password that contains another one is fully removed.
 */
pub fn clean_line(line: &str, secrets: &[&str]) -> String {
    let start = line.trim_start().to_ascii_uppercase();
    if ["CONNECT ", "CONN ", "CONNECT\t", "CONN\t"].iter().any(|word| start.starts_with(word)) {
        return "[connect statement hidden]".to_string();
    }
    let mut out = line.to_string();
    let mut secrets: Vec<&str> = secrets.iter().copied().filter(|s| !s.is_empty()).collect();
    secrets.sort_by_key(|s| std::cmp::Reverse(s.len()));
    for secret in secrets {
        out = out.replace(secret, HIDDEN);
    }
    if let Some(at) = out.to_ascii_uppercase().find("IDENTIFIED BY") {
        out.truncate(at + "IDENTIFIED BY".len());
        out.push(' ');
        out.push_str(HIDDEN);
    }
    out.split(' ')
        .map(|word| {
            let logon = word.contains('/') && word.contains('@') && !word.contains("://");
            if logon { HIDDEN } else { word }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    /**
     * Known secrets, CONNECT lines, `IDENTIFIED BY` values and logon strings are all hidden.
     */
    #[test]
    fn removes_every_password_shape() {
        assert_eq!(clean_line("x s3cret y", &["s3cret"]), "x [hidden] y");
        assert_eq!(clean_line("a abcd b", &["abc", "abcd"]), "a [hidden] b");
        assert_eq!(clean_line("CONNECT sys/x@db", &[]), "[connect statement hidden]");
        assert_eq!(
            clean_line("CREATE USER A IDENTIFIED BY \"p q\" QUOTA 1M", &[]),
            "CREATE USER A IDENTIFIED BY [hidden]"
        );
        assert_eq!(clean_line("logon hr/pw@//h:1/x failed", &[]), "logon [hidden] failed");
        assert_eq!(clean_line("C:\\a/b ok", &[""]), "C:\\a/b ok");
    }
}
