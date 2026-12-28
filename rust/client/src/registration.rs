pub fn validate_registration(
    username: &str,
    password: &str,
    confirm: &str,
) -> Result<(), &'static str> {
    if username.is_empty() || password.is_empty() || confirm.is_empty() {
        return Err("用户名和密码不能为空");
    }
    if !chat_protocol::valid_username(username) {
        return Err("用户名须为 1 至 64 字节，首尾不能有空白，且不能含 @ 或控制字符");
    }
    if !chat_protocol::valid_password(password) {
        return Err("密码最多 72 个 UTF-8 字节，不能包含空字符");
    }
    if password != confirm {
        return Err("两次输入的密码不一致");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registration_preserves_spaces_and_checks_utf8_byte_limits() {
        let user = "甲".repeat(21) + "a";
        let pass = "密".repeat(24);
        assert!(validate_registration(&user, &pass, &pass).is_ok());
        assert!(validate_registration(&(user + "b"), &pass, &pass).is_err());
        let long = pass + "a";
        assert!(validate_registration("a", &long, &long).is_err());
        assert!(validate_registration("a", " b", " b").is_ok());
        assert!(validate_registration("a", " b", "b").is_err());
        for user in [" a", "a ", "a\n", "x@y", "a\u{202e}b"] {
            assert!(validate_registration(user, "b", "b").is_err());
        }
    }
}
