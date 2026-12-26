//! Who may have the Helper run a Process Action: root, or a member of the
//! admin group. Acting on a Protected Process needs admin rights, and any
//! local user can run the signed ChiBeChi app.

use std::ffi::{CStr, c_char, c_int};

/// A directory UUID, as `membership.h` gives one (`uuid_t`).
type Uuid = [u8; 16];

/// The group whose members are the Mac's admins.
const ADMIN_GROUP: &CStr = c"admin";

unsafe extern "C" {
    // From `membership.h` in libSystem: membership as macOS's directory
    // service sees it, nested groups included.
    fn mbr_uid_to_uuid(uid: libc::uid_t, uu: *mut u8) -> c_int;
    fn mbr_group_name_to_uuid(name: *const c_char, uu: *mut u8) -> c_int;
    fn mbr_check_membership(user: *const u8, group: *const u8, ismember: *mut c_int) -> c_int;
}

/// Whether the user `uid` is root or an admin of this Mac. When macOS cannot
/// say, the answer is no.
pub(crate) fn is_admin(uid: libc::uid_t) -> bool {
    if uid == 0 {
        return true;
    }
    let mut user: Uuid = [0; 16];
    let mut group: Uuid = [0; 16];
    let mut member: c_int = 0;
    // SAFETY: each UUID is 16 writable bytes, the group name is a C string,
    // and `member` is a valid int to fill in.
    unsafe {
        mbr_uid_to_uuid(uid, user.as_mut_ptr()) == 0
            && mbr_group_name_to_uuid(ADMIN_GROUP.as_ptr(), group.as_mut_ptr()) == 0
            && mbr_check_membership(user.as_ptr(), group.as_ptr(), &mut member) == 0
            && member != 0
    }
}
