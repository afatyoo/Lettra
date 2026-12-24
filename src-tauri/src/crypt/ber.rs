//! Ubah BER menjadi DER. Outlook, NSS, dan OpenSSL menulis CMS dalam BER (panjang tidak ditentukan,
//! isi dipecah-pecah), sedangkan pustaka CMS di sini hanya membaca DER.

const MAX_DEPTH: usize = 48;

struct Node {
    tag: Vec<u8>,
    /// Isi yang sudah DER.
    body: Vec<u8>,
    /// Untuk OCTET STRING yang dipecah: isi gabungannya.
    joined: Option<Vec<u8>>,
}

fn push_len(out: &mut Vec<u8>, n: usize) {
    if n < 0x80 {
        out.push(n as u8);
        return;
    }
    let bytes = n.to_be_bytes();
    let skip = bytes.iter().take_while(|b| **b == 0).count();
    out.push(0x80 | (bytes.len() - skip) as u8);
    out.extend_from_slice(&bytes[skip..]);
}

fn write(n: &Node, out: &mut Vec<u8>) {
    out.extend_from_slice(&n.tag);
    push_len(out, n.body.len());
    out.extend_from_slice(&n.body);
}

/// Baca satu elemen. Mengembalikan elemen dan jumlah byte yang dipakai.
fn read(data: &[u8], depth: usize) -> Option<(Node, usize)> {
    if depth > MAX_DEPTH {
        return None;
    }
    let first = *data.first()?;
    let mut at = 1;
    if first & 0x1f == 0x1f {
        while data.get(at)? & 0x80 != 0 {
            at += 1;
            if at > 5 {
                return None;
            }
        }
        at += 1;
    }
    let tag = data.get(..at)?.to_vec();
    let l = *data.get(at)?;
    at += 1;
    let mut end = None;
    if l < 0x80 {
        end = Some(at + l as usize);
    } else if l > 0x80 {
        let n = (l & 0x7f) as usize;
        if n > 4 {
            return None;
        }
        let size = data.get(at..at + n)?.iter().fold(0usize, |a, b| (a << 8) | *b as usize);
        at += n;
        end = Some(at.checked_add(size)?);
    }
    if end.is_some_and(|e| e > data.len()) {
        return None;
    }
    let constructed = first & 0x20 != 0;
    if !constructed {
        let e = end?;
        let body = data[at..e].to_vec();
        return Some((Node { joined: (first == 0x04).then(|| body.clone()), tag, body }, e));
    }
    let mut kids = Vec::new();
    loop {
        match end {
            Some(e) if at == e => break,
            Some(e) if at > e => return None,
            None if data.get(at..at + 2)? == [0, 0] => {
                at += 2;
                break;
            }
            _ => {}
        }
        let (kid, used) = read(data.get(at..end.unwrap_or(data.len()))?, depth + 1)?;
        at += used;
        kids.push(kid);
    }
    let join = |list: &[Node]| -> Option<Vec<u8>> { list.iter().map(|k| k.joined.as_deref()).collect::<Option<Vec<_>>>().map(|l| l.concat()) };
    if first == 0x24 {
        let body = join(&kids)?;
        return Some((Node { tag: vec![0x04], joined: Some(body.clone()), body }, at));
    }
    // EncryptedContentInfo { OID, AlgorithmIdentifier, [0] IMPLICIT OCTET STRING }: isi yang dipecah digabung lagi.
    if first == 0x30 && kids.len() == 3 && kids[0].tag == [0x06] && kids[1].tag == [0x30] && kids[2].tag == [0xa0] {
        if let Some(body) = kids[2].joined.take() {
            kids[2] = Node { tag: vec![0x80], body, joined: None };
        }
    }
    let joined = if first == 0xa0 { join(&kids) } else { None };
    let mut body = Vec::new();
    for k in &kids {
        write(k, &mut body);
    }
    Some((Node { tag, body, joined }, at))
}

/// `None` kalau datanya bukan BER yang utuh. Byte sisa di belakang diabaikan.
pub fn to_der(data: &[u8]) -> Option<Vec<u8>> {
    let (n, _) = read(data, 0)?;
    let mut out = Vec::with_capacity(data.len());
    write(&n, &mut out);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panjang_tak_tentu_dan_isi_terpecah() {
        // SEQUENCE tak tentu { OCTET STRING terpecah "ab" + "c" }
        assert_eq!(to_der(&[0x30, 0x80, 0x24, 0x80, 0x04, 2, b'a', b'b', 0x04, 1, b'c', 0, 0, 0, 0]).unwrap(), [0x30, 5, 0x04, 3, b'a', b'b', b'c']);
        // EncryptedContentInfo
        assert_eq!(
            to_der(&[0x30, 0x80, 0x06, 1, 1, 0x30, 0, 0xa0, 0x80, 0x04, 1, 9, 0x04, 1, 8, 0, 0, 0, 0]).unwrap(),
            [0x30, 9, 0x06, 1, 1, 0x30, 0, 0x80, 2, 9, 8]
        );
        // [0] EXPLICIT biasa tidak disentuh.
        let der = [0x30, 8, 0x06, 1, 1, 0xa0, 3, 0x04, 1, 7];
        assert_eq!(to_der(&der).unwrap(), der);
    }

    #[test]
    fn masukan_rusak_ditolak() {
        for bad in [&[][..], &[0x30], &[0x30, 0x80], &[0x30, 5, 1], &[0x04, 0x80, 0, 0], &[0x30, 0x85, 1, 1, 1, 1, 1], &[0x3f, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]] {
            assert!(to_der(bad).is_none(), "{bad:?}");
        }
        assert!(to_der(&[0x30, 0x80].repeat(5000)).is_none());
    }
}
