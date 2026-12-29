// SPDX-License-Identifier: GPL-2.0
//! macOS's list of its TCP connections, as `sysctl -b net.inet.tcp.pcblist_n` prints it
//! for every user: who is at the other end of one. A sibling of `netstat -v`, whose
//! source, and get_pcblist_n() in xnu's in_pcblist.c, are the only description there is.

use std::net::SocketAddrV4;

/// Who made a socket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Maker {
    /// The kernel, for itself: its NFS client does. Such a socket belongs to root and has
    /// never the number of a process (sock_socket_common() in kpi_socket.c); each one
    /// of a program has that of the program.
    Kernel,
    Program,
}

/// Our own end of a connection, as the list has to show it.
#[derive(Debug, Clone, Copy)]
pub struct Us {
    pub at: SocketAddrV4,
    pub uid: u32,
    pub pid: u32,
}

/// xi_kind and xso_kind (socketvar.h).
const SOCKET: u32 = 0x1;
const CONNECTION: u32 = 0x10;
/// The size of struct xinpgen, before the first record and after the last.
const FRAME: usize = 24;
/// IPPROTO_TCP. A record without a socket has 0, and 0 for its user too.
const TCP: u32 = 6;

/// The two ends of a connection, as the socket at @local has them.
#[derive(PartialEq, Eq)]
struct Ends {
    local: SocketAddrV4,
    remote: SocketAddrV4,
}

/// Who made the end @peer of the connection to @us. None if @list does not say, or says
/// what is wrong of our own end: then its form is another than the one known here.
pub fn maker(list: &[u8], peer: SocketAddrV4, us: Us) -> Option<Maker> {
    let [theirs, ours] =
        [(peer, us.at), (us.at, peer)].map(|(local, remote)| Ends { local, remote });
    let (mut maker, mut known) = (None, false);
    // of the record before, whose socket comes next
    let mut ends = None;
    let mut left = list.get(FRAME..)?;
    loop {
        let len = word(left, 0)? as usize;
        if len <= FRAME {
            return maker.filter(|_| known);
        }
        let record = left.get(..len)?;
        match word(record, 4)? {
            CONNECTION => ends = Some(Ends::of(record)?),
            SOCKET => {
                let of = ends.take()?;
                let protocol = word(record, 36)?;
                let (uid, pid) = (word(record, 64)?, word(record, 68)?);
                if of == theirs {
                    let kernel = (protocol, uid, pid) == (TCP, 0, 0);
                    // there is only one; were there more, all have to be the kernel's
                    maker = match kernel && maker != Some(Maker::Program) {
                        true => Some(Maker::Kernel),
                        false => Some(Maker::Program),
                    };
                } else if of == ours {
                    known = (protocol, uid, pid) == (TCP, us.uid, us.pid);
                    if !known {
                        return None;
                    }
                }
            }
            _ => {}
        }
        left = left.get(len.next_multiple_of(8)..)?;
    }
}

impl Ends {
    /// Those in @record, a struct xinpcb_n.
    fn of(record: &[u8]) -> Option<Self> {
        let end = |port: usize, address: usize| {
            let port = u16::from_be_bytes(field(record, port)?);
            // the last four of the sixteen bytes that an IPv6 address has
            let address: [u8; 4] = field(record, address + 12)?;
            Some(SocketAddrV4::new(address.into(), port))
        };
        Some(Ends {
            local: end(18, 64)?,
            remote: end(16, 48)?,
        })
    }
}

fn field<const N: usize>(record: &[u8], at: usize) -> Option<[u8; N]> {
    record.get(at..)?.first_chunk().copied()
}

/// Every Mac is little-endian.
fn word(record: &[u8], at: usize) -> Option<u32> {
    field(record, at).map(u32::from_le_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    const PEER: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 50_000);
    const AT: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 60_000);
    const US: Us = Us {
        at: AT,
        uid: 501,
        pid: 77,
    };

    /// A socket: its two ends, and the protocol, the user and the process it is of.
    type Socket = (SocketAddrV4, SocketAddrV4, [u32; 3]);
    const OURS: Socket = (AT, PEER, [6, 501, 77]);

    /// The records of @sockets as the kernel writes them, all 104 bytes long but the
    /// last kind, which is not looked at.
    fn list(sockets: &[Socket]) -> Vec<u8> {
        let frame = [24_u32.to_le_bytes(), [9; 4]].concat();
        let mut out = [&frame[..], &[0; 16]].concat();
        for (local, remote, [protocol, uid, pid]) in sockets {
            let mut ends = [0; 104];
            let mut socket = [0; 104];
            let mut put = |to: &mut [u8], at: usize, what: &[u8]| {
                to[at..at + what.len()].copy_from_slice(what);
            };
            put(&mut ends, 0, &104_u32.to_le_bytes());
            put(&mut ends, 4, &CONNECTION.to_le_bytes());
            put(&mut ends, 16, &remote.port().to_be_bytes());
            put(&mut ends, 18, &local.port().to_be_bytes());
            put(&mut ends, 60, &remote.ip().octets());
            put(&mut ends, 76, &local.ip().octets());
            for (at, v) in [
                (0, 104),
                (4, SOCKET),
                (36, *protocol),
                (64, *uid),
                (68, *pid),
            ] {
                put(&mut socket, at, &v.to_le_bytes());
            }
            out.extend([ends, socket].concat());
            // 36 bytes, and then what makes them a multiple of eight
            out.extend([&36_u32.to_le_bytes()[..], &2_u32.to_le_bytes(), &[0xff; 32]].concat());
        }
        out.extend([&frame[..], &[0; 16]].concat());
        out
    }

    #[test]
    fn only_a_socket_of_the_kernel_is_the_kernels() {
        for (who, want) in [
            ([6, 0, 0], Maker::Kernel),
            // a program of our own, of another user, of root
            ([6, 501, 78], Maker::Program),
            ([6, 502, 79], Maker::Program),
            ([6, 0, 80], Maker::Program),
            ([6, 502, 0], Maker::Program),
            // no socket
            ([0, 0, 0], Maker::Program),
        ] {
            let others = [
                (
                    AT,
                    SocketAddrV4::new(Ipv4Addr::LOCALHOST, 50_001),
                    [6, 501, 77],
                ),
                (
                    SocketAddrV4::new([10, 0, 0, 1].into(), 50_000),
                    AT,
                    [6, 0, 0],
                ),
            ];
            for sockets in [
                vec![(PEER, AT, who), OURS],
                vec![others[0], OURS, others[1], (PEER, AT, who)],
            ] {
                assert_eq!(maker(&list(&sockets), PEER, US), Some(want), "{who:?}");
            }
        }
        // each of two has to be the kernel's
        let (kernel, program) = ((PEER, AT, [6, 0, 0]), (PEER, AT, [6, 502, 9]));
        for two in [[kernel, program], [program, kernel]] {
            let sockets = [&two[..], &[OURS]].concat();
            assert_eq!(maker(&list(&sockets), PEER, US), Some(Maker::Program));
        }
    }

    #[test]
    fn a_list_that_does_not_say_or_is_of_another_form_says_nothing() {
        let kernel = (PEER, AT, [6, 0, 0]);
        for sockets in [
            vec![],
            vec![OURS],
            vec![kernel],
            // what is known of our own end is not what stands there
            vec![kernel, (AT, PEER, [6, 0, 0])],
            vec![kernel, (AT, PEER, [6, 501, 78])],
        ] {
            assert_eq!(maker(&list(&sockets), PEER, US), None, "{sockets:?}");
        }
        let whole = list(&[kernel, OURS]);
        assert_eq!(maker(&whole, PEER, US), Some(Maker::Kernel));
        for len in 0..whole.len() - 20 {
            assert_eq!(maker(&whole[..len], PEER, US), None, "{len} bytes");
        }
        for at in 0..whole.len() {
            let mut damaged = whole.clone();
            damaged[at] ^= 0xff;
            // no crash, and no endless loop
            maker(&damaged, PEER, US);
        }
    }
}
