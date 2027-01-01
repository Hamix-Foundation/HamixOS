pub const PASSWORD_LEAST: usize = 8;
pub const PASSWORD_MOST: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasswordError {
    TooShort,
    TooLong,
    NotTypable,
}

pub fn check_password(password: &str) -> Result<(), PasswordError> {
    if !password.bytes().all(|byte| (b' '..=b'~').contains(&byte)) {
        return Err(PasswordError::NotTypable);
    }
    match password.len() {
        ..PASSWORD_LEAST => Err(PasswordError::TooShort),
        PASSWORD_LEAST..=PASSWORD_MOST => Ok(()),
        _ => Err(PasswordError::TooLong),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_disk_password_can_be_typed_before_the_system_starts() {
        assert_eq!(check_password("correct horse, 42"), Ok(()));
        assert_eq!(check_password("7 chars"), Err(PasswordError::TooShort));
        assert_eq!(check_password("пароль на диск"), Err(PasswordError::NotTypable));
        assert_eq!(check_password("tab\tinside"), Err(PasswordError::NotTypable));
        assert_eq!(check_password(&"a".repeat(PASSWORD_MOST)), Ok(()));
        assert_eq!(
            check_password(&"a".repeat(PASSWORD_MOST + 1)),
            Err(PasswordError::TooLong)
        );
    }
}
