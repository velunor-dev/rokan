//! TCP errors carry the reporting router immediately after sock_extended_err.
use super::{Answer, IpAddr, RawFd, RouteFault, set, verdict};
use libc::*;

fn option(v6: bool) -> (i32, i32) {
    if v6 { (IPPROTO_IPV6, IPV6_RECVERR) } else { (IPPROTO_IP, IP_RECVERR) }
}

pub fn enable(fd: RawFd, v6: bool) -> Result<(), RouteFault> {
    let (level, name) = option(v6);
    set(fd, level, name, 1)
}

pub fn offender(fd: RawFd, v6: bool) -> Option<(IpAddr, Answer)> {
    let mut control = [0usize; 32];
    unsafe {
        let mut msg: msghdr = std::mem::zeroed();
        msg.msg_control = control.as_mut_ptr().cast();
        msg.msg_controllen = size_of_val(&control) as _;
        if recvmsg(fd, &mut msg, MSG_ERRQUEUE) < 0 || msg.msg_flags & MSG_CTRUNC != 0 {
            return None;
        }
        let header = CMSG_FIRSTHDR(&msg).as_ref()?;
        let size = if v6 { size_of::<sockaddr_in6>() } else { size_of::<sockaddr_in>() };
        if (header.cmsg_level, header.cmsg_type) != option(v6) || header.cmsg_len < CMSG_LEN((size_of::<sock_extended_err>() + size) as _) as _ {
            return None;
        }
        let err = &*CMSG_DATA(header).cast::<sock_extended_err>();
        let addr = SO_EE_OFFENDER(err);
        let ip = match (*addr).sa_family as i32 {
            AF_INET if !v6 => IpAddr::from((*addr.cast::<sockaddr_in>()).sin_addr.s_addr.to_ne_bytes()),
            AF_INET6 if v6 => IpAddr::from((*addr.cast::<sockaddr_in6>()).sin6_addr.s6_addr),
            _ => return None,
        };
        Some((ip, verdict::icmp(v6, err.ee_type, err.ee_code)?))
    }
}
