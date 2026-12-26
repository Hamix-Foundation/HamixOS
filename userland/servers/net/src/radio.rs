use hxnic::wireless::{Condition, Known, Seen};
use hxproto::Bytes;
use hxproto::net::{
    FAILURE_NEEDS_PASSPHRASE, FAILURE_NO_ANSWER, FAILURE_NONE, FAILURE_NOT_FOUND, FAILURE_REFUSED, FAILURE_UNSUPPORTED,
    FAILURE_WRONG_PASSPHRASE, KnownNetwork, RADIO_CONNECTED, RADIO_IDLE, RADIO_JOINING, RADIO_SCANNING, RadioState,
    SECURITY_OPEN, SECURITY_UNSUPPORTED, SECURITY_WPA2, SECURITY_WPA3, Station,
};
use hxwlan::rsn::Security;
use hxwlan::{Failure, State};

pub fn station_of(seen: &Seen) -> Station {
    Station {
        ssid: Bytes::from_slice(&seen.name).unwrap_or_default(),
        quality: seen.quality,
        security: match seen.security {
            Security::Open => SECURITY_OPEN,
            Security::Wpa2 => SECURITY_WPA2,
            Security::Wpa3 => SECURITY_WPA3,
            Security::Unsupported => SECURITY_UNSUPPORTED,
        },
        channel: seen.channel,
        connected: seen.is_current,
    }
}

pub fn state_of(condition: &Condition) -> RadioState {
    RadioState {
        state: match condition.state {
            State::Idle => RADIO_IDLE,
            State::Scanning if condition.name.is_empty() => RADIO_SCANNING,
            State::Connected => RADIO_CONNECTED,
            _ => RADIO_JOINING,
        },
        failure: match condition.failure {
            None => FAILURE_NONE,
            Some(Failure::NotFound) => FAILURE_NOT_FOUND,
            Some(Failure::NeedsPassphrase) => FAILURE_NEEDS_PASSPHRASE,
            Some(Failure::Unsupported) => FAILURE_UNSUPPORTED,
            Some(Failure::Refused(_)) => FAILURE_REFUSED,
            Some(Failure::NoAnswer) => FAILURE_NO_ANSWER,
            Some(Failure::WrongPassphrase) => FAILURE_WRONG_PASSPHRASE,
        },
        ssid: Bytes::from_slice(&condition.name).unwrap_or_default(),
    }
}

pub fn stored(known: &Known) -> KnownNetwork {
    KnownNetwork {
        ssid: Bytes::from_slice(&known.name).unwrap_or_default(),
        secured: known.master.is_some(),
        master: known
            .master
            .and_then(|master| Bytes::from_slice(&master))
            .unwrap_or_default(),
    }
}

pub fn restored(network: &KnownNetwork) -> Option<Known> {
    let master = match network.secured {
        true => Some(network.master.as_slice().try_into().ok()?),
        false => None,
    };
    let name = network.ssid.as_slice().to_vec();
    (!name.is_empty()).then_some(Known { name, master })
}
