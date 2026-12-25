#[macro_export]
macro_rules! protocol {
    (
        name $name:literal;
        version ($major:literal, $minor:literal);
        errors { $($err:ident = $code:literal),* $(,)? }
        messages { $($ordinal:literal $msg:ident($($param:ident: $ty:ty),* $(,)?) -> $ret:ty;)* }
    ) => {
        pub const PROTOCOL: $crate::Protocol = $crate::Protocol {
            name: $name,
            id: $crate::protocol_id($name),
            major: $major,
            minor: $minor,
            messages: &[$($crate::Message {
                ordinal: $ordinal,
                name: stringify!($msg),
                params: &[$($crate::Param {
                    name: stringify!($param),
                    shape: <$ty as $crate::Wire>::describe,
                }),*],
                reply: <$ret as $crate::Wire>::describe,
                structures: <(($($ty,)*), $ret) as $crate::Wire>::structures,
            }),*],
            errors: &[$(($code, stringify!($err))),*],
        };

        const _: () = {
            $(
                assert!($ordinal >= $crate::FIRST_ORDINAL, "ordinals below FIRST_ORDINAL are reserved");
                assert!($crate::fits::<($($ty,)*)>(), "request does not fit one message");
                assert!($crate::fits::<$ret>(), "reply does not fit one message");
            )*
            $(assert!($crate::valid_code($code), "error codes must be in 1..PROTOCOL_ERROR_BASE");)*
        };

        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Error {
            $($err,)*
            Protocol($crate::ProtoError),
        }

        impl From<$crate::ProtoError> for Error {
            fn from(e: $crate::ProtoError) -> Self {
                Self::Protocol(e)
            }
        }

        impl $crate::Status for Error {
            fn status(&self) -> usize {
                match *self {
                    $(Self::$err => $code,)*
                    Self::Protocol(e) => e.status(),
                }
            }

            fn from_code(code: usize) -> Option<Self> {
                match code {
                    $($code => Some(Self::$err),)*
                    _ => None,
                }
            }
        }

        pub mod msg {
            #![allow(non_camel_case_types)]
            use super::*;

            $(
                pub struct $msg;

                impl $crate::Request for $msg {
                    const ORDINAL: usize = $ordinal;
                    type Args = ($($ty,)*);
                    type Reply = $ret;
                    type Error = Error;
                }
            )*
        }

        pub trait Server {
            $(fn $msg(&mut self, caller: &$crate::Caller $(, $param: $ty)*) -> Result<$ret, Error>;)*
        }

        pub struct Service<S>(pub S);

        impl<S: Server> $crate::Dispatch for Service<S> {
            const PROTOCOL: &'static $crate::Protocol = &PROTOCOL;

            fn dispatch<'a>(
                &mut self,
                caller: &$crate::Caller,
                ordinal: usize,
                request: $crate::Reader<'a>,
            ) -> $crate::Response {
                match ordinal {
                    $($ordinal => $crate::respond(request, |($($param,)*): ($($ty,)*)| {
                        self.0.$msg(caller $(, $param)*)
                    }),)*
                    _ => $crate::Response::reject($crate::ProtoError::UnknownMessage.status(), request),
                }
            }
        }

        #[cfg(target_os = "hamixos")]
        pub struct Client($crate::transport::Channel);

        #[cfg(target_os = "hamixos")]
        impl Client {
            pub fn connect(endpoint: $crate::transport::Endpoint) -> Result<Self, Error> {
                Ok(Self($crate::transport::Channel::connect(endpoint, &PROTOCOL)?))
            }

            pub fn adopt(endpoint: $crate::transport::Endpoint) -> Self {
                Self($crate::transport::Channel::adopt(endpoint))
            }

            pub fn endpoint(&self) -> $crate::transport::Endpoint {
                self.0.endpoint()
            }

            pub fn channel(&self) -> &$crate::transport::Channel {
                &self.0
            }

            $(pub fn $msg(&self $(, $param: $ty)*) -> Result<$ret, Error> {
                self.0.call($ordinal, &($($param,)*))
            })*
        }
    };
}

#[macro_export]
macro_rules! structure {
    (
        $(#[$attr:meta])*
        $vis:vis struct $name:ident {
            $($field_vis:vis $field:ident: $ty:ty),* $(,)?
        }
    ) => {
        $(#[$attr])*
        $vis struct $name {
            $($field_vis $field: $ty,)*
        }

        impl $crate::Wire for $name {
            const MAX_WORDS: usize = 0 $(+ <$ty as $crate::Wire>::MAX_WORDS)*;
            const CAPS: usize = 0 $(+ <$ty as $crate::Wire>::CAPS)*;

            fn encode(&self, w: &mut $crate::Writer) {
                $($crate::Wire::encode(&self.$field, w);)*
            }

            fn decode(r: &mut $crate::Reader) -> ::core::result::Result<Self, $crate::ProtoError> {
                ::core::result::Result::Ok(Self {
                    $($field: <$ty as $crate::Wire>::decode(r)?,)*
                })
            }

            fn describe(out: &mut dyn ::core::fmt::Write) -> ::core::fmt::Result {
                out.write_str(stringify!($name))
            }

            fn structures(visit: &mut dyn FnMut(&'static $crate::Structure)) {
                static STRUCTURE: $crate::Structure = $crate::Structure {
                    name: stringify!($name),
                    fields: &[$($crate::Param {
                        name: stringify!($field),
                        shape: <$ty as $crate::Wire>::describe,
                    }),*],
                };
                $(<$ty as $crate::Wire>::structures(visit);)*
                visit(&STRUCTURE);
            }
        }
    };
}
