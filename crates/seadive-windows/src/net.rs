//! Fast Win32 IP Helper loopback TCP listener checks without network SYN delays.

use std::mem::size_of;

use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, NO_ERROR};
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCP_STATE_LISTEN, MIB_TCP6ROW_OWNER_PID, MIB_TCP6TABLE_OWNER_PID,
    MIB_TCPROW_OWNER_PID, MIB_TCPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER,
};

const AF_INET_V4: u32 = 2;
const AF_INET_V6: u32 = 23;
const MAX_TCP_TABLE_BYTES: usize = 4 * 1024 * 1024;

fn query_tcp_listener_table(af: u32) -> Option<Vec<u8>> {
    let mut size: u32 = 0;
    // SAFETY: Size-discovery call with null table buffer writes required byte count into `size`.
    let rc =
        unsafe { GetExtendedTcpTable(None, &mut size, false, af, TCP_TABLE_OWNER_PID_LISTENER, 0) };
    if rc != ERROR_INSUFFICIENT_BUFFER.0 && rc != NO_ERROR.0 {
        return None;
    }

    for _ in 0..3 {
        let alloc_len = (size as usize).max(size_of::<u32>());
        if alloc_len > MAX_TCP_TABLE_BYTES {
            return None;
        }
        let mut buf = vec![0u64; alloc_len.div_ceil(size_of::<u64>())];
        let mut buf_bytes = (buf.len() * size_of::<u64>()) as u32;
        // SAFETY: `buf` is 8-byte aligned (>= alignment of MIB_TCP*TABLE_OWNER_PID) and spans `buf_bytes`.
        let rc2 = unsafe {
            GetExtendedTcpTable(
                Some(buf.as_mut_ptr().cast()),
                &mut buf_bytes,
                false,
                af,
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            )
        };
        if rc2 == NO_ERROR.0 {
            let mut bytes = Vec::with_capacity(buf_bytes as usize);
            // SAFETY: `buf` holds initialized `u64` words covering at least `buf_bytes` bytes.
            let src = unsafe {
                std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), buf_bytes as usize)
            };
            bytes.extend_from_slice(src);
            return Some(bytes);
        }
        if rc2 != ERROR_INSUFFICIENT_BUFFER.0 {
            return None;
        }
        size = buf_bytes;
    }
    None
}

fn is_port_listening_v4(port: u16) -> bool {
    let Some(bytes) = query_tcp_listener_table(AF_INET_V4) else {
        return false;
    };
    if bytes.len() < size_of::<MIB_TCPTABLE_OWNER_PID>() {
        return false;
    }
    let header_offset = std::mem::offset_of!(MIB_TCPTABLE_OWNER_PID, table);
    let count = u32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    let row_size = size_of::<MIB_TCPROW_OWNER_PID>();
    let Some(needed) = count
        .checked_mul(row_size)
        .and_then(|n| n.checked_add(header_offset))
    else {
        return false;
    };
    if needed > bytes.len() {
        return false;
    }
    let listen_state = MIB_TCP_STATE_LISTEN.0 as u32;
    for i in 0..count {
        let off = header_offset + i * row_size;
        // SAFETY: `off..off + row_size` is in bounds of `bytes`.
        let row = unsafe {
            std::ptr::read_unaligned(bytes.as_ptr().add(off).cast::<MIB_TCPROW_OWNER_PID>())
        };
        if row.dwState != listen_state {
            continue;
        }
        let local_port = u16::from_be((row.dwLocalPort & 0xFFFF) as u16);
        if local_port != port {
            continue;
        }
        let addr = row.dwLocalAddr.to_ne_bytes();
        if addr == [0, 0, 0, 0] || addr[0] == 127 {
            return true;
        }
    }
    false
}

fn is_port_listening_v6(port: u16) -> bool {
    let Some(bytes) = query_tcp_listener_table(AF_INET_V6) else {
        return false;
    };
    if bytes.len() < size_of::<MIB_TCP6TABLE_OWNER_PID>() {
        return false;
    }
    let header_offset = std::mem::offset_of!(MIB_TCP6TABLE_OWNER_PID, table);
    let count = u32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    let row_size = size_of::<MIB_TCP6ROW_OWNER_PID>();
    let Some(needed) = count
        .checked_mul(row_size)
        .and_then(|n| n.checked_add(header_offset))
    else {
        return false;
    };
    if needed > bytes.len() {
        return false;
    }
    let listen_state = MIB_TCP_STATE_LISTEN.0 as u32;
    for i in 0..count {
        let off = header_offset + i * row_size;
        // SAFETY: `off..off + row_size` is in bounds of `bytes`.
        let row = unsafe {
            std::ptr::read_unaligned(bytes.as_ptr().add(off).cast::<MIB_TCP6ROW_OWNER_PID>())
        };
        if row.dwState != listen_state {
            continue;
        }
        let local_port = u16::from_be((row.dwLocalPort & 0xFFFF) as u16);
        if local_port != port {
            continue;
        }
        let a = row.ucLocalAddr;
        let is_unspec = a == [0; 16];
        let is_loopback = a[..15] == [0; 15] && a[15] == 1;
        let is_v4_mapped_loopback =
            a[..10] == [0; 10] && a[10] == 0xff && a[11] == 0xff && a[12] == 127;
        if is_unspec || is_loopback || is_v4_mapped_loopback {
            return true;
        }
    }
    false
}

/// Returns `true` when any local IPv4/IPv6 loopback (or unspecified) TCP socket is listening on `port`.
/// Avoids Windows' ~2s closed-port loopback TCP SYN refusal wait before probing CDP endpoints.
#[must_use]
pub fn is_tcp_port_listening_local(port: u16) -> bool {
    if port == 0 {
        return false;
    }
    is_port_listening_v4(port) || is_port_listening_v6(port)
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use super::is_tcp_port_listening_local;

    #[test]
    fn detects_local_listening_tcp_port_and_closed_port_without_syn_wait() {
        assert!(!is_tcp_port_listening_local(0));
        let Ok(listener) = TcpListener::bind("127.0.0.1:0") else {
            panic!("bind ephemeral loopback port failed");
        };
        let Ok(addr) = listener.local_addr() else {
            panic!("local_addr failed");
        };
        let port = addr.port();
        assert!(is_tcp_port_listening_local(port));
        drop(listener);
        assert!(!is_tcp_port_listening_local(port));
    }
}
