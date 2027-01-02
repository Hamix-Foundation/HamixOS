use hxproto::pledge::{Promises, Rule};
use hxproto::rule;
use hxproto::vfs::{Error, Service, msg};
use hxproto::{Caller, Dispatch, Protocol, Reader, Response, Status};

use crate::service::Vfs;

const RULES: &[Rule] = &[
    rule!(Promises::ALL; close, duplicate, claim),
    rule!(Promises::ANY_PATH; stat_at, status_at, status_link, access, access_link, read_link),
    rule!(Promises::READ_PATH; fs_stat, mount_options, mounted),
    rule!(Promises::CREATE_PATH; make_dir, remove, rename, rename_new, link, link_resolved, symlink),
    rule!(Promises::SPECIAL_PATH; make_fifo),
    rule!(Promises::FILE_ATTRIBUTES; change_mode, set_times, set_times_at, set_times_link),
    rule!(Promises::CHANGE_OWNER; change_owner, change_owner_link),
    rule!(Promises::FILE_LOCK; lock, await_lock, lock_obstacle),
    rule!(
        Promises::LOCAL_SOCKETS;
        socket, socket_of_kind, bind_socket, connect_socket, listen, accept, send_message_to
    ),
    rule!(Promises::SEND_FILES; send_right),
    rule!(Promises::RECEIVE_FILES; take_right),
    rule!(Promises::TERMINAL; terminal_set, terminal_attach, terminal_set_group, terminal_resize),
    rule!(Promises::UNVEIL; unveil, seal_view),
    rule!(Promises::WRITE_PATH; sync_all),
    rule!(Promises::NONE; change_root, attach, attach_as),
];

pub struct Gate(pub Service<Vfs>);

impl Dispatch for Gate {
    const PROTOCOL: &'static Protocol = <Service<Vfs> as Dispatch>::PROTOCOL;

    fn dispatch(&mut self, caller: &Caller, ordinal: usize, request: Reader<'_>) -> Response {
        let promises = self.0.0.promises_of(caller.badge);
        match promises.permit(RULES, ordinal, Promises::STDIO) {
            true => self.0.dispatch(caller, ordinal, request),
            false => Response::reject(Error::NotPermitted.status(), request),
        }
    }
}
