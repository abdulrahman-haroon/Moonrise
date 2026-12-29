const SECRET_PREFIXES: &[&str] = &["sk-", "ghp_", "gho_", "github_pat_", "xox", "AKIA", "eyJ"];

fn word(word: &str) -> String {
    if let Some((user, domain)) = word.split_once('@')
        && domain.contains('.')
    {
        let first: String = user.chars().take(1).collect();
        return format!("{first}•••@{domain}");
    }
    let digits = word.chars().filter(char::is_ascii_digit).count();
    let mixed = word.chars().count() >= 20
        && digits > 0
        && word.chars().any(char::is_alphabetic)
        && !word.contains(['/', '\\', '.']);
    if SECRET_PREFIXES.iter().any(|p| word.starts_with(p)) || digits >= 9 || mixed {
        "•••".to_owned()
    } else {
        word.to_owned()
    }
}

pub fn redact(text: &str) -> String {
    let mut after_keyword = false;
    text.split(' ')
        .map(|part| {
            let secret = after_keyword && !["is", "=", ":"].contains(&part);
            let lower = part.to_lowercase();
            after_keyword = ["password", "passcode", "pin", "token", "secret"]
                .iter()
                .any(|k| lower.trim_end_matches([':', '=']) == *k)
                || after_keyword && !secret;
            if secret {
                "•••".to_owned()
            } else {
                word(part)
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::redact;

    #[test]
    fn hides_secrets_and_keeps_ordinary_words() {
        assert_eq!(redact("mail sam@example.com"), "mail s•••@example.com");
        assert_eq!(redact("my password is hunter2 ok"), "my password is ••• ok");
        assert_eq!(redact("key sk-abc123"), "key •••");
        assert_eq!(redact("card 4111111111111111"), "card •••");
        assert_eq!(
            redact("open Q4-report.pdf in 2026"),
            "open Q4-report.pdf in 2026"
        );
    }
}
