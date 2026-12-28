//! WebSocket frames, without extensions.

/// A frame, masked (a client's) or not (a server's).
pub fn frame(opcode: u8, data: &[u8], masked: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 14);
    out.push(0x80 | opcode);
    let bit = if masked { 0x80 } else { 0 };
    let n = data.len();
    if n < 126 {
        out.push(bit | n as u8);
    } else if n < 65536 {
        out.push(bit | 126);
        out.extend((n as u16).to_be_bytes());
    } else {
        out.push(bit | 127);
        out.extend((n as u64).to_be_bytes());
    }
    if masked {
        let mask: [u8; 4] = rand::random();
        out.extend(mask);
        out.extend(data.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
    } else {
        out.extend(data);
    }
    out
}

/// Takes one whole WebSocket message off the front of `buf`: (opcode,
/// payload), with the bytes it was made of removed. None while part of it
/// has yet to come. Fragments are joined; a control frame between them comes
/// back on its own, and the fragments wait on.
pub fn take_message(buf: &mut Vec<u8>) -> Option<(u8, Vec<u8>)> {
    let mut at = 0;
    let mut data = vec![];
    let mut opcode = None;
    loop {
        let (b0, b1) = (*buf.get(at)?, *buf.get(at + 1)?);
        let (fin, op, masked) = (b0 & 0x80 != 0, b0 & 0x0f, b1 & 0x80 != 0);
        let mut i = at + 2;
        let len = match b1 & 0x7f {
            126 => {
                let b = buf.get(i..i + 2)?;
                i += 2;
                u16::from_be_bytes([b[0], b[1]]) as usize
            }
            127 => {
                let b: [u8; 8] = buf.get(i..i + 8)?.try_into().ok()?;
                i += 8;
                usize::try_from(u64::from_be_bytes(b)).ok()?
            }
            n => n as usize,
        };
        let mut mask = [0u8; 4];
        if masked {
            mask.copy_from_slice(buf.get(i..i + 4)?);
            i += 4;
        }
        let end = i.checked_add(len)?;
        let mut payload = buf.get(i..end)?.to_vec();
        if masked {
            payload
                .iter_mut()
                .enumerate()
                .for_each(|(k, b)| *b ^= mask[k % 4]);
        }
        if op >= 0x8 {
            buf.drain(at..end);
            return Some((op, payload));
        }
        opcode.get_or_insert(op);
        data.extend(payload);
        at = end;
        if fin {
            buf.drain(..at);
            return Some((opcode.unwrap_or(1), data));
        }
    }
}
