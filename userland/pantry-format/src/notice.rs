use alloc::borrow::ToOwned;
use alloc::format;
use alloc::string::String;

use crate::signature::{PublicKey, Signature};
use crate::{IndexError, valid_name};

const MAGIC: &str = "pantry-key 1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeError {
    Malformed(IndexError),
    BadSignature,
    AnotherRepository,
    Older { known: u64, offered: u64 },
    Conflict(u64),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyNotice {
    pub repository: String,
    pub generation: u64,
    pub key: PublicKey,
}

fn value<'a>(line: Option<&'a str>, name: &str) -> Result<&'a str, IndexError> {
    line.and_then(|line| line.strip_prefix(name))
        .and_then(|rest| rest.strip_prefix(' '))
        .ok_or(IndexError::Header)
}

impl KeyNotice {
    pub fn parse(text: &str) -> Result<Self, IndexError> {
        let mut parts = text.splitn(4, '\n');
        if parts.next() != Some(MAGIC) {
            return Err(IndexError::Magic);
        }
        let repository = value(parts.next(), "repository")?;
        if !valid_name(repository) {
            return Err(IndexError::Header);
        }
        let generation = value(parts.next(), "generation")?
            .parse()
            .map_err(|_| IndexError::Header)?;
        Ok(Self {
            repository: repository.to_owned(),
            generation,
            key: PublicKey::parse(parts.next().ok_or(IndexError::Key)?)?,
        })
    }

    pub fn render(&self) -> String {
        format!(
            "{MAGIC}\nrepository {}\ngeneration {}\n{}",
            self.repository,
            self.generation,
            self.key.render()
        )
    }

    pub fn verified(
        repository: &str,
        text: &str,
        signature: &Signature,
        root: &PublicKey,
    ) -> Result<Self, NoticeError> {
        if signature.key != repository || !signature.verifies(root, text.as_bytes()) {
            return Err(NoticeError::BadSignature);
        }
        let notice = Self::parse(text).map_err(NoticeError::Malformed)?;
        match notice.repository == repository {
            true => Ok(notice),
            false => Err(NoticeError::AnotherRepository),
        }
    }

    pub fn replaces(&self, known: Option<&Self>) -> Result<bool, NoticeError> {
        let Some(known) = known else {
            return Ok(true);
        };
        match self.generation.cmp(&known.generation) {
            core::cmp::Ordering::Greater => Ok(true),
            core::cmp::Ordering::Equal if self.key == known.key => Ok(false),
            core::cmp::Ordering::Equal => Err(NoticeError::Conflict(self.generation)),
            core::cmp::Ordering::Less => Err(NoticeError::Older {
                known: known.generation,
                offered: self.generation,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SecretKey;

    fn notice(generation: u64, seed: u8) -> KeyNotice {
        KeyNotice {
            repository: "main".to_owned(),
            generation,
            key: SecretKey::new(&[seed; 32]).public(),
        }
    }

    fn signed(text: &str, name: &str, root: &SecretKey) -> Signature {
        let files = Signature::create(name, root, text.as_bytes()).render();
        Signature::parse(&files.classic, Some(&files.lasting)).unwrap()
    }

    #[test]
    fn only_the_root_key_names_a_signing_key() {
        let (root, thief) = (SecretKey::new(&[1; 32]), SecretKey::new(&[2; 32]));
        let text = notice(2, 3).render();
        let check = |name: &str, text: &str, signature| KeyNotice::verified(name, text, signature, &root.public());
        let genuine = signed(&text, "main", &root);
        assert_eq!(check("main", &text, &genuine), Ok(notice(2, 3)));
        let forged = signed(&text, "main", &thief);
        assert_eq!(check("main", &text, &forged), Err(NoticeError::BadSignature));
        let changed = text.replace("generation 2", "generation 9");
        assert_eq!(check("main", &changed, &genuine), Err(NoticeError::BadSignature));
        let foreign = signed(&text, "extra", &root);
        assert_eq!(check("extra", &text, &foreign), Err(NoticeError::AnotherRepository));
    }

    #[test]
    fn a_revoked_key_does_not_come_back() {
        let known = notice(2, 3);
        assert_eq!(notice(1, 1).replaces(None), Ok(true));
        assert_eq!(notice(3, 4).replaces(Some(&known)), Ok(true));
        assert_eq!(notice(2, 3).replaces(Some(&known)), Ok(false));
        assert_eq!(notice(2, 4).replaces(Some(&known)), Err(NoticeError::Conflict(2)));
        let older = NoticeError::Older { known: 2, offered: 1 };
        assert_eq!(notice(1, 1).replaces(Some(&known)), Err(older));
    }

    #[test]
    fn a_notice_is_read_back_and_damage_is_refused() {
        let text = notice(7, 1).render();
        assert_eq!(KeyNotice::parse(&text), Ok(notice(7, 1)));
        for (from, to) in [
            ("pantry-key 1", "pantry-key 2"),
            ("repository main", "repository ../x"),
            ("generation 7", "generation -7"),
            ("ed25519", "rsa"),
        ] {
            assert!(KeyNotice::parse(&text.replacen(from, to, 1)).is_err(), "{to}");
        }
        assert!(KeyNotice::parse("pantry-key 1\nrepository main\ngeneration 1").is_err());
    }
}
